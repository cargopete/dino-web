use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::FromRequestParts;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use futures_util::Stream;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::chat::Engine;
use crate::db;

const MAX_MESSAGE_CHARS: usize = 32_000;
const MAX_TITLE_CHARS: usize = 120;

pub fn router(engine: Engine) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/chats", get(list_chats).post(create_chat))
        .route(
            "/api/chats/{id}",
            get(get_chat).patch(rename_chat).delete(delete_chat),
        )
        .route("/api/chats/{id}/messages", post(send_message))
        .with_state(engine)
}

/// Who is asking. Phase 1 has one user; phase 2 reads a session here.
pub struct CurrentUser(pub String);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = ApiError;

    fn from_request_parts(
        _parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self(db::LOCAL_USER.into())))
    }
}

pub struct ApiError(StatusCode, String);

impl ApiError {
    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "no such chat".into())
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!("request failed: {error:#}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "ok": true }))
}

async fn list_chats(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<db::Chat>>> {
    Ok(Json(db::list_chats(&engine.pool, &user).await?))
}

async fn create_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    Ok((
        StatusCode::CREATED,
        Json(db::create_chat(&engine.pool, &user).await?),
    ))
}

async fn get_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let messages = db::messages(&engine.pool, &chat.id).await?;
    Ok(Json(json!({
        "id": chat.id,
        "title": chat.title,
        "updated_at": chat.updated_at,
        "messages": messages,
    })))
}

#[derive(Deserialize)]
struct Rename {
    title: String,
}

async fn rename_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Rename>,
) -> ApiResult<Json<db::Chat>> {
    let title = body.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a title is 1 to {MAX_TITLE_CHARS} characters"
        )));
    }
    let chat = db::rename_chat(&engine.pool, &user, &id, &title)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(chat))
}

async fn delete_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    if db::delete_chat(&engine.pool, &user, &id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct NewMessage {
    content: String,
}

async fn send_message(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewMessage>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let content = body.content.trim().to_owned();
    if content.is_empty() {
        return Err(ApiError::bad_request("the message is empty"));
    }
    if content.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a message is at most {MAX_MESSAGE_CHARS} characters"
        )));
    }
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let busy = engine.claim(&chat.id).ok_or_else(|| {
        ApiError(
            StatusCode::CONFLICT,
            "this chat is already answering".into(),
        )
    })?;

    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(engine.reply(user, chat, content, tx, busy));
    let stream = ReceiverStream::new(rx).map(|event| {
        Ok(sse::Event::default()
            .event(event.name())
            .data(event.data().to_string()))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

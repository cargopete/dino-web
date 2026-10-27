use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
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

use crate::auth;
use crate::auth::CurrentUser;
use crate::chat::Ask;
use crate::chat::Engine;
use crate::db;
use crate::lang::Lang;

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
        .route("/api/messages/{id}/feedback", post(feedback))
        .merge(auth::routes())
        .merge(crate::admin::routes())
        .with_state(engine)
}

#[derive(Debug)]
pub struct ApiError(StatusCode, String, Option<&'static str>);

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self(status, message.into(), None)
    }

    /// With a stable `code` the frontend translates, as the message is English.
    pub fn coded(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self(status, message.into(), Some(code))
    }

    pub fn rate_limited() -> Self {
        Self::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many attempts; wait a few minutes",
        )
    }

    pub fn unauthorized() -> Self {
        Self::coded(StatusCode::UNAUTHORIZED, "unauthorized", "sign in first")
    }

    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "no such chat")
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1, "code": self.2 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!("request failed: {error:#}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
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
    #[serde(default)]
    lang: Lang,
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
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    let busy = engine
        .claim(&chat.id)
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "this chat is already answering"))?;
    if !auth::take_message(&engine.pool, &user, engine.daily_limit).await? {
        return Err(ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "the daily limit of {} messages is reached",
                engine.daily_limit
            ),
        ));
    }

    let (tx, rx) = mpsc::channel(64);
    let ask = Ask {
        user,
        chat,
        content,
        lang: body.lang,
    };
    tokio::spawn(engine.reply(ask, tx, busy));
    let stream = ReceiverStream::new(rx).map(|event| {
        Ok(sse::Event::default()
            .event(event.name())
            .data(event.data().to_string()))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize)]
struct FeedbackBody {
    rating: i64,
    #[serde(default)]
    comment: Option<String>,
}

const MAX_COMMENT_CHARS: usize = 2_000;

async fn feedback(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<FeedbackBody>,
) -> ApiResult<Json<db::Feedback>> {
    if body.rating != 1 && body.rating != -1 {
        return Err(ApiError::bad_request("a rating is 1 or -1"));
    }
    let comment = body
        .comment
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty());
    if comment
        .as_ref()
        .is_some_and(|c| c.chars().count() > MAX_COMMENT_CHARS)
    {
        return Err(ApiError::bad_request(format!(
            "a comment is at most {MAX_COMMENT_CHARS} characters"
        )));
    }
    // Only a reply in one of this person's own chats.
    let owned: Option<String> = sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id \
         WHERE m.id = ? AND c.user_id = ? AND m.role = 'assistant'",
    )
    .bind(&id)
    .bind(&user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if owned.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such reply"));
    }
    sqlx::query(
        "INSERT INTO feedback (message_id, user_id, rating, comment) VALUES (?, ?, ?, ?) \
         ON CONFLICT(message_id) DO UPDATE SET rating = excluded.rating, \
         comment = excluded.comment, created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(&id)
    .bind(&user)
    .bind(body.rating)
    .bind(&comment)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(db::Feedback {
        rating: body.rating,
        comment,
    }))
}

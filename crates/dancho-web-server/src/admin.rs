//! The operator's view: every user, every conversation, every trace.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::FromRequestParts;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use serde_json::Value;
use serde_json::json;
use sqlx::FromRow;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::config::Auth;
use crate::db;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/admin/users", get(users))
        .route("/api/admin/users/{id}/chats", get(user_chats))
        .route("/api/admin/chats/{id}", get(chat))
        .route("/api/admin/export", get(export))
}

/// A signed-in user whose username is in `DANCHO_WEB_ADMINS`.
pub struct Admin;

impl FromRequestParts<Engine> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, engine: &Engine) -> Result<Self, ApiError> {
        let CurrentUser(user) = CurrentUser::from_request_parts(parts, engine).await?;
        if matches!(*engine.auth, Auth::Dev) {
            return Ok(Self);
        }
        let username: Option<Option<String>> =
            sqlx::query_scalar("SELECT username FROM users WHERE id = ?")
                .bind(&user)
                .fetch_optional(&engine.pool)
                .await
                .map_err(anyhow::Error::from)?;
        match username.flatten() {
            Some(name) if engine.admins.contains(&name) => Ok(Self),
            _ => Err(ApiError::coded(
                StatusCode::FORBIDDEN,
                "forbidden",
                "admins only",
            )),
        }
    }
}

#[derive(serde::Serialize, FromRow)]
struct AdminUser {
    id: String,
    username: Option<String>,
    created_at: String,
    last_seen_at: Option<String>,
    consent: Option<String>,
    consent_at: Option<String>,
    chats: i64,
    messages: i64,
    thumbs_up: i64,
    thumbs_down: i64,
}

async fn users(State(engine): State<Engine>, _: Admin) -> Result<Json<Vec<AdminUser>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT u.id, u.username, u.created_at, u.last_seen_at, u.consent, u.consent_at, \
         (SELECT count(*) FROM chats c WHERE c.user_id = u.id) AS chats, \
         (SELECT count(*) FROM messages m JOIN chats c ON c.id = m.chat_id \
            WHERE c.user_id = u.id) AS messages, \
         (SELECT count(*) FROM feedback f WHERE f.user_id = u.id AND f.rating = 1) AS thumbs_up, \
         (SELECT count(*) FROM feedback f WHERE f.user_id = u.id AND f.rating = -1) AS thumbs_down \
         FROM users u ORDER BY coalesce(u.last_seen_at, u.created_at) DESC",
    )
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(rows))
}

#[derive(serde::Serialize, FromRow)]
struct AdminChat {
    id: String,
    title: String,
    created_at: String,
    updated_at: String,
    messages: i64,
}

async fn user_chats(
    State(engine): State<Engine>,
    _: Admin,
    Path(user): Path<String>,
) -> Result<Json<Vec<AdminChat>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT c.id, c.title, c.created_at, c.updated_at, \
         (SELECT count(*) FROM messages m WHERE m.chat_id = c.id) AS messages \
         FROM chats c WHERE c.user_id = ? ORDER BY c.updated_at DESC",
    )
    .bind(user)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(rows))
}

async fn chat(
    State(engine): State<Engine>,
    _: Admin,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    transcript(&engine, &id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such chat"))
}

/// One chat in full: owner, messages, feedback, and each reply's trace.
async fn transcript(engine: &Engine, chat: &str) -> anyhow::Result<Option<Value>> {
    let head: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT c.title, c.created_at, u.id, u.username FROM chats c \
         JOIN users u ON u.id = c.user_id WHERE c.id = ?",
    )
    .bind(chat)
    .fetch_optional(&engine.pool)
    .await?;
    let Some((title, created_at, user_id, username)) = head else {
        return Ok(None);
    };
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT t.user_message_id, t.assistant_message_id, t.trace FROM traces t \
         JOIN messages m ON m.id = t.user_message_id WHERE m.chat_id = ?",
    )
    .bind(chat)
    .fetch_all(&engine.pool)
    .await?;
    // A trace belongs on its reply, or on the question when the reply left nothing.
    let mut traces: HashMap<String, Value> = rows
        .into_iter()
        .map(|(asked, answered, trace)| {
            let trace = serde_json::from_str(&trace).unwrap_or(Value::Null);
            (answered.unwrap_or(asked), trace)
        })
        .collect();
    let messages: Vec<Value> = db::messages(&engine.pool, chat)
        .await?
        .into_iter()
        .map(|message| {
            let trace = traces.remove(&message.id).unwrap_or(Value::Null);
            let mut value = serde_json::to_value(message).unwrap_or(Value::Null);
            value["trace"] = trace;
            value
        })
        .collect();
    Ok(Some(json!({
        "id": chat,
        "title": title,
        "created_at": created_at,
        "user": { "id": user_id, "username": username },
        "messages": messages,
    })))
}

/// Every chat, one JSON object per line, oldest first.
async fn export(State(engine): State<Engine>, _: Admin) -> Result<Response, ApiError> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM chats ORDER BY created_at")
        .fetch_all(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let mut body = String::new();
    for id in ids {
        if let Some(chat) = transcript(&engine, &id).await? {
            body.push_str(&chat.to_string());
            body.push('\n');
        }
    }
    let filename = format!(
        "attachment; filename=\"dancho-chats-{}.jsonl\"",
        time::OffsetDateTime::now_utc().date()
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson".to_owned()),
            (header::CONTENT_DISPOSITION, filename),
        ],
        body,
    )
        .into_response())
}

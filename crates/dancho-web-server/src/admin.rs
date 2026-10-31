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
        .route("/api/admin/usage", get(usage))
}

/// Whether this user may see everything. Development is all admin.
pub async fn is_admin(engine: &Engine, user: &str) -> anyhow::Result<bool> {
    if matches!(*engine.auth, Auth::Dev) {
        return Ok(true);
    }
    let username: Option<Option<String>> =
        sqlx::query_scalar("SELECT username FROM users WHERE id = ?")
            .bind(user)
            .fetch_optional(&engine.pool)
            .await?;
    Ok(username
        .flatten()
        .is_some_and(|name| engine.admins.contains(&name)))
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
        "SELECT u.id, u.username, u.created_at, u.last_seen_at, \
         CASE WHEN u.consent_version = ? THEN u.consent END AS consent, u.consent_at, \
         (SELECT count(*) FROM chats c WHERE c.user_id = u.id) AS chats, \
         (SELECT count(*) FROM messages m JOIN chats c ON c.id = m.chat_id \
            WHERE c.user_id = u.id) AS messages, \
         (SELECT count(*) FROM feedback f WHERE f.user_id = u.id AND f.rating = 1) AS thumbs_up, \
         (SELECT count(*) FROM feedback f WHERE f.user_id = u.id AND f.rating = -1) AS thumbs_down \
         FROM users u ORDER BY coalesce(u.last_seen_at, u.created_at) DESC",
    )
    .bind(crate::auth::CONSENT_VERSION)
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
    let messages: Vec<Value> = db::messages(&engine.pool, chat, engine.files_base())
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

/// Where the Token Plan's own usage page is. No documented API returns the
/// remaining balance, so the console is the honest answer for that.
const CONSOLE_URL: &str = "https://modelstudio.console.alibabacloud.com/";

#[derive(FromRow)]
struct TokenSums {
    model: String,
    replies: i64,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
}

#[derive(serde::Serialize)]
struct ModelUsage {
    model: String,
    replies: i64,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
    /// Null for a model with no price.
    cost: Option<crate::prices::Cost>,
}

/// At today's prices, from the summed tokens. Traces from before cached
/// tokens were kept count all their input as uncached.
async fn model_usage(engine: &Engine, since: &str) -> anyhow::Result<Vec<ModelUsage>> {
    let rows: Vec<TokenSums> = sqlx::query_as(
        "SELECT json_extract(trace, '$.model') AS model, count(*) AS replies, \
         coalesce(sum(json_extract(trace, '$.usage.input_tokens')), 0) AS input_tokens, \
         coalesce(sum(json_extract(trace, '$.usage.cached_input_tokens')), 0) AS cached_input_tokens, \
         coalesce(sum(json_extract(trace, '$.usage.output_tokens')), 0) AS output_tokens \
         FROM traces WHERE json_extract(trace, '$.started_at') >= ? \
         AND json_extract(trace, '$.model') != '' \
         GROUP BY model ORDER BY replies DESC",
    )
    .bind(since)
    .fetch_all(&engine.pool)
    .await?;
    let count = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok(rows
        .into_iter()
        .map(|row| {
            let usage = crate::trace::Usage {
                input_tokens: count(row.input_tokens),
                cached_input_tokens: count(row.cached_input_tokens),
                output_tokens: count(row.output_tokens),
                reasoning_tokens: 0,
            };
            ModelUsage {
                cost: crate::prices::cost(&row.model, &usage),
                model: row.model,
                replies: row.replies,
                input_tokens: row.input_tokens,
                cached_input_tokens: row.cached_input_tokens,
                output_tokens: row.output_tokens,
            }
        })
        .collect())
}

/// The latest refusal for want of money or quota in the last week, from any
/// provider: a fallback's note, or the error of a reply nothing could answer.
async fn last_spent(engine: &Engine, since: &str) -> anyhow::Result<Option<Value>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT json_extract(t.trace, '$.started_at') AS at, n.value AS reason \
         FROM traces t, json_each(t.trace, '$.notes') n \
         WHERE json_extract(t.trace, '$.started_at') >= ? \
         UNION ALL \
         SELECT json_extract(trace, '$.started_at'), \
           json_extract(trace, '$.model') || ' failed: ' || json_extract(trace, '$.error') \
         FROM traces WHERE json_extract(trace, '$.ending') = 'failed' \
         AND json_extract(trace, '$.error') IS NOT NULL AND json_extract(trace, '$.started_at') >= ? \
         ORDER BY at DESC",
    )
    .bind(since)
    .bind(since)
    .fetch_all(&engine.pool)
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, reason)| crate::alert::spent(reason))
        .map(|(at, error)| json!({ "at": at, "error": error })))
}

async fn usage(State(engine): State<Engine>, _: Admin) -> Result<Json<Value>, ApiError> {
    let now = time::OffsetDateTime::now_utc();
    let today = format!("{}T00:00:00Z", now.date());
    let month = format!(
        "{:04}-{:02}-01T00:00:00Z",
        now.year(),
        u8::from(now.month())
    );
    let images = |since: String| {
        let pool = engine.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM files WHERE kind = 'generated' AND created_at >= ?",
            )
            .bind(since)
            .fetch_one(&pool)
            .await
        }
    };
    let week = format!("{}T00:00:00Z", (now - time::Duration::days(7)).date());
    let exhausted = last_spent(&engine, &week).await?;
    let serper = match engine.tools.balance().await {
        Some(balance) => json!({ "balance": balance }),
        None => Value::Null,
    };
    let moonshot = match &engine.moonshot {
        Some(moonshot) => json!({ "balance": moonshot.balance().await }),
        None => Value::Null,
    };
    Ok(Json(json!({
        "serper": serper,
        "moonshot": moonshot,
        "models": {
            "today": model_usage(&engine, &today).await?,
            "month": model_usage(&engine, &month).await?,
        },
        "images": {
            "today": images(today.clone()).await.map_err(anyhow::Error::from)?,
            "month": images(month.clone()).await.map_err(anyhow::Error::from)?,
        },
        "quota_exhausted": exhausted,
        "console_url": CONSOLE_URL,
    })))
}

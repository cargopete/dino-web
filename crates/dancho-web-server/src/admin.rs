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
use axum::routing::post;
use serde::Deserialize;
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
        .route("/api/admin/feedback", get(product_feedback))
        .route("/api/admin/users/{id}/chats", get(user_chats))
        .route("/api/admin/users/{id}/password", post(reset_password))
        .route("/api/admin/users/{id}/merge", post(merge))
        .route("/api/admin/password-requests", get(password_requests))
        .route(
            "/api/admin/password-requests/{id}",
            axum::routing::delete(dismiss_password_request),
        )
        .route("/api/admin/chats/{id}", get(chat))
        .route("/api/admin/export", get(export))
        .route("/api/admin/usage", get(usage))
        .route("/api/admin/family", get(get_family).put(put_family))
        .route("/api/admin/bulgarian", get(bulgarian))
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
    must_change_password: bool,
    /// The latest "Forgotten password?" not yet answered.
    password_requested_at: Option<String>,
    chats: i64,
    agents: i64,
    messages: i64,
    thumbs_up: i64,
    thumbs_down: i64,
}

async fn users(State(engine): State<Engine>, _: Admin) -> Result<Json<Vec<AdminUser>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT u.id, u.username, u.created_at, u.last_seen_at, \
         CASE WHEN u.consent_version = ? THEN u.consent END AS consent, u.consent_at, \
         u.must_change_password, \
         (SELECT max(r.created_at) FROM password_requests r WHERE r.user_id = u.id) \
            AS password_requested_at, \
         (SELECT count(*) FROM chats c WHERE c.user_id = u.id) AS chats, \
         (SELECT count(*) FROM agents a WHERE a.user_id = u.id) AS agents, \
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
struct PasswordRequest {
    id: String,
    username: String,
    /// Absent when the name matched no account.
    user_id: Option<String>,
    note: String,
    created_at: String,
}

async fn password_requests(
    State(engine): State<Engine>,
    _: Admin,
) -> Result<Json<Vec<PasswordRequest>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT id, username, user_id, note, created_at FROM password_requests \
         ORDER BY created_at DESC",
    )
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(rows))
}

async fn dismiss_password_request(
    State(engine): State<Engine>,
    _: Admin,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM password_requests WHERE id = ?")
        .bind(id)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

async fn reset_password(
    State(engine): State<Engine>,
    _: Admin,
    Path(user): Path<String>,
    Json(body): Json<NewPassword>,
) -> Result<StatusCode, ApiError> {
    crate::auth::set_temporary_password(&engine, &user, body.password).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MergeInto {
    into: String,
}

/// Moves everything `from` has into `into`, then deletes `from`: for someone
/// who made a second account because they could not get into the first.
async fn merge(
    State(engine): State<Engine>,
    _: Admin,
    Path(from): Path<String>,
    Json(MergeInto { into }): Json<MergeInto>,
) -> Result<Json<Value>, ApiError> {
    if from == into {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "an account cannot be merged into itself",
        ));
    }
    let moved = merge_accounts(&engine.pool, &from, &into)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such account"))?;
    engine.forget_ghosts(&from).await?;
    tracing::info!(from = %from, into = %into, chats = moved.0, files = moved.1, "accounts merged");
    Ok(Json(json!({ "chats": moved.0, "files": moved.1 })))
}

/// Chats (and with them messages and traces), files, feedback, daily counts
/// and the memory note, in one transaction. `None` if either account is missing.
async fn merge_accounts(
    pool: &sqlx::SqlitePool,
    from: &str,
    into: &str,
) -> anyhow::Result<Option<(u64, u64)>> {
    let mut tx = pool.begin().await?;
    let memories: Vec<(String, String)> =
        sqlx::query_as("SELECT id, memory FROM users WHERE id IN (?, ?)")
            .bind(from)
            .bind(into)
            .fetch_all(&mut *tx)
            .await?;
    let memory = |id: &str| {
        memories
            .iter()
            .find(|(user, _)| user == id)
            .map(|(_, memory)| memory.trim())
    };
    let (Some(kept), Some(moved)) = (memory(into), memory(from)) else {
        return Ok(None);
    };
    let memory = [kept, moved]
        .into_iter()
        .filter(|note| !note.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    sqlx::query("UPDATE users SET memory = ? WHERE id = ?")
        .bind(memory)
        .bind(into)
        .execute(&mut *tx)
        .await?;
    let move_rows = async |table: &str, tx: &mut sqlx::SqliteConnection| {
        sqlx::query(&format!("UPDATE {table} SET user_id = ? WHERE user_id = ?"))
            .bind(into)
            .bind(from)
            .execute(tx)
            .await
            .map(|done| done.rows_affected())
    };
    let chats = move_rows("chats", &mut tx).await?;
    let files = move_rows("files", &mut tx).await?;
    move_rows("feedback", &mut tx).await?;
    // Before the old row goes, or its projects take their chats with them.
    move_rows("projects", &mut tx).await?;
    move_rows("agents", &mut tx).await?;
    // The kept account's own answers win; the rest go with the old row.
    sqlx::query("UPDATE OR IGNORE help_answers SET user_id = ? WHERE user_id = ?")
        .bind(into)
        .bind(from)
        .execute(&mut *tx)
        .await?;
    // Memberships move too, except in a project the kept account now owns.
    sqlx::query("UPDATE OR IGNORE project_members SET user_id = ? WHERE user_id = ?")
        .bind(into)
        .bind(from)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM project_members WHERE user_id = ? \
         AND project_id IN (SELECT id FROM projects WHERE user_id = ?)",
    )
    .bind(into)
    .bind(into)
    .execute(&mut *tx)
    .await?;
    move_rows("study_cards", &mut tx).await?;
    move_rows("study_quizzes", &mut tx).await?;
    move_rows("documents", &mut tx).await?;
    sqlx::query(
        "INSERT INTO usage (user_id, day, messages, images) \
         SELECT ?, day, messages, images FROM usage WHERE user_id = ? \
         ON CONFLICT (user_id, day) DO UPDATE SET \
         messages = messages + excluded.messages, images = images + excluded.images",
    )
    .bind(into)
    .bind(from)
    .execute(&mut *tx)
    .await?;
    // Sessions and the old day counts go with the row.
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(from)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some((chats, files)))
}

#[derive(serde::Serialize, FromRow)]
struct AdminChat {
    id: String,
    title: String,
    created_at: String,
    updated_at: String,
    messages: i64,
    agent: Option<String>,
}

async fn user_chats(
    State(engine): State<Engine>,
    _: Admin,
    Path(user): Path<String>,
) -> Result<Json<Vec<AdminChat>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT c.id, c.title, c.created_at, c.updated_at, \
         (SELECT count(*) FROM messages m WHERE m.chat_id = c.id) AS messages, \
         a.name AS agent FROM chats c LEFT JOIN agents a ON a.id = c.agent_id \
         WHERE c.user_id = ? ORDER BY c.updated_at DESC",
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
    #[derive(FromRow)]
    struct Head {
        title: String,
        created_at: String,
        user_id: String,
        username: Option<String>,
        agent: Option<String>,
    }
    let head: Option<Head> = sqlx::query_as(
        "SELECT c.title, c.created_at, u.id AS user_id, u.username, a.name AS agent FROM chats c \
         JOIN users u ON u.id = c.user_id LEFT JOIN agents a ON a.id = c.agent_id WHERE c.id = ?",
    )
    .bind(chat)
    .fetch_optional(&engine.pool)
    .await?;
    let Some(Head {
        title,
        created_at,
        user_id,
        username,
        agent,
    }) = head
    else {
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
        "agent": agent,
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

#[derive(Deserialize, serde::Serialize)]
struct Family {
    note: String,
}

async fn get_family(State(engine): State<Engine>, _: Admin) -> Result<Json<Family>, ApiError> {
    Ok(Json(Family {
        note: db::family_note(&engine.accounts).await?,
    }))
}

async fn put_family(
    State(engine): State<Engine>,
    _: Admin,
    Json(body): Json<Family>,
) -> Result<Json<Family>, ApiError> {
    let note = body.note.trim().to_owned();
    if note.chars().count() > crate::chat::MAX_MEMORY_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!(
                "the note is at most {} characters",
                crate::chat::MAX_MEMORY_CHARS
            ),
        ));
    }
    db::set_family_note(&engine.accounts, &note).await?;
    Ok(Json(Family { note }))
}

async fn usage(State(engine): State<Engine>, _: Admin) -> Result<Json<Value>, ApiError> {
    let now = time::OffsetDateTime::now_utc();
    let today = format!("{}T00:00:00Z", now.date());
    let month = format!(
        "{:04}-{:02}-01T00:00:00Z",
        now.year(),
        u8::from(now.month())
    );
    let week = format!("{}T00:00:00Z", (now - time::Duration::days(7)).date());
    let exhausted = last_spent(&engine, &week).await?;
    let serper = match engine.tools.balance().await {
        Some(balance) => json!({ "balance": balance }),
        None => Value::Null,
    };
    let read = |account: Option<std::sync::Arc<crate::balance::Prepaid>>| async move {
        match account {
            Some(account) => json!({ "balance": account.balance().await.ok() }),
            None => Value::Null,
        }
    };
    let (moonshot, deepseek) =
        tokio::join!(read(engine.moonshot.clone()), read(engine.deepseek.clone()));
    let users = |spend: Vec<crate::report::Spend>| crate::report::totals(&spend, |s| &s.user);
    let agents = |spend: Vec<crate::report::Spend>| {
        let spend: Vec<_> = spend.into_iter().filter(|s| s.agent.is_some()).collect();
        crate::report::totals(&spend, |s| s.agent.as_deref().unwrap_or_default())
    };
    Ok(Json(json!({
        "serper": serper,
        "moonshot": moonshot,
        "deepseek": deepseek,
        "models": {
            "today": model_usage(&engine, &today).await?,
            "month": model_usage(&engine, &month).await?,
        },
        "users": {
            "today": users(crate::report::spend(&engine.pool, &today, None).await?),
            "month": users(crate::report::spend(&engine.pool, &month, None).await?),
        },
        "agents": {
            "today": agents(crate::report::spend(&engine.pool, &today, None).await?),
            "month": agents(crate::report::spend(&engine.pool, &month, None).await?),
        },
        "quota_exhausted": exhausted,
        "console_url": CONSOLE_URL,
    })))
}

#[derive(Default, serde::Serialize)]
struct BulgarianRow {
    model: String,
    replies: usize,
    /// Read by the proofreader, and of those, how many it changed and where.
    proofread: usize,
    with_fixes: usize,
    fixes: usize,
    words: usize,
    cost: f64,
    /// Replies that still reached the person with a word in the wrong script.
    mixed: usize,
}

/// The Bulgarian replies of a window, per model, as the proofreader found them (#356).
async fn bulgarian_since(engine: &Engine, since: &str) -> anyhow::Result<Value> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT coalesce(json_extract(t.trace, '$.model'), ''), coalesce(json_extract(t.trace, '$.notes'), '[]'), \
         a.content FROM traces t JOIN messages a ON a.id = t.assistant_message_id \
         WHERE json_extract(t.trace, '$.started_at') >= ?",
    )
    .bind(since)
    .fetch_all(&engine.pool)
    .await?;
    let mut by: Vec<BulgarianRow> = Vec::new();
    let mut words_left: Vec<String> = Vec::new();
    for (model, notes, content) in rows {
        let cyrillic = content
            .chars()
            .filter(|c| ('\u{0400}'..='\u{04FF}').contains(c))
            .count();
        let latin = content.chars().filter(char::is_ascii_alphabetic).count();
        if model.is_empty()
            || model == crate::chorus::CHORUS
            || cyrillic < 40
            || cyrillic < 2 * latin
        {
            continue;
        }
        let at = by.iter().position(|r| r.model == model).unwrap_or_else(|| {
            by.push(BulgarianRow {
                model: model.clone(),
                ..BulgarianRow::default()
            });
            by.len() - 1
        });
        let row = &mut by[at];
        row.replies += 1;
        let notes: Vec<String> = serde_json::from_str(&notes).unwrap_or_default();
        if let Some(note) = notes.iter().find(|n| n.starts_with("proofread by ")) {
            let cost = note
                .split_once("($")
                .and_then(|(_, rest)| rest.split_once(')'))
                .and_then(|(usd, _)| usd.parse::<f64>().ok())
                .unwrap_or(0.0);
            let fixed = note
                .split_once("): ")
                .and_then(|(_, rest)| rest.split_once(" fixed"))
                .and_then(|(n, _)| n.parse::<usize>().ok())
                .unwrap_or(0);
            row.proofread += 1;
            row.with_fixes += usize::from(fixed > 0);
            row.fixes += fixed;
            row.words += content.split_whitespace().count();
            row.cost += cost;
        }
        let left = crate::reply_text::foreign_words(&content, crate::lang::Lang::Bg);
        row.mixed += usize::from(!left.is_empty());
        for word in left {
            if !words_left.contains(&word) && words_left.len() < 20 {
                words_left.push(word);
            }
        }
    }
    by.sort_by_key(|r| std::cmp::Reverse(r.replies));
    Ok(json!({ "models": by, "words_left": words_left }))
}

async fn bulgarian(State(engine): State<Engine>, _: Admin) -> Result<Json<Value>, ApiError> {
    let now = time::OffsetDateTime::now_utc();
    let ago = |days: i64| {
        let then = now - time::Duration::days(days);
        format!("{}T00:00:00Z", then.date())
    };
    Ok(Json(json!({
        "week": bulgarian_since(&engine, &ago(7)).await?,
        "month": bulgarian_since(&engine, &ago(30)).await?,
    })))
}

#[derive(Deserialize)]
struct FeedbackSince {
    since: String,
}

#[derive(serde::Serialize, FromRow)]
struct ProductFeedback {
    id: String,
    user_id: String,
    chat_id: Option<String>,
    page: Option<String>,
    app_version: Option<String>,
    created_at: String,
    message: Option<String>,
    attach_chat: bool,
}

async fn product_feedback(
    _: Admin,
    State(engine): State<Engine>,
    axum::extract::Query(query): axum::extract::Query<FeedbackSince>,
) -> Result<Json<Vec<ProductFeedback>>, ApiError> {
    let since: jiff::Timestamp = query.since.parse().map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "since must be an ISO timestamp with timezone",
        )
    })?;
    let rows = sqlx::query_as::<_, ProductFeedback>(
        "SELECT id, user_id, chat_id, page, app_version, created_at, comment AS message, attach_chat \
         FROM feedback WHERE rating IS NULL AND julianday(created_at) > julianday(?) ORDER BY created_at, id"
    ).bind(since.to_string()).fetch_all(&engine.pool).await.map_err(anyhow::Error::from)?;
    Ok(Json(rows))
}

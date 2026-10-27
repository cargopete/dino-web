use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;
use sqlx::FromRow;
use sqlx::SqlitePool;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::sqlite::SqliteJournalMode;
use sqlx::sqlite::SqlitePoolOptions;
use uuid::Uuid;

/// Until accounts exist, everyone is this user. Every row is already keyed by
/// user, so phase 2 changes who is asking, not the schema.
pub const LOCAL_USER: &str = "local";

pub async fn open(path: &str) -> Result<SqlitePool> {
    if let Some(parent) = Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{path}"))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    sqlx::query("INSERT OR IGNORE INTO users (id, name) VALUES (?, 'Local')")
        .bind(LOCAL_USER)
        .execute(&pool)
        .await?;
    Ok(pool)
}

pub fn new_id() -> String {
    Uuid::now_v7().to_string()
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: String,
    pub role: String,
    pub content: String,
    pub sources: Vec<Source>,
    pub created_at: String,
}

#[derive(FromRow)]
struct MessageRow {
    id: String,
    role: String,
    content: String,
    sources: String,
    created_at: String,
}

impl From<MessageRow> for Message {
    fn from(row: MessageRow) -> Self {
        Self {
            id: row.id,
            role: row.role,
            content: row.content,
            sources: serde_json::from_str(&row.sources).unwrap_or_default(),
            created_at: row.created_at,
        }
    }
}

pub async fn list_chats(pool: &SqlitePool, user: &str) -> Result<Vec<Chat>> {
    Ok(sqlx::query_as(
        "SELECT id, title, updated_at FROM chats WHERE user_id = ? ORDER BY updated_at DESC",
    )
    .bind(user)
    .fetch_all(pool)
    .await?)
}

pub async fn create_chat(pool: &SqlitePool, user: &str) -> Result<Chat> {
    Ok(sqlx::query_as(
        "INSERT INTO chats (id, user_id, title) VALUES (?, ?, 'New chat') \
         RETURNING id, title, updated_at",
    )
    .bind(new_id())
    .bind(user)
    .fetch_one(pool)
    .await?)
}

pub async fn get_chat(pool: &SqlitePool, user: &str, chat: &str) -> Result<Option<Chat>> {
    Ok(
        sqlx::query_as("SELECT id, title, updated_at FROM chats WHERE id = ? AND user_id = ?")
            .bind(chat)
            .bind(user)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn rename_chat(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
    title: &str,
) -> Result<Option<Chat>> {
    Ok(sqlx::query_as(
        "UPDATE chats SET title = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? AND user_id = ? RETURNING id, title, updated_at",
    )
    .bind(title)
    .bind(chat)
    .bind(user)
    .fetch_optional(pool)
    .await?)
}

pub async fn delete_chat(pool: &SqlitePool, user: &str, chat: &str) -> Result<bool> {
    let done = sqlx::query("DELETE FROM chats WHERE id = ? AND user_id = ?")
        .bind(chat)
        .bind(user)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn messages(pool: &SqlitePool, chat: &str) -> Result<Vec<Message>> {
    let rows: Vec<MessageRow> = sqlx::query_as(
        "SELECT id, role, content, sources, created_at FROM messages \
         WHERE chat_id = ? ORDER BY seq",
    )
    .bind(chat)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Message::from).collect())
}

pub async fn add_message(
    pool: &SqlitePool,
    chat: &str,
    role: &str,
    content: &str,
    sources: &[Source],
) -> Result<Message> {
    let row: MessageRow = sqlx::query_as(
        "INSERT INTO messages (id, chat_id, role, content, sources) VALUES (?, ?, ?, ?, ?) \
         RETURNING id, role, content, sources, created_at",
    )
    .bind(new_id())
    .bind(chat)
    .bind(role)
    .bind(content)
    .bind(serde_json::to_string(sources)?)
    .fetch_one(pool)
    .await?;
    sqlx::query("UPDATE chats SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?")
        .bind(chat)
        .execute(pool)
        .await?;
    Ok(row.into())
}

pub async fn load_state(pool: &SqlitePool, chat: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT state FROM chat_state WHERE chat_id = ?")
            .bind(chat)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn save_state(pool: &SqlitePool, chat: &str, state: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO chat_state (chat_id, state) VALUES (?, ?) \
         ON CONFLICT(chat_id) DO UPDATE SET state = excluded.state",
    )
    .bind(chat)
    .bind(state)
    .execute(pool)
    .await?;
    Ok(())
}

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
        .busy_timeout(std::time::Duration::from_secs(8))
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    sqlx::query("INSERT OR IGNORE INTO users (id, name) VALUES (?, 'Local')")
        .bind(LOCAL_USER)
        .execute(&pool)
        .await?;
    Ok(pool)
}

/// Ghost chats: the same schema, held in memory only, so they reach neither
/// the disk, the backups nor the admin view, and a restart forgets them.
pub async fn open_ghosts() -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
    // One connection that never closes: each in-memory connection is its own
    // database, and it goes when the connection does.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

pub const GHOST_PREFIX: &str = "ghost-";

pub fn is_ghost(chat: &str) -> bool {
    chat.starts_with(GHOST_PREFIX)
}

/// A ghost chat, with the stand-in user row its foreign keys need.
pub async fn create_ghost_chat(pool: &SqlitePool, user: &str) -> Result<Chat> {
    sqlx::query("INSERT OR IGNORE INTO users (id, name) VALUES (?, '')")
        .bind(user)
        .execute(pool)
        .await?;
    Ok(sqlx::query_as(
        "INSERT INTO chats (id, user_id, title) VALUES (?, ?, 'New chat') \
         RETURNING id, title, updated_at, project_id",
    )
    .bind(format!("{GHOST_PREFIX}{}", new_id()))
    .bind(user)
    .fetch_one(pool)
    .await?)
}

/// Deletes a chat and the rows of the files shown in it that nothing else holds: no message
/// of another chat (a branch shares them) and no project. Returns their ids so the bytes can
/// go too, or `None` if the chat is not this person's.
pub async fn delete_chat_and_files(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
) -> Result<Option<Vec<String>>> {
    let mut tx = pool.begin().await?;
    let owned: Option<i64> = sqlx::query_scalar("SELECT 1 FROM chats WHERE id = ? AND user_id = ?")
        .bind(chat)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
    if owned.is_none() {
        return Ok(None);
    }
    let files: Vec<String> = sqlx::query_scalar(
        "WITH shown AS (SELECT mi.file_id AS id FROM message_images mi \
           JOIN messages m ON m.id = mi.message_id WHERE m.chat_id = ?1), \
         doomed AS (SELECT id FROM shown UNION \
           SELECT pdf_id FROM made_documents WHERE file_id IN (SELECT id FROM shown) AND pdf_id IS NOT NULL) \
         DELETE FROM files WHERE user_id = ?2 AND id IN (SELECT id FROM doomed) \
           AND id NOT IN (SELECT mi.file_id FROM message_images mi \
             JOIN messages m ON m.id = mi.message_id WHERE m.chat_id != ?1) \
           AND id NOT IN (SELECT file_id FROM project_files) \
           AND id NOT IN (SELECT file_id FROM project_file_versions) \
         RETURNING id",
    )
    .bind(chat)
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM chats WHERE id = ? AND user_id = ?")
        .bind(chat)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(files))
}

/// Ghost chats idle since `before`, uploads never sent by then, and the
/// stand-in users left with neither. Returns the chats removed.
pub async fn sweep_ghosts(pool: &SqlitePool, before: &str) -> Result<u64> {
    let chats = sqlx::query("DELETE FROM chats WHERE updated_at < ?")
        .bind(before)
        .execute(pool)
        .await?;
    sqlx::query(
        "DELETE FROM files WHERE created_at < ? \
         AND id NOT IN (SELECT file_id FROM message_images)",
    )
    .bind(before)
    .execute(pool)
    .await?;
    sqlx::query(
        "DELETE FROM users WHERE NOT EXISTS (SELECT 1 FROM chats c WHERE c.user_id = users.id) \
         AND NOT EXISTS (SELECT 1 FROM files f WHERE f.user_id = users.id)",
    )
    .execute(pool)
    .await?;
    Ok(chats.rows_affected())
}

pub fn new_id() -> String {
    Uuid::now_v7().to_string()
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub project_id: Option<String>,
    #[sqlx(default)]
    pub pinned: bool,
    /// Dancho tutors here by asking guiding questions instead of answering.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "is_false")]
    pub socratic: bool,
    /// The person's own agent this chat is with, if any.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_avatar: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub snippet: String,
    /// The picture a read page names for itself, such as a product's photo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Its text was given to the model, not only a search result's line about it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read: bool,
    #[serde(default, skip_serializing_if = "Origin::is_general")]
    pub origin: Origin,
}

/// Which part of a reply found a source: the БГ-мама pass, or everything else,
/// which would have been there with the switch off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    #[default]
    General,
    Bgmamma,
}

impl Origin {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn is_general(&self) -> bool {
        *self == Self::General
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feedback {
    pub rating: i64,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: String,
    pub role: String,
    pub content: String,
    pub sources: Vec<Source>,
    pub created_at: String,
    pub feedback: Option<Feedback>,
    pub model: Option<String>,
    pub images: Vec<crate::images::ImageRef>,
    pub files: Vec<crate::images::FileRef>,
    pub suggestions: Vec<String>,
    /// The model stopped because it hit its output limit. The text is kept,
    /// and it is not a finished reply.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    /// What the reply cost at list price, and a research reply's cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ReplyCost>,
    /// The model asked, when its backup answered instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead_of: Option<String>,
    /// The reply ran out of time to look things up, so the page offers to ask
    /// again in research. Sent once with the reply, never stored.
    #[serde(default, skip_serializing_if = "is_false")]
    pub offer_research: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReplyCost {
    pub usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<f64>,
    /// False for a flat-rate plan, whose figure is the list price only.
    pub billed: bool,
}

pub async fn set_cost(pool: &SqlitePool, message: &str, cost: &ReplyCost) -> Result<()> {
    sqlx::query("UPDATE messages SET cost = ? WHERE id = ?")
        .bind(serde_json::to_string(cost)?)
        .bind(message)
        .execute(pool)
        .await?;
    Ok(())
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(FromRow)]
struct MessageRow {
    id: String,
    role: String,
    content: String,
    sources: String,
    created_at: String,
    rating: Option<i64>,
    comment: Option<String>,
    model: Option<String>,
    suggestions: String,
    truncated: i64,
    cost: Option<String>,
    instead_of: Option<String>,
}

impl From<MessageRow> for Message {
    fn from(row: MessageRow) -> Self {
        Self {
            id: row.id,
            role: row.role,
            content: row.content,
            sources: serde_json::from_str(&row.sources).unwrap_or_default(),
            created_at: row.created_at,
            feedback: row.rating.map(|rating| Feedback {
                rating,
                comment: row.comment,
            }),
            model: row.model,
            images: Vec::new(),
            files: Vec::new(),
            suggestions: serde_json::from_str(&row.suggestions).unwrap_or_default(),
            truncated: row.truncated != 0,
            cost: row.cost.and_then(|c| serde_json::from_str(&c).ok()),
            instead_of: row.instead_of,
            offer_research: false,
        }
    }
}

const MESSAGE_COLUMNS: &str = "m.id, m.role, m.content, m.sources, m.created_at, \
     f.rating, f.comment, m.model, m.suggestions, m.truncated, m.cost, m.instead_of";

pub async fn list_chats(pool: &SqlitePool, user: &str) -> Result<Vec<Chat>> {
    Ok(sqlx::query_as(
        "SELECT c.id, c.title, c.updated_at, c.project_id, c.pinned, c.agent_id, \
         a.name AS agent_name, a.avatar AS agent_avatar FROM chats c \
         LEFT JOIN agents a ON a.id = c.agent_id WHERE c.user_id = ? \
         ORDER BY c.updated_at DESC",
    )
    .bind(user)
    .fetch_all(pool)
    .await?)
}

/// `project` must already be checked as this person's.
pub async fn create_chat(pool: &SqlitePool, user: &str, project: Option<&str>) -> Result<Chat> {
    Ok(sqlx::query_as(
        "INSERT INTO chats (id, user_id, title, project_id) VALUES (?, ?, 'New chat', ?) \
         RETURNING id, title, updated_at, project_id",
    )
    .bind(new_id())
    .bind(user)
    .bind(project)
    .fetch_one(pool)
    .await?)
}

/// `agent` must already be checked as this person's.
pub async fn create_agent_chat(pool: &SqlitePool, user: &str, agent: &str) -> Result<Chat> {
    Ok(sqlx::query_as(
        "INSERT INTO chats (id, user_id, title, agent_id) VALUES (?, ?, 'New chat', ?) \
         RETURNING id, title, updated_at, project_id, agent_id",
    )
    .bind(new_id())
    .bind(user)
    .bind(agent)
    .fetch_one(pool)
    .await?)
}

pub async fn get_chat(pool: &SqlitePool, user: &str, chat: &str) -> Result<Option<Chat>> {
    Ok(sqlx::query_as(
        "SELECT c.id, c.title, c.updated_at, c.project_id, c.pinned, c.socratic, c.agent_id, \
         a.name AS agent_name, a.avatar AS agent_avatar FROM chats c \
         LEFT JOIN agents a ON a.id = c.agent_id WHERE c.id = ? AND c.user_id = ?",
    )
    .bind(chat)
    .bind(user)
    .fetch_optional(pool)
    .await?)
}

pub async fn set_socratic(pool: &SqlitePool, user: &str, chat: &str, on: bool) -> Result<bool> {
    let done = sqlx::query("UPDATE chats SET socratic = ? WHERE id = ? AND user_id = ?")
        .bind(on)
        .bind(chat)
        .bind(user)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn rename_chat(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
    title: &str,
) -> Result<Option<Chat>> {
    Ok(sqlx::query_as(
        "UPDATE chats SET title = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? AND user_id = ? RETURNING id, title, updated_at, project_id",
    )
    .bind(title)
    .bind(chat)
    .bind(user)
    .fetch_optional(pool)
    .await?)
}

/// A title without the " (n)" that tells it apart from another chat's.
fn unnumbered(title: &str) -> &str {
    title
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once(" ("))
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(title, |(base, _)| base)
}

/// The title with the lowest " (n)" none of `taken` has, so no two chats read
/// the same and a copy of a copy is not "(2) (2)".
pub fn numbered(title: &str, taken: &[String]) -> String {
    let base = unnumbered(title);
    (2..=taken.len() + 2)
        .map(|n| format!("{base} ({n})"))
        .find(|t| !taken.contains(t))
        .expect("one of len + 1 numbers is free")
}

/// Names the chat `title`, numbered if another of this person's chats has it.
/// `None` when the chat already has that title, numbered or not.
pub async fn name_chat(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
    title: &str,
) -> Result<Option<String>> {
    let titles: Vec<(String, String)> =
        sqlx::query_as("SELECT id, title FROM chats WHERE user_id = ?")
            .bind(user)
            .fetch_all(pool)
            .await?;
    let Some(current) = titles.iter().find(|(id, _)| id == chat).map(|(_, t)| t) else {
        return Ok(None);
    };
    if unnumbered(current) == title {
        return Ok(None);
    }
    let taken: Vec<String> = titles
        .iter()
        .filter(|(id, _)| id != chat)
        .map(|(_, t)| t.clone())
        .collect();
    let named = if taken.iter().any(|t| t == title) {
        numbered(title, &taken)
    } else {
        title.to_owned()
    };
    rename_chat(pool, user, chat, &named).await?;
    Ok(Some(named))
}

/// Moves `reply`'s question and everything after it into a new chat under
/// the current title, for a subject that started there. Both chats lose their
/// saved model history and rebuild it from their messages. `None` when there
/// is no such reply, or nothing before its question to leave behind. Returns
/// the new chat and the first question left in the old one.
pub async fn split_chat(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
    reply: &str,
) -> Result<Option<(Chat, String)>> {
    let mut tx = pool.begin().await?;
    let Some((title, project)): Option<(String, Option<String>)> =
        sqlx::query_as("SELECT title, project_id FROM chats WHERE id = ? AND user_id = ?")
            .bind(chat)
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(None);
    };
    let from: Option<i64> = sqlx::query_scalar(
        "SELECT max(q.seq) FROM messages q JOIN messages a ON a.chat_id = q.chat_id \
         WHERE a.id = ? AND a.chat_id = ? AND a.role = 'assistant' \
         AND q.role = 'user' AND q.seq < a.seq",
    )
    .bind(reply)
    .bind(chat)
    .fetch_one(&mut *tx)
    .await?;
    let Some(from) = from else {
        return Ok(None);
    };
    let first: Option<String> = sqlx::query_scalar(
        "SELECT content FROM messages WHERE chat_id = ? AND role = 'user' AND seq < ? \
         ORDER BY seq LIMIT 1",
    )
    .bind(chat)
    .bind(from)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(first) = first else {
        return Ok(None);
    };
    let moved: Chat = sqlx::query_as(
        "INSERT INTO chats (id, user_id, title, project_id) VALUES (?, ?, ?, ?) \
         RETURNING id, title, updated_at, project_id",
    )
    .bind(new_id())
    .bind(user)
    .bind(&title)
    .bind(&project)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE messages SET chat_id = ? WHERE chat_id = ? AND seq >= ?")
        .bind(&moved.id)
        .bind(chat)
        .bind(from)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM chat_state WHERE chat_id IN (?, ?)")
        .bind(chat)
        .bind(&moved.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some((moved, first)))
}

/// A file shown under a message: the message, the file, its type, its title and its PDF.
type FileLink = (String, String, String, Option<String>, Option<String>);

/// `files_base` prefixes image links: the API's public origin, or empty.
pub async fn messages(pool: &SqlitePool, chat: &str, files_base: &str) -> Result<Vec<Message>> {
    let rows: Vec<MessageRow> = sqlx::query_as(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m \
         LEFT JOIN feedback f ON f.message_id = m.id \
         WHERE m.chat_id = ? ORDER BY m.seq"
    ))
    .bind(chat)
    .fetch_all(pool)
    .await?;
    let links: Vec<FileLink> = sqlx::query_as(
        "SELECT mi.message_id, mi.file_id, f.media_type, f.prompt, d.pdf_id FROM message_images mi \
         JOIN messages m ON m.id = mi.message_id JOIN files f ON f.id = mi.file_id \
         LEFT JOIN made_documents d ON d.file_id = f.id \
         WHERE m.chat_id = ? ORDER BY mi.position",
    )
    .bind(chat)
    .fetch_all(pool)
    .await?;
    let mut messages: Vec<Message> = rows.into_iter().map(Message::from).collect();
    for (message, file, media_type, title, pdf) in links {
        let Some(found) = messages.iter_mut().find(|m| m.id == message) else {
            continue;
        };
        let url = format!("{files_base}/api/files/{file}");
        if media_type.starts_with("image/") {
            found.images.push(crate::images::ImageRef { url, id: file });
        } else {
            found.files.push(crate::images::FileRef {
                name: crate::docs::filename(title.as_deref().unwrap_or_default(), &media_type),
                id: file,
                url,
                media_type,
                pdf: pdf.map(|pdf| format!("{files_base}/api/files/{pdf}")),
                contents: None,
            });
        }
    }
    Ok(messages)
}

pub async fn link_images(
    pool: &SqlitePool,
    message: &str,
    images: &[crate::images::ImageRef],
) -> Result<()> {
    for (position, image) in images.iter().enumerate() {
        sqlx::query("INSERT INTO message_images (message_id, file_id, position) VALUES (?, ?, ?)")
            .bind(message)
            .bind(&image.id)
            .bind(i64::try_from(position).unwrap_or(i64::MAX))
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Replaces what a message is linked to, for a reply that was carried on.
pub async fn relink_images(
    pool: &SqlitePool,
    message: &str,
    images: &[crate::images::ImageRef],
) -> Result<()> {
    sqlx::query("DELETE FROM message_images WHERE message_id = ?")
        .bind(message)
        .execute(pool)
        .await?;
    link_images(pool, message, images).await
}

pub async fn add_message(
    pool: &SqlitePool,
    chat: &str,
    role: &str,
    content: &str,
    sources: &[Source],
    model: Option<&str>,
) -> Result<Message> {
    let row: MessageRow = sqlx::query_as(
        "INSERT INTO messages (id, chat_id, role, content, sources, model) VALUES (?, ?, ?, ?, ?, ?) \
         RETURNING id, role, content, sources, created_at, NULL AS rating, NULL AS comment, model, suggestions, truncated, cost, instead_of",
    )
    .bind(new_id())
    .bind(chat)
    .bind(role)
    .bind(content)
    .bind(serde_json::to_string(sources)?)
    .bind(model)
    .fetch_one(pool)
    .await?;
    sqlx::query("UPDATE chats SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?")
        .bind(chat)
        .execute(pool)
        .await?;
    Ok(row.into())
}

/// The saved model history, and the `seq` of the last message it covers.
pub async fn load_state(pool: &SqlitePool, chat: &str) -> Result<Option<(String, i64)>> {
    Ok(
        sqlx::query_as("SELECT state, through_seq FROM chat_state WHERE chat_id = ?")
            .bind(chat)
            .fetch_optional(pool)
            .await?,
    )
}

/// `through` is the message id of the last message the history covers.
pub async fn save_state(pool: &SqlitePool, chat: &str, state: &str, through: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO chat_state (chat_id, state, through_seq) \
         VALUES (?, ?, (SELECT seq FROM messages WHERE id = ?)) \
         ON CONFLICT(chat_id) DO UPDATE SET state = excluded.state, through_seq = excluded.through_seq",
    )
    .bind(chat)
    .bind(state)
    .bind(through)
    .execute(pool)
    .await?;
    Ok(())
}

/// Role and text of the chat's messages after `seq`, leaving out `except`.
pub async fn transcript_after(
    pool: &SqlitePool,
    chat: &str,
    seq: i64,
    except: &str,
) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT role, content FROM messages WHERE chat_id = ? AND seq > ? AND id <> ? ORDER BY seq",
    )
    .bind(chat)
    .bind(seq)
    .bind(except)
    .fetch_all(pool)
    .await?)
}

pub async fn save_trace(
    pool: &SqlitePool,
    user_message: &str,
    assistant_message: Option<&str>,
    trace: &crate::trace::Trace,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO traces (user_message_id, assistant_message_id, trace) VALUES (?, ?, ?)",
    )
    .bind(user_message)
    .bind(assistant_message)
    .bind(serde_json::to_string(trace)?)
    .execute(pool)
    .await?;
    Ok(())
}

/// The name the person signs in with.
pub async fn account_name(pool: &SqlitePool, user: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(username, name) FROM users WHERE id = ?")
            .bind(user)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn memory(pool: &SqlitePool, user: &str) -> Result<String> {
    Ok(sqlx::query_scalar("SELECT memory FROM users WHERE id = ?")
        .bind(user)
        .fetch_optional(pool)
        .await?
        .unwrap_or_default())
}

pub async fn family_note(pool: &SqlitePool) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT note FROM family_note WHERE id = 1")
            .fetch_optional(pool)
            .await?
            .unwrap_or_default(),
    )
}

pub async fn set_family_note(pool: &SqlitePool, note: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO family_note (id, note) VALUES (1, ?) \
         ON CONFLICT (id) DO UPDATE SET note = excluded.note",
    )
    .bind(note)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_memory(pool: &SqlitePool, user: &str, memory: &str) -> Result<()> {
    sqlx::query("UPDATE users SET memory = ? WHERE id = ?")
        .bind(memory)
        .bind(user)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_instead_of(pool: &SqlitePool, message: &str, asked: &str) -> Result<()> {
    sqlx::query("UPDATE messages SET instead_of = ? WHERE id = ?")
        .bind(asked)
        .bind(message)
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes the chat's reply `reply`, to answer its question afresh. The saved
/// model history ends with that reply, so it goes too and is rebuilt from the text.
pub async fn drop_reply(pool: &SqlitePool, chat: &str, reply: &str) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM messages WHERE id = ? AND chat_id = ? AND role = 'assistant'")
        .bind(reply)
        .bind(chat)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM chat_state WHERE chat_id = ?")
        .bind(chat)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn set_truncated(pool: &SqlitePool, message: &str, truncated: bool) -> Result<()> {
    sqlx::query("UPDATE messages SET truncated = ? WHERE id = ?")
        .bind(i64::from(truncated))
        .bind(message)
        .execute(pool)
        .await?;
    Ok(())
}

/// Replaces a stored reply's text, for a continuation of one that was cut off.
pub async fn set_reply(
    pool: &SqlitePool,
    message: &str,
    content: &str,
    sources: &[Source],
    suggestions: &[String],
    truncated: bool,
) -> Result<()> {
    sqlx::query(
        "UPDATE messages SET content = ?, sources = ?, suggestions = ?, truncated = ? WHERE id = ?",
    )
    .bind(content)
    .bind(serde_json::to_string(sources)?)
    .bind(serde_json::to_string(suggestions)?)
    .bind(i64::from(truncated))
    .bind(message)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE chats SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = (SELECT chat_id FROM messages WHERE id = ?)",
    )
    .bind(message)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn previous_task(
    pool: &SqlitePool,
    chat: &str,
    excluded: Option<&str>,
) -> Result<Option<crate::routing::Task>> {
    let task: Option<String> = sqlx::query_scalar(
        "SELECT json_extract(t.trace, '$.task') FROM messages m
         LEFT JOIN traces t ON t.assistant_message_id = m.id
         WHERE m.chat_id = ? AND m.role = 'assistant' AND m.id IS NOT ?
         ORDER BY m.seq DESC, t.id DESC LIMIT 1",
    )
    .bind(chat)
    .bind(excluded)
    .fetch_optional(pool)
    .await?
    .flatten();
    Ok(task.and_then(|name| serde_json::from_value(serde_json::Value::String(name)).ok()))
}

pub async fn trace_for_reply(pool: &SqlitePool, assistant: &str) -> Result<Option<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT id, trace FROM traces WHERE assistant_message_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(assistant)
    .fetch_optional(pool)
    .await?)
}

pub async fn update_trace(pool: &SqlitePool, id: i64, trace: &crate::trace::Trace) -> Result<()> {
    sqlx::query("UPDATE traces SET trace = ? WHERE id = ?")
        .bind(serde_json::to_string(trace)?)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The latest thing a person asked in this chat, for a continuation.
pub async fn last_user_text(pool: &SqlitePool, chat: &str) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT content FROM messages WHERE chat_id = ? AND role = 'user' ORDER BY seq DESC LIMIT 1",
    )
    .bind(chat)
    .fetch_optional(pool)
    .await?
    .unwrap_or_default())
}

/// The latest reply in the chat, as its text and sources.
pub async fn last_reply(pool: &SqlitePool, chat: &str) -> Result<Option<(String, Vec<Source>)>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT content, sources FROM messages WHERE chat_id = ? AND role = 'assistant' \
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(chat)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(content, sources)| (content, serde_json::from_str(&sources).unwrap_or_default())))
}

pub async fn set_suggestions(
    pool: &SqlitePool,
    message: &str,
    suggestions: &[String],
) -> Result<()> {
    sqlx::query("UPDATE messages SET suggestions = ? WHERE id = ?")
        .bind(serde_json::to_string(suggestions)?)
        .bind(message)
        .execute(pool)
        .await?;
    Ok(())
}

/// Questions whose reply never finished or failed in a way that was recorded:
/// the server stopped while answering. They get a failed trace, once.
pub async fn mark_interrupted(pool: &SqlitePool, trace: &str) -> Result<u64> {
    let done = sqlx::query(
        "INSERT INTO traces (user_message_id, assistant_message_id, trace) \
         SELECT m.id, NULL, ? FROM messages m \
         WHERE m.role = 'user' \
           AND NOT EXISTS (SELECT 1 FROM traces t WHERE t.user_message_id = m.id) \
           AND NOT EXISTS (SELECT 1 FROM messages a WHERE a.chat_id = m.chat_id \
                           AND a.seq > m.seq AND a.role = 'assistant')",
    )
    .bind(trace)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_takes_the_next_free_number() {
        let taken = |t: &[&str]| t.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(numbered("Рила", &taken(&["Рила"])), "Рила (2)");
        assert_eq!(numbered("Рила", &taken(&["Рила", "Рила (2)"])), "Рила (3)");
        assert_eq!(
            numbered("Рила (2)", &taken(&["Рила", "Рила (2)"])),
            "Рила (3)",
            "a copy of a copy"
        );
        assert_eq!(numbered("Notes (draft)", &[]), "Notes (draft) (2)");
    }

    #[tokio::test]
    async fn a_chat_is_never_named_like_another() {
        let pool = open_ghosts().await.unwrap();
        let first = create_ghost_chat(&pool, "u").await.unwrap();
        let second = create_ghost_chat(&pool, "u").await.unwrap();
        let named = |chat: String, title: &'static str| {
            let pool = pool.clone();
            async move { name_chat(&pool, "u", &chat, title).await.unwrap() }
        };
        assert_eq!(
            named(first.id.clone(), "Рила").await.as_deref(),
            Some("Рила")
        );
        assert_eq!(
            named(second.id.clone(), "Рила").await.as_deref(),
            Some("Рила (2)")
        );
        assert_eq!(
            named(second.id.clone(), "Рила").await,
            None,
            "already so named"
        );
        assert_eq!(
            named(first.id.clone(), "Пирин").await.as_deref(),
            Some("Пирин")
        );
    }
}

//! Where a chat sits: moving it into or out of a project, pinning it, branching
//! it, and finding chats and passages within one project.

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::post;
use axum::routing::put;
use serde::Deserialize;
use serde::Serialize;
use sqlx::Sqlite;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::db;
use crate::db::Chat;

const MAX_FILE_HITS: usize = 8;
const SNIPPET_CHARS: usize = 280;
const CHAT_COLUMNS: &str = "id, title, updated_at, project_id, pinned";

type ApiResult<T> = Result<T, ApiError>;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/chats/{id}/project", put(move_chat))
        .route("/api/chats/{id}/pin", put(pin_chat))
        .route("/api/chats/{id}/branch", post(branch_chat))
        .route("/api/projects/{id}/search", get(search_project))
}

fn no_chat() -> ApiError {
    ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such chat")
}

fn no_project() -> ApiError {
    ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such project")
}

/// Ghost chats are in another database, which has no projects and keeps nothing.
fn kept_only(chat: &str) -> ApiResult<()> {
    if db::is_ghost(chat) {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_in_ghost",
            "a ghost chat is not kept, so it cannot be filed",
        ));
    }
    Ok(())
}

fn not_busy(engine: &Engine, chat: &str) -> ApiResult<()> {
    if engine.is_answering(chat) {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "busy",
            "wait for the reply to finish",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Move {
    project_id: Option<String>,
}

/// The chat's next turn is built with its new project's instructions and
/// files. Its saved model history goes, as it may call tools of the old one.
async fn move_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Move>,
) -> ApiResult<Json<Chat>> {
    kept_only(&id)?;
    not_busy(&engine, &id)?;
    if let Some(project) = &body.project_id
        && crate::projects::role(&engine.pool, &user, project)
            .await?
            .is_none()
    {
        return Err(no_project());
    }
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    let moved: Option<Chat> = sqlx::query_as(&format!(
        "UPDATE chats SET project_id = ? WHERE id = ? AND user_id = ? RETURNING {CHAT_COLUMNS}"
    ))
    .bind(&body.project_id)
    .bind(&id)
    .bind(&user)
    .fetch_optional(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    let moved = moved.ok_or_else(no_chat)?;
    sqlx::query("DELETE FROM chat_state WHERE chat_id = ?")
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(moved))
}

/// Takes a project's chats out of it before the project is deleted, so the
/// cascade leaves them.
pub async fn release(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    user: &str,
    project: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "DELETE FROM chat_state WHERE chat_id IN \
         (SELECT id FROM chats WHERE project_id = ? AND user_id = ?)",
    )
    .bind(project)
    .bind(user)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE chats SET project_id = NULL WHERE project_id = ? AND user_id = ?")
        .bind(project)
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Deserialize)]
struct Pin {
    pinned: bool,
}

async fn pin_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Pin>,
) -> ApiResult<Json<Chat>> {
    kept_only(&id)?;
    let pinned: Option<Chat> = sqlx::query_as(&format!(
        "UPDATE chats SET pinned = ? WHERE id = ? AND user_id = ? RETURNING {CHAT_COLUMNS}"
    ))
    .bind(body.pinned)
    .bind(&id)
    .bind(&user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(pinned.ok_or_else(no_chat)?))
}

#[derive(Deserialize)]
struct Branch {
    /// The reply the new chat ends with.
    reply: String,
}

/// A new chat in the same project holding a copy of everything up to and
/// including `reply`, to go on from there another way.
async fn branch_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Branch>,
) -> ApiResult<(StatusCode, Json<Chat>)> {
    kept_only(&id)?;
    let branch = branch(&engine.pool, &user, &id, &body.reply)
        .await?
        .ok_or_else(no_chat)?;
    Ok((StatusCode::CREATED, Json(branch)))
}

/// The title with the lowest " (n)" no other chat has, so a branch is told
/// apart from the chat it came from, and a branch of a branch is not "(2) (2)".
fn numbered(title: &str, taken: &[String]) -> String {
    let base = title
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once(" ("))
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(title, |(base, _)| base);
    (2..=taken.len() + 2)
        .map(|n| format!("{base} ({n})"))
        .find(|t| !taken.contains(t))
        .expect("one of len + 1 numbers is free")
}

async fn branch(
    pool: &SqlitePool,
    user: &str,
    chat: &str,
    reply: &str,
) -> anyhow::Result<Option<Chat>> {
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
    let through: Option<i64> = sqlx::query_scalar(
        "SELECT seq FROM messages WHERE id = ? AND chat_id = ? AND role = 'assistant'",
    )
    .bind(reply)
    .bind(chat)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(through) = through else {
        return Ok(None);
    };
    let taken: Vec<String> = sqlx::query_scalar("SELECT title FROM chats WHERE user_id = ?")
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
    let copy: Chat = sqlx::query_as(&format!(
        "INSERT INTO chats (id, user_id, title, project_id) VALUES (?, ?, ?, ?) \
         RETURNING {CHAT_COLUMNS}"
    ))
    .bind(db::new_id())
    .bind(user)
    .bind(numbered(&title, &taken))
    .bind(&project)
    .fetch_one(&mut *tx)
    .await?;
    let originals: Vec<String> =
        sqlx::query_scalar("SELECT id FROM messages WHERE chat_id = ? AND seq <= ? ORDER BY seq")
            .bind(chat)
            .bind(through)
            .fetch_all(&mut *tx)
            .await?;
    for original in originals {
        let new = db::new_id();
        sqlx::query(
            "INSERT INTO messages (id, chat_id, role, content, sources, created_at, model, suggestions, truncated) \
             SELECT ?, ?, role, content, sources, created_at, model, suggestions, truncated \
             FROM messages WHERE id = ?",
        )
        .bind(&new)
        .bind(&copy.id)
        .bind(&original)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO message_images (message_id, file_id, position) \
             SELECT ?, file_id, position FROM message_images WHERE message_id = ?",
        )
        .bind(&new)
        .bind(&original)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Some(copy))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

#[derive(Serialize)]
struct Passage {
    file_id: String,
    name: String,
    page: Option<i64>,
    url: String,
    snippet: String,
}

#[derive(Serialize)]
struct Found {
    chats: Vec<crate::search::Found>,
    files: Vec<Passage>,
}

/// The project's chats that say every word of `q`, and the passages of its
/// files that answer it best.
async fn search_project(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<Search>,
) -> ApiResult<Json<Found>> {
    let q = crate::api::checked_query(&query.q)?;
    if crate::projects::role(&engine.pool, &user, &id)
        .await?
        .is_none()
    {
        return Err(no_project());
    }
    let chats = crate::search::chats(&engine.pool, &user, Some(&id), q).await?;
    let ask = crate::retrieve::Ask {
        queries: vec![q.to_owned()],
        file: None,
        page: None,
        page_to: None,
        section: None,
    };
    let found = crate::projects::search(&engine.pool, engine.search(), &id, &ask).await?;
    let files = found
        .into_iter()
        .take(MAX_FILE_HITS)
        .map(|hit| {
            let anchor = hit.page.map(|p| format!("#page={p}")).unwrap_or_default();
            Passage {
                url: format!("{}/api/files/{}{anchor}", engine.files_base(), hit.file_id),
                snippet: snippet(&hit.text),
                file_id: hit.file_id,
                name: hit.name,
                page: hit.page,
            }
        })
        .collect();
    Ok(Json(Found { chats, files }))
}

/// The passage itself, without the start of the next one, on one line.
fn snippet(text: &str) -> String {
    let own = text.split("\n[continues]\n").next().unwrap_or(text);
    let line = own.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= SNIPPET_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(SNIPPET_CHARS).collect();
    if let Some(space) = cut.rfind(' ') {
        cut.truncate(space);
    }
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::numbered;

    #[test]
    fn a_branch_takes_the_next_free_number() {
        let taken = |t: &[&str]| t.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(numbered("Рила", &taken(&["Рила"])), "Рила (2)");
        assert_eq!(numbered("Рила", &taken(&["Рила", "Рила (2)"])), "Рила (3)");
        assert_eq!(
            numbered("Рила (2)", &taken(&["Рила", "Рила (2)"])),
            "Рила (3)",
            "a branch of a branch"
        );
        assert_eq!(numbered("Notes (draft)", &[]), "Notes (draft) (2)");
    }
}

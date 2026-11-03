//! Projects: chats that share instructions and files. See RFC-0005.

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::delete;
use axum::routing::get;
use axum::routing::post;
use serde::Deserialize;
use serde::Serialize;
use sqlx::FromRow;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::db;

pub const SEARCH: &str = "search_project";
/// Up to this much text in all, the files go into the system prompt whole.
pub const WHOLE_CHARS: i64 = 80_000;
const MAX_FILES: i64 = 30;
const MAX_PROJECT_CHARS: usize = 2_000_000;
const MAX_INSTRUCTIONS_CHARS: usize = 4_000;
const MAX_NAME_CHARS: usize = 80;
const PASSAGE_CHARS: usize = 1_500;
const MAX_PASSAGES: i64 = 6;

type ApiResult<T> = Result<T, ApiError>;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects", get(list).post(create))
        .route("/api/projects/{id}", get(show).patch(update).delete(remove))
        .route("/api/projects/{id}/files", post(add_file))
        .route("/api/projects/{id}/files/{file}", delete(remove_file))
}

#[derive(Serialize, FromRow)]
struct Summary {
    id: String,
    name: String,
    updated_at: String,
}

#[derive(Serialize)]
struct Project {
    id: String,
    name: String,
    updated_at: String,
    instructions: String,
    files: Vec<ProjectFile>,
    mode: &'static str,
}

#[derive(Serialize)]
struct ProjectFile {
    id: String,
    url: String,
    name: String,
    media_type: String,
    chars: i64,
}

fn not_found() -> ApiError {
    ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such project")
}

fn too_long(message: impl Into<String>) -> ApiError {
    ApiError::coded(StatusCode::BAD_REQUEST, "too_long", message)
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("a name is 1 to {MAX_NAME_CHARS} characters"),
        ));
    }
    Ok(name)
}

/// Whether the project is this person's. Every route goes through it.
pub async fn owns(pool: &SqlitePool, user: &str, project: &str) -> anyhow::Result<bool> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM projects WHERE id = ? AND user_id = ?")
            .bind(project)
            .bind(user)
            .fetch_optional(pool)
            .await?;
    Ok(found.is_some())
}

async fn list(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<Summary>>> {
    let projects = sqlx::query_as(
        "SELECT id, name, updated_at FROM projects WHERE user_id = ? ORDER BY updated_at DESC",
    )
    .bind(&user)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(projects))
}

#[derive(Deserialize)]
struct NewProject {
    name: String,
}

async fn create(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewProject>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let name = clean_name(&body.name)?;
    let id = db::new_id();
    sqlx::query("INSERT INTO projects (id, user_id, name) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(&user)
        .bind(&name)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let project = load(&engine, &user, &id).await?.ok_or_else(not_found)?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn load(engine: &Engine, user: &str, id: &str) -> anyhow::Result<Option<Project>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT name, instructions, updated_at FROM projects WHERE id = ? AND user_id = ?",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&engine.pool)
    .await?;
    let Some((name, instructions, updated_at)) = row else {
        return Ok(None);
    };
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT pf.file_id, pf.name, f.media_type, length(pf.text) FROM project_files pf \
         JOIN files f ON f.id = pf.file_id WHERE pf.project_id = ? ORDER BY pf.added_at, pf.name",
    )
    .bind(id)
    .fetch_all(&engine.pool)
    .await?;
    let total: i64 = rows.iter().map(|r| r.3).sum();
    let files = rows
        .into_iter()
        .map(|(file, name, media_type, chars)| ProjectFile {
            url: format!("{}/api/files/{file}", engine.files_base()),
            id: file,
            name,
            media_type,
            chars,
        })
        .collect();
    Ok(Some(Project {
        id: id.to_owned(),
        name,
        updated_at,
        instructions,
        files,
        mode: if total > WHOLE_CHARS {
            "search"
        } else {
            "whole"
        },
    }))
}

async fn show(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Project>> {
    Ok(Json(
        load(&engine, &user, &id).await?.ok_or_else(not_found)?,
    ))
}

#[derive(Deserialize)]
struct Change {
    name: Option<String>,
    instructions: Option<String>,
}

async fn update(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Change>,
) -> ApiResult<Json<Project>> {
    let name = body.name.as_deref().map(clean_name).transpose()?;
    let instructions = body.instructions.map(|i| i.trim().to_owned());
    if instructions
        .as_ref()
        .is_some_and(|i| i.chars().count() > MAX_INSTRUCTIONS_CHARS)
    {
        return Err(too_long(format!(
            "instructions are at most {MAX_INSTRUCTIONS_CHARS} characters"
        )));
    }
    let done = sqlx::query(
        "UPDATE projects SET name = coalesce(?, name), instructions = coalesce(?, instructions), \
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ? AND user_id = ?",
    )
    .bind(name)
    .bind(instructions)
    .bind(&id)
    .bind(&user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(Json(
        load(&engine, &user, &id).await?.ok_or_else(not_found)?,
    ))
}

async fn remove(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let done = sqlx::query("DELETE FROM projects WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewFile {
    file: String,
}

async fn add_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewFile>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    if !owns(&engine.pool, &user, &id).await? {
        return Err(not_found());
    }
    let (Some(files), Some(extractor)) = (&engine.files, &engine.extractor) else {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    };
    let stored = files
        .load(&body.file)
        .await?
        .filter(|f| f.user_id == user && f.kind == "upload" && !f.media_type.starts_with("image/"))
        .ok_or_else(|| ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file"))?;
    let (count, held): (i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(length(text)), 0) FROM project_files WHERE project_id = ?",
    )
    .bind(&id)
    .fetch_one(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if count >= MAX_FILES {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_many",
            format!("a project holds at most {MAX_FILES} files"),
        ));
    }
    let left = MAX_PROJECT_CHARS.saturating_sub(usize::try_from(held).unwrap_or(usize::MAX));
    let (text, cut) = extractor
        .text_up_to(&files.path(&body.file), &stored.media_type, left)
        .await
        .map_err(|error| {
            ApiError::coded(
                StatusCode::UNPROCESSABLE_ENTITY,
                "unreadable",
                error.to_string(),
            )
        })?;
    if cut {
        return Err(too_long(format!(
            "a project's files hold at most {MAX_PROJECT_CHARS} characters together"
        )));
    }
    if text.trim().is_empty() {
        return Err(ApiError::coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "no_text",
            "the file has no text to read; it is probably a scan",
        ));
    }
    let name = crate::docs::filename(
        stored.prompt.as_deref().unwrap_or_default(),
        &stored.media_type,
    );
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    let added = sqlx::query(
        "INSERT OR IGNORE INTO project_files (project_id, file_id, name, text) VALUES (?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&body.file)
    .bind(&name)
    .bind(&text)
    .execute(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    if added.rows_affected() > 0 {
        for (passage, page) in passages(&text) {
            sqlx::query(
                "INSERT INTO project_passages (text, project_id, file_id, page) VALUES (?, ?, ?, ?)",
            )
            .bind(passage)
            .bind(&id)
            .bind(&body.file)
            .bind(page)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
        }
        touch(&mut tx, &id).await?;
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok((
        StatusCode::CREATED,
        Json(ProjectFile {
            url: files.url(&body.file),
            id: body.file,
            name,
            media_type: stored.media_type,
            chars: i64::try_from(text.chars().count()).unwrap_or(i64::MAX),
        }),
    ))
}

async fn touch(conn: &mut sqlx::SqliteConnection, project: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE projects SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(project)
    .execute(conn)
    .await?;
    Ok(())
}

async fn remove_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    if !owns(&engine.pool, &user, &id).await? {
        return Err(not_found());
    }
    let done = sqlx::query("DELETE FROM project_files WHERE project_id = ? AND file_id = ?")
        .bind(&id)
        .bind(&file)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such file in the project",
        ));
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    touch(&mut conn, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a chat in a project is told about it.
pub struct Context {
    pub name: String,
    pub instructions: String,
    pub files: Vec<String>,
    /// Each file's name and text, when they are small enough to give whole.
    pub whole: Option<Vec<(String, String)>>,
}

impl Context {
    pub fn searchable(&self) -> bool {
        self.whole.is_none() && !self.files.is_empty()
    }
}

pub async fn context(pool: &SqlitePool, project: &str) -> anyhow::Result<Option<Context>> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name, instructions FROM projects WHERE id = ?")
            .bind(project)
            .fetch_optional(pool)
            .await?;
    let Some((name, instructions)) = row else {
        return Ok(None);
    };
    let files: Vec<(String, i64)> = sqlx::query_as(
        "SELECT name, length(text) FROM project_files WHERE project_id = ? ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let total: i64 = files.iter().map(|f| f.1).sum();
    let whole = if total > WHOLE_CHARS {
        None
    } else {
        Some(
            sqlx::query_as(
                "SELECT name, text FROM project_files WHERE project_id = ? ORDER BY added_at, name",
            )
            .bind(project)
            .fetch_all(pool)
            .await?,
        )
    };
    Ok(Some(Context {
        name,
        instructions,
        files: files.into_iter().map(|f| f.0).collect(),
        whole,
    }))
}

/// A passage found in a project's files.
pub struct Found {
    pub file_id: String,
    pub name: String,
    pub page: Option<i64>,
    pub text: String,
}

pub async fn search(pool: &SqlitePool, project: &str, query: &str) -> anyhow::Result<Vec<Found>> {
    let Some(matching) = match_query(query) else {
        return Ok(Vec::new());
    };
    let rows: Vec<(String, String, Option<i64>, String)> = sqlx::query_as(
        "SELECT project_passages.file_id, pf.name, project_passages.page, project_passages.text \
         FROM project_passages JOIN project_files pf \
           ON pf.project_id = project_passages.project_id AND pf.file_id = project_passages.file_id \
         WHERE project_passages MATCH ? AND project_passages.project_id = ? \
         ORDER BY rank LIMIT ?",
    )
    .bind(matching)
    .bind(project)
    .bind(MAX_PASSAGES)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(file_id, name, page, text)| Found {
            file_id,
            name,
            page,
            text,
        })
        .collect())
}

const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "from",
    "that",
    "this",
    "what",
    "which",
    "when",
    "where",
    "who",
    "how",
    "are",
    "was",
    "does",
    "какво",
    "какви",
    "какъв",
    "каква",
    "кога",
    "къде",
    "кой",
    "коя",
    "кое",
    "кои",
    "това",
    "тази",
    "този",
    "тези",
    "как",
    "защо",
    "има",
    "след",
    "при",
    "със",
    "във",
    "които",
    "който",
    "която",
    "което",
];

/// An FTS5 query any one of whose words may match. Longer words are matched
/// by their stem, so Bulgarian endings (-а, -ът, -ите) do not hide a passage.
fn match_query(query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let len = word.chars().count();
        let number = word.chars().all(|c| c.is_ascii_digit());
        if (len < 3 && !(number && len > 0)) || STOPWORDS.contains(&word.as_str()) {
            continue;
        }
        let term = if len >= 5 && !number {
            let stem: String = word.chars().take((len - 2).max(4)).collect();
            format!("\"{stem}\"*")
        } else {
            format!("\"{word}\"")
        };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    terms.truncate(16);
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// The text cut into passages of about [`PASSAGE_CHARS`] at line ends, each
/// within one page or slide where the text marks them, as `extract.py` does.
fn passages(text: &str) -> Vec<(String, Option<i64>)> {
    let mut out = Vec::new();
    let mut page = None;
    let mut current = String::new();
    let mut flush = |current: &mut String, page: Option<i64>| {
        let passage = current.trim();
        if !passage.is_empty() {
            out.push((passage.to_owned(), page));
        }
        current.clear();
    };
    for line in text.lines() {
        if let Some(number) = marker(line) {
            flush(&mut current, page);
            page = Some(number);
            continue;
        }
        for piece in pieces(line) {
            if !current.is_empty()
                && current.chars().count() + piece.chars().count() + 1 > PASSAGE_CHARS
            {
                flush(&mut current, page);
            }
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(piece);
        }
    }
    flush(&mut current, page);
    out
}

fn marker(line: &str) -> Option<i64> {
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    let number = inner
        .strip_prefix("page ")
        .or_else(|| inner.strip_prefix("slide "))?;
    number.parse().ok()
}

/// A line no longer than a passage, cut at spaces where it is.
fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while rest.chars().count() > PASSAGE_CHARS {
        let limit = rest
            .char_indices()
            .nth(PASSAGE_CHARS)
            .map_or(rest.len(), |(i, _)| i);
        let cut = rest[..limit].rfind(' ').filter(|&i| i > 0).unwrap_or(limit);
        out.push(&rest[..cut]);
        rest = rest[cut..].trim_start();
    }
    if !rest.trim().is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_match_bulgarian_words_by_their_stem() {
        assert_eq!(
            match_query("Какво пише в договора за наема?").as_deref(),
            Some("\"пише\" OR \"догово\"* OR \"наем\"*")
        );
        assert_eq!(
            match_query("rent in 2025, the 5 rooms").as_deref(),
            Some("\"rent\" OR \"2025\" OR \"5\" OR \"room\"*")
        );
        assert_eq!(
            match_query("\"; DROP TABLE x --"),
            Some("\"drop\" OR \"tabl\"*".into())
        );
        assert_eq!(match_query("а и в"), None);
    }

    #[test]
    fn passages_keep_to_a_page_and_a_size() {
        let text = "[page 1]\nFirst page.\n\n[page 2]\nSecond page.";
        assert_eq!(
            passages(text),
            [
                ("First page.".to_owned(), Some(1)),
                ("Second page.".to_owned(), Some(2))
            ]
        );
        let long = "word ".repeat(1000);
        let cut = passages(&long);
        assert!(cut.len() >= 3, "{}", cut.len());
        assert!(
            cut.iter()
                .all(|(p, page)| p.chars().count() <= PASSAGE_CHARS && page.is_none())
        );
        let lines = (0..200)
            .map(|i| format!("Line {i} of a Word file"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(passages(&lines).len() > 1);
    }
}

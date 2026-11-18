//! Projects: chats that share instructions and files. See RFC-0005.

use std::fmt::Write as _;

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
pub const READ: &str = "read_project_file";
/// What one read of a file returns: enough to write from, short of the whole book.
pub const PART_CHARS: usize = 12_000;
/// Up to this much text in all, the files go into the system prompt whole.
pub const WHOLE_CHARS: i64 = 80_000;
/// Enough files for a course.
pub const MAX_FILES: i64 = 200;
/// About five textbooks. A 900-page book is under 2M characters.
pub const MAX_PROJECT_CHARS: i64 = 10_000_000;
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
        .route("/api/projects/{id}/files/{file}/retry", post(retry_file))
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
    limits: Limits,
    used: Used,
}

#[derive(Serialize)]
struct Limits {
    files: i64,
    chars: i64,
}

#[derive(Serialize)]
struct Used {
    files: i64,
    chars: i64,
}

#[derive(Serialize)]
struct ProjectFile {
    id: String,
    url: String,
    name: String,
    media_type: String,
    chars: i64,
    status: String,
    progress: i64,
    /// Pages, slides or sheets, once the reader knows how many there are.
    pages: Option<i64>,
    read_pages: i64,
    empty_pages: i64,
    ocr_pages: i64,
    error: Option<String>,
    error_code: Option<String>,
}

fn limits() -> Limits {
    Limits {
        files: MAX_FILES,
        chars: MAX_PROJECT_CHARS,
    }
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
    let rows: Vec<FileRow> = sqlx::query_as(
        "SELECT pf.file_id, pf.name, f.media_type, length(pf.text) AS chars, pf.status, pf.progress, \
         pf.pages, pf.read_pages, pf.empty_pages, pf.ocr_pages, pf.error, pf.error_code \
         FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? ORDER BY pf.added_at, pf.name",
    )
    .bind(id)
    .fetch_all(&engine.pool)
    .await?;
    let ready: i64 = rows
        .iter()
        .filter(|row| row.status == "ready")
        .map(|row| row.chars)
        .sum();
    let usage = Used {
        files: i64::try_from(rows.len()).unwrap_or(i64::MAX),
        chars: ready,
    };
    let files = rows
        .into_iter()
        .map(|row| ProjectFile {
            url: format!("{}/api/files/{}", engine.files_base(), row.file_id),
            id: row.file_id,
            name: row.name,
            media_type: row.media_type,
            chars: row.chars,
            status: row.status,
            progress: row.progress,
            pages: row.pages,
            read_pages: row.read_pages,
            empty_pages: row.empty_pages,
            ocr_pages: row.ocr_pages,
            error: row.error,
            error_code: row.error_code,
        })
        .collect();
    Ok(Some(Project {
        id: id.to_owned(),
        name,
        updated_at,
        instructions,
        files,
        mode: if ready > WHOLE_CHARS {
            "search"
        } else {
            "whole"
        },
        limits: limits(),
        used: usage,
    }))
}

#[derive(FromRow)]
struct FileRow {
    file_id: String,
    name: String,
    media_type: String,
    chars: i64,
    status: String,
    progress: i64,
    pages: Option<i64>,
    read_pages: i64,
    empty_pages: i64,
    ocr_pages: i64,
    error: Option<String>,
    error_code: Option<String>,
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
    let Some(files) = &engine.files else {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    };
    if engine.extractor.is_none() {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    }
    let stored = files
        .meta(&body.file)
        .await?
        .filter(|f| f.user_id == user && f.kind == "upload" && !f.media_type.starts_with("image/"))
        .ok_or_else(|| ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file"))?;
    if stored.bytes > i64::try_from(crate::images::MAX_PROJECT_FILE_BYTES).unwrap_or(i64::MAX) {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a project file is at most 512 MB",
        ));
    }
    let name = crate::docs::filename(
        stored.prompt.as_deref().unwrap_or_default(),
        &stored.media_type,
    );
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
    let queued = async {
        if let Some(existing) = file_in(&mut conn, &engine, &id, &body.file).await? {
            return Ok(existing);
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM project_files WHERE project_id = ?")
                .bind(&id)
                .fetch_one(&mut *conn)
                .await
                .map_err(anyhow::Error::from)?;
        if count >= MAX_FILES {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "too_many",
                format!("a project holds at most {MAX_FILES} files"),
            ));
        }
        // The same upload added twice is one file. Reading happens after this returns.
        sqlx::query(
            "INSERT INTO project_files (project_id, file_id, name, text, status, progress) \
             VALUES (?, ?, ?, '', 'queued', 0)",
        )
        .bind(&id)
        .bind(&body.file)
        .bind(&name)
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        touch(&mut conn, &id).await?;
        file_in(&mut conn, &engine, &id, &body.file)
            .await?
            .ok_or_else(not_found)
    }
    .await;
    let queued = match queued {
        Ok(file) => {
            sqlx::query("COMMIT")
                .execute(&mut *conn)
                .await
                .map_err(anyhow::Error::from)?;
            file
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
            return Err(error);
        }
    };
    let status = if queued.status == "queued" {
        crate::ingest::poke();
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(queued)))
}

async fn retry_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    if !owns(&engine.pool, &user, &id).await? {
        return Err(not_found());
    }
    let done = sqlx::query(
        "UPDATE project_files SET status = 'queued', progress = 0, read_pages = 0, pages = NULL, \
         empty_pages = 0, ocr_pages = 0, text = '', error = NULL, error_code = NULL \
         WHERE project_id = ? AND file_id = ? AND status = 'failed'",
    )
    .bind(&id)
    .bind(&file)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM project_files WHERE project_id = ? AND file_id = ?")
                .bind(&id)
                .bind(&file)
                .fetch_optional(&engine.pool)
                .await
                .map_err(anyhow::Error::from)?;
        return Err(if exists.is_some() {
            ApiError::coded(
                StatusCode::CONFLICT,
                "not_failed",
                "only a file that failed can be read again",
            )
        } else {
            ApiError::coded(
                StatusCode::NOT_FOUND,
                "not_found",
                "no such file in the project",
            )
        });
    }
    sqlx::query("DELETE FROM project_passages WHERE project_id = ? AND file_id = ?")
        .bind(&id)
        .bind(&file)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    crate::ingest::poke();
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    let file = file_in(&mut conn, &engine, &id, &file)
        .await?
        .ok_or_else(not_found)?;
    Ok((StatusCode::ACCEPTED, Json(file)))
}

async fn file_in(
    conn: &mut sqlx::SqliteConnection,
    engine: &Engine,
    project: &str,
    file: &str,
) -> ApiResult<Option<ProjectFile>> {
    let row: Option<FileRow> = sqlx::query_as(
        "SELECT pf.file_id, pf.name, f.media_type, length(pf.text) AS chars, pf.status, pf.progress, \
         pf.pages, pf.read_pages, pf.empty_pages, pf.ocr_pages, pf.error, pf.error_code \
         FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? AND pf.file_id = ?",
    )
    .bind(project)
    .bind(file)
    .fetch_optional(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(row.map(|row| ProjectFile {
        url: format!("{}/api/files/{}", engine.files_base(), row.file_id),
        id: row.file_id,
        name: row.name,
        media_type: row.media_type,
        chars: row.chars,
        status: row.status,
        progress: row.progress,
        pages: row.pages,
        read_pages: row.read_pages,
        empty_pages: row.empty_pages,
        ocr_pages: row.ocr_pages,
        error: row.error,
        error_code: row.error_code,
    }))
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
    /// Each ready file's name and length in characters.
    pub files: Vec<(String, i64)>,
    /// Each ready file's name and text, when they are small enough to give whole.
    pub whole: Option<Vec<(String, String)>>,
    /// Files still being read, or that failed, as `(name, status, error)`.
    pub pending: Vec<(String, String, Option<String>)>,
    /// Ready files that were partly OCR'd or had pages with nothing to read.
    pub gaps: Vec<String>,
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
        "SELECT name, length(text) FROM project_files \
         WHERE project_id = ? AND status = 'ready' ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let gaps: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT name, ocr_pages, empty_pages FROM project_files \
         WHERE project_id = ? AND status = 'ready' AND (ocr_pages > 0 OR empty_pages > 0) \
         ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let gaps = gaps
        .into_iter()
        .map(|(name, ocr, empty)| format!("{name}: {ocr} read by OCR, {empty} with no text"))
        .collect();
    let pending: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT name, status, error FROM project_files \
         WHERE project_id = ? AND status != 'ready' ORDER BY added_at, name",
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
                "SELECT name, text FROM project_files \
                 WHERE project_id = ? AND status = 'ready' ORDER BY added_at, name",
            )
            .bind(project)
            .fetch_all(pool)
            .await?,
        )
    };
    Ok(Some(Context {
        name,
        instructions,
        files,
        whole,
        pending,
        gaps,
    }))
}

/// One part of a file, by number or by the page it holds, as `(label, text)`.
pub async fn read(
    pool: &SqlitePool,
    project: &str,
    name: &str,
    part: Option<usize>,
    page: Option<i64>,
) -> Result<(String, String), String> {
    let files: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, text FROM project_files \
         WHERE project_id = ? AND status = 'ready' ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let wanted = name.trim().to_lowercase();
    let found = files
        .iter()
        .find(|(n, _)| n.to_lowercase() == wanted)
        .or_else(|| {
            files
                .iter()
                .find(|(n, _)| n.to_lowercase().contains(&wanted) && !wanted.is_empty())
        })
        .or_else(|| (files.len() == 1).then(|| &files[0]));
    let Some((name, text)) = found else {
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        return Err(format!(
            "there is no file \"{name}\"; the project holds: {}",
            names.join(", ")
        ));
    };
    let parts = parts(text);
    let index = match (page, part) {
        (Some(page), _) => parts
            .iter()
            .position(|p| p.lines().any(|l| marker(l) == Some(page)))
            .ok_or_else(|| format!("{name} has no page {page}"))?,
        (None, Some(part)) => part.saturating_sub(1),
        (None, None) => 0,
    };
    let total = parts.len();
    let Some(body) = parts.get(index) else {
        return Err(format!("{name} has {total} parts"));
    };
    let n = index + 1;
    let rest = if n < total {
        format!(" Parts {} to {total} follow.", n + 1)
    } else {
        " This is the end of the file.".to_owned()
    };
    Ok((
        format!("{name} {n}/{total}"),
        format!("[{name}, part {n} of {total}.]\n{body}\n[End of part {n}.{rest}]"),
    ))
}

/// The text cut at line ends into parts of about [`PART_CHARS`].
fn parts(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for line in text.lines() {
        for piece in line.chars().collect::<Vec<_>>().chunks(PART_CHARS) {
            let piece: String = piece.iter().collect();
            let last = out.last_mut().expect("never empty");
            if !last.is_empty() && last.chars().count() + piece.chars().count() > PART_CHARS {
                out.push(String::new());
            }
            let last = out.last_mut().expect("never empty");
            if !last.is_empty() {
                last.push('\n');
            }
            last.push_str(&piece);
        }
    }
    out
}

/// A passage found in a project's files.
pub struct Found {
    pub file_id: String,
    pub name: String,
    pub page: Option<i64>,
    /// Which passage of the project it is, for a file with no pages to cite.
    pub number: i64,
    /// The page was read by OCR, so a citation can say so.
    pub ocr: bool,
    /// The passage, and the start of the next one in its file.
    pub text: String,
}

/// How much of the following passage comes with a hit, as an article often
/// runs on past the cut.
const CONTINUATION_CHARS: usize = 600;

pub async fn search(pool: &SqlitePool, project: &str, query: &str) -> anyhow::Result<Vec<Found>> {
    let Some(matching) = match_query(query) else {
        return Ok(Vec::new());
    };
    let rows: Vec<(i64, String, String, Option<i64>, String)> = sqlx::query_as(
        "SELECT project_passages.rowid, project_passages.file_id, pf.name, project_passages.page, \
         project_passages.text \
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
    let mut found = Vec::with_capacity(rows.len());
    for (number, file_id, name, page, text) in rows {
        let (ocr, mut text) = strip_ocr(text);
        // Passages are written in order, so the next one has the next rowid.
        let next: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT text, page FROM project_passages WHERE rowid = ? AND project_id = ? AND file_id = ?",
        )
        .bind(number + 1)
        .bind(project)
        .bind(&file_id)
        .fetch_optional(pool)
        .await?;
        if let Some((next, next_page)) = next {
            let (_ocr, next) = strip_ocr(next);
            text.push_str("\n[continues]\n");
            if next_page != page
                && let Some(n) = next_page
            {
                let _ = writeln!(text, "[page {n}]");
            }
            text.push_str(&head(&next, CONTINUATION_CHARS));
        }
        found.push(Found {
            file_id,
            name,
            page,
            number,
            ocr,
            text,
        });
    }
    Ok(found)
}

fn strip_ocr(text: String) -> (bool, String) {
    match text.strip_prefix("(OCR)\n") {
        Some(rest) => (true, rest.to_owned()),
        None => (false, text),
    }
}

/// The first lines of `text`, up to about `limit` characters.
fn head(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if !out.is_empty() && out.chars().count() + line.chars().count() > limit {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.extend(line.chars().take(limit));
    }
    out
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
        } else if len == 4 || (number && len > 1) {
            // "наем" for "наемът", "2025" for "2025г".
            format!("\"{word}\"*")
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
/// within one page, slide or sheet where the text marks them, as `extract.py` does.
pub(crate) fn passages(text: &str) -> Vec<(String, Option<i64>)> {
    let mut out = Vec::new();
    let mut page = None;
    let mut ocr = false;
    let mut current = String::new();
    let mut flush = |current: &mut String, page: Option<i64>| {
        let passage = current.trim();
        // A page marker alone, or the OCR tag with nothing under it, is not a passage.
        if !passage.is_empty() && passage != "(OCR)" {
            out.push((passage.to_owned(), page));
        }
        current.clear();
    };
    for line in text.lines() {
        if let Some(mark) = page_mark(line) {
            flush(&mut current, page);
            page = Some(mark.number);
            ocr = mark.ocr;
            continue;
        }
        for piece in pieces(line) {
            if !current.is_empty()
                && current.chars().count() + piece.chars().count() + 1 > PASSAGE_CHARS
            {
                flush(&mut current, page);
            }
            if current.is_empty() && ocr {
                current.push_str("(OCR)");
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

/// Runs of spaces made one and blank lines at most one, as PDF text is often
/// padded to its columns, which would count against every limit here.
pub(crate) fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

fn marker(line: &str) -> Option<i64> {
    page_mark(line).map(|mark| mark.number)
}

struct PageMark {
    number: i64,
    ocr: bool,
}

/// `[page 4]`, `[page 4: ocr]`, `[page 4: no text]`, and the same for slides
/// and sheets. The note after the colon does not change the number.
fn page_mark(line: &str) -> Option<PageMark> {
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    if let Some(sheet) = inner.strip_prefix("sheet ") {
        let number = sheet.split_once(':')?.0.trim().parse().ok()?;
        return Some(PageMark { number, ocr: false });
    }
    let rest = inner
        .strip_prefix("page ")
        .or_else(|| inner.strip_prefix("slide "))?;
    let (number, note) = match rest.split_once(':') {
        Some((number, note)) => (number.trim(), note.trim()),
        None => (rest.trim(), ""),
    };
    Some(PageMark {
        number: number.parse().ok()?,
        ocr: note == "ocr",
    })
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
            Some("\"пише\"* OR \"догово\"* OR \"наем\"*")
        );
        assert_eq!(
            match_query("rent in 2025, the 5 rooms").as_deref(),
            Some("\"rent\"* OR \"2025\"* OR \"5\" OR \"room\"*")
        );
        assert_eq!(
            match_query("\"; DROP TABLE x --"),
            Some("\"drop\"* OR \"tabl\"*".into())
        );
        assert_eq!(match_query("а и в"), None);
    }

    #[test]
    fn parts_cut_at_line_ends() {
        let text = (0..3000)
            .map(|i| format!("ред {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let cut = parts(&text);
        assert!(cut.len() > 1);
        assert!(cut.iter().all(|p| p.chars().count() <= PART_CHARS));
        assert_eq!(cut.join("\n"), text);
        assert_eq!(parts(&"я".repeat(PART_CHARS * 2 + 5)).len(), 3);
    }

    #[test]
    fn padding_is_tidied_away() {
        assert_eq!(
            tidy("[page 1]   \nЧл. 1.    Текст   \n\n\n\n  Още.  \n   \n"),
            "[page 1]\nЧл. 1. Текст\n\nОще."
        );
    }

    #[test]
    fn sheets_count_as_pages() {
        let text = "[sheet 1: Бюджет: 2027]\n1 | a\n\n[sheet 2: Други]\n1 | b";
        assert_eq!(
            passages(text),
            [("1 | a".to_owned(), Some(1)), ("1 | b".to_owned(), Some(2))]
        );
        assert_eq!(marker("[sheet x]"), None);
        assert_eq!(marker("[page 4: ocr]"), Some(4));
        assert_eq!(marker("[page 5: no text]"), Some(5));
        let ocr = "[page 2: ocr]\nСканиран договор.";
        assert_eq!(
            passages(ocr),
            [("(OCR)\nСканиран договор.".to_owned(), Some(2))]
        );
        assert!(passages("[page 3: no text]").is_empty());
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

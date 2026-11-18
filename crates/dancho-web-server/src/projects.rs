//! Projects: chats that share instructions and files. See RFC-0005.

use std::collections::HashMap;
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
use crate::embed::Embedder;

pub const SEARCH: &str = "search_project";
pub const READ: &str = "read_project_file";
/// What one read of a file returns: enough to write from, short of the whole book.
pub const PART_CHARS: usize = 12_000;
/// Up to this much text in all, the files go into the system prompt whole.
pub const WHOLE_CHARS: i64 = 80_000;
const MAX_FILES: i64 = 30;
const MAX_PROJECT_CHARS: usize = 2_000_000;
const MAX_INSTRUCTIONS_CHARS: usize = 4_000;
const MAX_NAME_CHARS: usize = 80;
const PASSAGE_CHARS: usize = 1_500;
/// How many passages a search returns. Keyword search used to stop at 6.
const MAX_HITS: usize = 8;
/// Keyword candidates mixed with the embedding scores. The scan of one
/// project's vectors is the rest of the pool; a project holds at most about
/// 1,300 passages, which is a dot product, not an index.
const KEYWORD_POOL: i64 = 40;
/// How many fused hits are sent to the reranker, when there is one.
const RERANK_IN: usize = 20;
/// Added to similarity for a lexical hit, divided by its rank (1 is best).
/// Small on purpose: "the empire's fall festival" matches "why did the empire
/// fall", and a larger bonus ranks that above the passage that says the
/// realm disintegrated.
const KEYWORD_BONUS: f32 = 0.05;
/// Similarity stand-in for a keyword hit not embedded yet, so it still comes
/// back while the background job catches up.
const UNEMBEDDED: f32 = 0.35;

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
    let left = {
        let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
        room(&mut conn, &id).await?
    };
    // Raw text may be mostly padding, so it is read long and measured once tidied.
    let (raw, cut) = extractor
        .text_up_to(
            &files.path(&body.file),
            &stored.media_type,
            left.saturating_mul(4),
        )
        .await
        .map_err(|error| {
            ApiError::coded(
                StatusCode::UNPROCESSABLE_ENTITY,
                "unreadable",
                error.to_string(),
            )
        })?;
    let text = tidy(&raw);
    if cut || text.chars().count() > left {
        return Err(full());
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
    // Again: another file may have been added while this one was read.
    if text.chars().count() > room(&mut tx, &id).await? {
        return Err(full());
    }
    store(&mut tx, &id, &body.file, &name, &text).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    if let Some(index) = &engine.index {
        index.enqueue(&id, &body.file);
    }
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

/// The characters a project has left, or why it takes no more files.
async fn room(conn: &mut sqlx::SqliteConnection, project: &str) -> ApiResult<usize> {
    let (count, held): (i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(length(text)), 0) FROM project_files WHERE project_id = ?",
    )
    .bind(project)
    .fetch_one(conn)
    .await
    .map_err(anyhow::Error::from)?;
    if count >= MAX_FILES {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_many",
            format!("a project holds at most {MAX_FILES} files"),
        ));
    }
    Ok(MAX_PROJECT_CHARS.saturating_sub(usize::try_from(held).unwrap_or(usize::MAX)))
}

fn full() -> ApiError {
    too_long(format!(
        "a project's files hold at most {MAX_PROJECT_CHARS} characters together"
    ))
}

/// The file's text and its passages, unless it is in the project already.
async fn store(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    file: &str,
    name: &str,
    text: &str,
) -> anyhow::Result<()> {
    let added = sqlx::query(
        "INSERT OR IGNORE INTO project_files (project_id, file_id, name, text) VALUES (?, ?, ?, ?)",
    )
    .bind(project)
    .bind(file)
    .bind(name)
    .bind(text)
    .execute(&mut *conn)
    .await?;
    if added.rows_affected() == 0 {
        return Ok(());
    }
    for (passage, page) in passages(text) {
        sqlx::query(
            "INSERT INTO project_passages (text, project_id, file_id, page) VALUES (?, ?, ?, ?)",
        )
        .bind(passage)
        .bind(project)
        .bind(file)
        .bind(page)
        .execute(&mut *conn)
        .await?;
    }
    touch(conn, project).await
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
    /// Each file's name and length in characters.
    pub files: Vec<(String, i64)>,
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
        files,
        whole,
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
        "SELECT name, text FROM project_files WHERE project_id = ? ORDER BY added_at, name",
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
#[derive(Debug)]
pub struct Found {
    pub file_id: String,
    pub name: String,
    pub page: Option<i64>,
    /// Which passage of the project it is, for a file with no pages to cite.
    pub number: i64,
    /// The passage, and the start of the next one in its file.
    pub text: String,
}

/// How much of the following passage comes with a hit, as an article often
/// runs on past the cut.
const CONTINUATION_CHARS: usize = 600;

/// The question the model asked, plus any other wordings, at most three.
pub fn queries_of(arguments: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let query = raw.trim();
        if query.is_empty() || out.iter().any(|kept| kept == query) || out.len() >= 3 {
            return;
        }
        out.push(query.to_owned());
    };
    if let Some(query) = arguments.get("query").and_then(serde_json::Value::as_str) {
        push(query);
    }
    if let Some(list) = arguments
        .get("queries")
        .and_then(serde_json::Value::as_array)
    {
        for item in list {
            if let Some(query) = item.as_str() {
                push(query);
            }
        }
    }
    out
}

pub async fn search(
    pool: &SqlitePool,
    embedder: Option<&Embedder>,
    project: &str,
    queries: &[String],
) -> anyhow::Result<Vec<Found>> {
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    let embedder = embedder.filter(|embedder| !embedder.is_off());
    let keyword = keyword_ranks(pool, project, queries).await?;
    let cosine = match embedder {
        Some(embedder) => passage_cosine(pool, embedder, project, queries).await?,
        None => HashMap::new(),
    };
    let mut ids = fuse(&keyword, &cosine);
    if let Some(embedder) = embedder
        && embedder.can_rerank()
        && ids.len() > 1
        && let Some(query) = queries.first()
    {
        ids = rerank(pool, embedder, project, query, ids).await?;
    }
    ids.truncate(MAX_HITS);
    with_continuation(pool, project, &ids).await
}

/// Keyword rank (1 is best) per passage. An AND of the terms comes first, so
/// a passage that has every word outranks one that has a single common word;
/// the OR list fills in anything the AND missed.
async fn keyword_ranks(
    pool: &SqlitePool,
    project: &str,
    queries: &[String],
) -> anyhow::Result<HashMap<i64, usize>> {
    let mut ranks: HashMap<i64, usize> = HashMap::new();
    for query in queries {
        let terms = terms(query);
        if terms.is_empty() {
            continue;
        }
        let lists = if terms.len() == 1 {
            vec![terms[0].clone()]
        } else {
            vec![terms.join(" AND "), terms.join(" OR ")]
        };
        let mut merged = Vec::new();
        for matching in lists {
            for id in keyword_ids(pool, project, &matching).await? {
                if !merged.contains(&id) {
                    merged.push(id);
                }
            }
        }
        for (offset, id) in merged.into_iter().enumerate() {
            let rank = offset + 1;
            ranks
                .entry(id)
                .and_modify(|best| *best = (*best).min(rank))
                .or_insert(rank);
        }
    }
    Ok(ranks)
}

async fn keyword_ids(pool: &SqlitePool, project: &str, matching: &str) -> anyhow::Result<Vec<i64>> {
    let ids = sqlx::query_scalar(
        "SELECT project_passages.rowid FROM project_passages \
         WHERE project_passages MATCH ? AND project_passages.project_id = ? \
         ORDER BY rank LIMIT ?",
    )
    .bind(matching)
    .bind(project)
    .bind(KEYWORD_POOL)
    .fetch_all(pool)
    .await?;
    Ok(ids)
}

/// Best cosine of each embedded passage against any of the queries. A
/// passage stored as several chunks contributes its closest chunk, so the
/// sentence at the end of a long passage still counts.
async fn passage_cosine(
    pool: &SqlitePool,
    embedder: &Embedder,
    project: &str,
    queries: &[String],
) -> anyhow::Result<HashMap<i64, f32>> {
    let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT passage_id, vector FROM project_passage_vectors \
         WHERE project_id = ? AND model = ?",
    )
    .bind(project)
    .bind(embedder.model_id())
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(HashMap::new());
    }
    let vectors = match embedder.embed(queries).await {
        Ok(vectors) if vectors.len() == queries.len() => vectors,
        Ok(_) => {
            tracing::warn!("project embedding returned an unexpected shape; keyword search only");
            return Ok(HashMap::new());
        }
        Err(error) => {
            tracing::warn!("project embedding failed, keyword search only: {error:#}");
            return Ok(HashMap::new());
        }
    };
    let mut best: HashMap<i64, f32> = HashMap::new();
    for (id, blob) in rows {
        let Some(passage) = decode_vector(&blob) else {
            continue;
        };
        let mut score = f32::MIN;
        for query in &vectors {
            if query.len() == passage.len() {
                score = score.max(dot(query, &passage));
            }
        }
        if score.is_finite() {
            best.entry(id)
                .and_modify(|kept| *kept = kept.max(score))
                .or_insert(score);
        }
    }
    Ok(best)
}

/// Similarity, plus a small bonus for a lexical hit. With no vectors at all
/// this is the keyword order, which is what search did before embeddings.
fn fuse(keyword: &HashMap<i64, usize>, cosine: &HashMap<i64, f32>) -> Vec<i64> {
    if cosine.is_empty() {
        let mut ids: Vec<(i64, usize)> = keyword.iter().map(|(&id, &rank)| (id, rank)).collect();
        ids.sort_by_key(|(_, rank)| *rank);
        return ids.into_iter().map(|(id, _)| id).collect();
    }
    let mut ids: Vec<i64> = keyword.keys().copied().collect();
    for id in cosine.keys() {
        if !keyword.contains_key(id) {
            ids.push(*id);
        }
    }
    let mut scored: Vec<(i64, f32)> = ids
        .into_iter()
        .map(|id| {
            let mut score = cosine.get(&id).copied().unwrap_or(UNEMBEDDED);
            if let Some(rank) = keyword.get(&id) {
                let rank = u16::try_from(*rank).unwrap_or(u16::MAX);
                score += KEYWORD_BONUS / f32::from(rank);
            }
            (id, score)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(id, _)| id).collect()
}

async fn rerank(
    pool: &SqlitePool,
    embedder: &Embedder,
    project: &str,
    query: &str,
    mut ids: Vec<i64>,
) -> anyhow::Result<Vec<i64>> {
    ids.truncate(RERANK_IN);
    let loaded = load_passages(pool, project, &ids).await?;
    let documents: Vec<String> = ids
        .iter()
        .filter_map(|id| loaded.get(id).map(|row| row.4.clone()))
        .collect();
    let Some(order) = embedder.rerank(query, &documents).await else {
        return Ok(ids);
    };
    // `documents` skipped ids that had no row, so the rerank indices are not
    // the same positions as `ids` when a row is missing. Rerank only when
    // every candidate loaded.
    if documents.len() != ids.len() {
        return Ok(ids);
    }
    let mut ranked = Vec::with_capacity(ids.len());
    for index in order {
        if let Some(id) = ids.get(index).copied()
            && !ranked.contains(&id)
        {
            ranked.push(id);
        }
    }
    for id in ids {
        if !ranked.contains(&id) {
            ranked.push(id);
        }
    }
    Ok(ranked)
}

type PassageRow = (i64, String, String, Option<i64>, String);

async fn load_passages(
    pool: &SqlitePool,
    project: &str,
    ids: &[i64],
) -> anyhow::Result<HashMap<i64, PassageRow>> {
    let mut loaded = HashMap::new();
    for id in ids {
        let row: Option<PassageRow> = sqlx::query_as(
            "SELECT project_passages.rowid, project_passages.file_id, pf.name, \
             project_passages.page, project_passages.text \
             FROM project_passages JOIN project_files pf \
               ON pf.project_id = project_passages.project_id AND pf.file_id = project_passages.file_id \
             WHERE project_passages.rowid = ? AND project_passages.project_id = ?",
        )
        .bind(id)
        .bind(project)
        .fetch_optional(pool)
        .await?;
        if let Some(row) = row {
            loaded.insert(row.0, row);
        }
    }
    Ok(loaded)
}

async fn with_continuation(
    pool: &SqlitePool,
    project: &str,
    ids: &[i64],
) -> anyhow::Result<Vec<Found>> {
    let loaded = load_passages(pool, project, ids).await?;
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        let Some((number, file_id, name, page, mut text)) = loaded.get(id).cloned() else {
            continue;
        };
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
            text,
        });
    }
    Ok(found)
}

fn decode_vector(blob: &[u8]) -> Option<Vec<f32>> {
    let (chunks, rest) = blob.as_chunks::<4>();
    if blob.is_empty() || !rest.is_empty() {
        return None;
    }
    Some(
        chunks
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect(),
    )
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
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

/// An FTS5 query any one of whose words may match.
#[cfg(test)]
fn match_query(query: &str) -> Option<String> {
    let terms = terms(query);
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// Quoted FTS terms. Cyrillic words of five letters or more are matched by a
/// stem two letters short (at least four), so "договора" finds "договор".
/// English is not cut that way: "contract" used to become `contra*`, which
/// also matches "contrary". A trailing plural `-s` is still stripped, and
/// the stem has to be a prefix of the word, which a Snowball stem is not.
fn terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let Some(term) = term(&word) else {
            continue;
        };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    terms.truncate(16);
    terms
}

fn term(word: &str) -> Option<String> {
    let len = word.chars().count();
    let number = !word.is_empty() && word.chars().all(|c| c.is_ascii_digit());
    if (len < 3 && !number) || STOPWORDS.contains(&word) {
        return None;
    }
    if number {
        return Some(if len > 1 {
            format!("\"{word}\"*")
        } else {
            format!("\"{word}\"")
        });
    }
    if word.chars().any(is_cyrillic) {
        return Some(if len >= 5 {
            let stem: String = word.chars().take((len - 2).max(4)).collect();
            format!("\"{stem}\"*")
        } else if len == 4 {
            format!("\"{word}\"*")
        } else {
            format!("\"{word}\"")
        });
    }
    if len == 3 {
        return Some(format!("\"{word}\""));
    }
    Some(format!("\"{}\"*", english_stem(word)))
}

fn is_cyrillic(c: char) -> bool {
    ('\u{0400}'..='\u{04FF}').contains(&c)
}

/// Embeds passages that do not yet have a vector for the active model.
/// One task: a full pass at startup, then each file as it is added.
#[derive(Clone)]
pub struct Index {
    embedder: std::sync::Arc<Embedder>,
    jobs: tokio::sync::mpsc::UnboundedSender<(String, String)>,
}

impl Index {
    pub fn spawn(pool: SqlitePool, embedder: std::sync::Arc<Embedder>) -> Self {
        let (jobs, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
        let worker = embedder.clone();
        tokio::spawn(async move {
            if let Err(error) = worker.warm().await {
                tracing::error!("project embeddings did not load: {error:#}");
            }
            if let Err(error) = backfill(&pool, &worker).await {
                tracing::error!("embedding stored project passages: {error:#}");
            }
            while let Some((project, file)) = rx.recv().await {
                if let Err(error) = embed_file(&pool, &worker, &project, &file).await {
                    tracing::warn!(project, file, "embedding a project file: {error:#}");
                }
            }
        });
        Self { embedder, jobs }
    }

    pub fn embedder(&self) -> &Embedder {
        &self.embedder
    }

    pub fn enqueue(&self, project: &str, file: &str) {
        let _ = self.jobs.send((project.to_owned(), file.to_owned()));
    }
}

/// Embeds every passage that is missing a vector for this model, and drops
/// vectors from a model that is no longer in use.
pub async fn backfill(pool: &SqlitePool, embedder: &Embedder) -> anyhow::Result<usize> {
    if embedder.is_off() {
        return Ok(0);
    }
    sqlx::query("DELETE FROM project_passage_vectors WHERE model != ?")
        .bind(embedder.model_id())
        .execute(pool)
        .await?;
    embed_missing(pool, embedder, None).await
}

async fn embed_file(
    pool: &SqlitePool,
    embedder: &Embedder,
    project: &str,
    file: &str,
) -> anyhow::Result<usize> {
    embed_missing(pool, embedder, Some((project, file))).await
}

async fn embed_missing(
    pool: &SqlitePool,
    embedder: &Embedder,
    only: Option<(&str, &str)>,
) -> anyhow::Result<usize> {
    let mut stored = 0;
    loop {
        let rows = next_passages(pool, embedder.model_id(), only).await?;
        if rows.is_empty() {
            break;
        }
        let wrote = write_vectors(pool, embedder, rows).await?;
        // A passage that produced no vector would be selected again forever.
        if wrote == 0 {
            tracing::warn!("embedding produced no vectors; leaving the rest for the next start");
            break;
        }
        stored += wrote;
    }
    if stored > 0 {
        tracing::info!(
            stored,
            model = embedder.model_id(),
            "embedded project passages"
        );
    }
    Ok(stored)
}

async fn next_passages(
    pool: &SqlitePool,
    model: &str,
    only: Option<(&str, &str)>,
) -> anyhow::Result<Vec<(i64, String, String, String)>> {
    let (wanted, project, file) = match only {
        Some((project, file)) => (Some(project), project, file),
        None => (None, "", ""),
    };
    let rows = sqlx::query_as(
        "SELECT p.rowid, p.project_id, p.file_id, p.text FROM project_passages p \
         WHERE NOT EXISTS (SELECT 1 FROM project_passage_vectors v \
           WHERE v.passage_id = p.rowid AND v.model = ?) \
         AND (? IS NULL OR (p.project_id = ? AND p.file_id = ?)) \
         LIMIT 8",
    )
    .bind(model)
    .bind(wanted)
    .bind(project)
    .bind(file)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

async fn write_vectors(
    pool: &SqlitePool,
    embedder: &Embedder,
    rows: Vec<(i64, String, String, String)>,
) -> anyhow::Result<usize> {
    let pieces: Vec<(i64, String, String, Vec<String>)> = rows
        .into_iter()
        .map(|(id, project, file, text)| {
            let chunks = crate::embed::chunks(&text, embedder.chunk_chars());
            (id, project, file, chunks)
        })
        .filter(|(_, _, _, chunks)| !chunks.is_empty())
        .collect();
    let flat: Vec<String> = pieces
        .iter()
        .flat_map(|(_, _, _, chunks)| chunks.iter().cloned())
        .collect();
    let vectors = embedder.embed(&flat).await?;
    if vectors.len() != flat.len() {
        anyhow::bail!(
            "embedding returned {} vectors for {} chunks",
            vectors.len(),
            flat.len()
        );
    }
    let mut tx = pool.begin().await?;
    let mut cursor = 0;
    let mut written = 0;
    for (id, project, file, chunks) in &pieces {
        let still: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM project_passages WHERE rowid = ? AND project_id = ? AND file_id = ?",
        )
        .bind(id)
        .bind(project)
        .bind(file)
        .fetch_optional(&mut *tx)
        .await?;
        let batch = &vectors[cursor..cursor + chunks.len()];
        cursor += chunks.len();
        if still.is_none() {
            continue;
        }
        sqlx::query("DELETE FROM project_passage_vectors WHERE passage_id = ? AND model = ?")
            .bind(id)
            .bind(embedder.model_id())
            .execute(&mut *tx)
            .await?;
        let mut stored = 0;
        for (chunk, vector) in batch.iter().enumerate() {
            if vector.iter().all(|value| *value == 0.0) {
                continue;
            }
            sqlx::query(
                "INSERT INTO project_passage_vectors \
                 (passage_id, chunk, project_id, file_id, model, vector) \
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(i64::try_from(chunk).unwrap_or(i64::MAX))
            .bind(project)
            .bind(file)
            .bind(embedder.model_id())
            .bind(encode_vector(vector))
            .execute(&mut *tx)
            .await?;
            stored += 1;
        }
        if stored > 0 {
            written += 1;
        }
    }
    tx.commit().await?;
    Ok(written)
}

fn encode_vector(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

const ENGLISH_ES: &[&str] = &["xes", "ches", "shes", "sses", "zes"];

fn english_stem(word: &str) -> String {
    if let Some(rest) = word.strip_suffix("ies").filter(|rest| rest.len() >= 3) {
        return format!("{rest}y");
    }
    if ENGLISH_ES.iter().any(|suffix| word.ends_with(suffix))
        && let Some(rest) = word.strip_suffix("es").filter(|rest| rest.len() >= 3)
    {
        return rest.to_owned();
    }
    if let Some(rest) = word
        .strip_suffix('s')
        .filter(|rest| rest.len() >= 4 && !word.ends_with("ss"))
    {
        return rest.to_owned();
    }
    word.to_owned()
}

/// The text cut into passages of about [`PASSAGE_CHARS`] at line ends, each
/// within one page, slide or sheet where the text marks them, as `extract.py` does.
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

/// Runs of spaces made one and blank lines at most one, as PDF text is often
/// padded to its columns, which would count against every limit here.
fn tidy(text: &str) -> String {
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
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    if let Some(sheet) = inner.strip_prefix("sheet ") {
        return sheet.split_once(':')?.0.parse().ok();
    }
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
            Some("\"пише\"* OR \"догово\"* OR \"наем\"*")
        );
        assert_eq!(
            match_query("rent in 2025, the 5 rooms").as_deref(),
            Some("\"rent\"* OR \"2025\"* OR \"5\" OR \"room\"*")
        );
        assert_eq!(
            match_query("\"; DROP TABLE x --"),
            Some("\"drop\"* OR \"table\"*".into())
        );
        // A two-letter cut turned "contract" into `contra*`, which also matches
        // "contrary". English keeps the word, minus a trailing plural.
        assert_eq!(
            match_query("the contract and the contrary").as_deref(),
            Some("\"contract\"* OR \"contrary\"*")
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

    #[test]
    fn a_search_takes_the_question_and_two_other_wordings() {
        let args = serde_json::json!({
            "query": " защо ",
            "queries": ["why", "защо", "third", "fourth"]
        });
        assert_eq!(queries_of(&args), ["защо", "why", "third"]);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn hybrid_search_finds_a_paraphrase_and_a_translation() {
        let filler =
            "The committee discussed the calendar, the budget lines, and the seating chart. ";
        let key = "The western realm disintegrated after decades of economic decline, military \
                   collapse, and migrating peoples crossing the frontier.";
        let mut long = String::new();
        while long.chars().count() + key.chars().count() < 1400 {
            long.push_str(filler);
        }
        long.push_str(key);
        let text = format!(
            "[page 1]\n{long}\n\n\
             [page 2]\nThe empire's fall festival is held every October in the capital, with parades and apples.\n\n\
             [page 3]\nНаемателят плаща депозит от 1000 евро при подписване на договора.\n\n\
             [page 4]\nWhisk the eggs gently and fold them into the flour before the oven is hot.\n\n\
             [page 5]\nPhotosynthesis converts sunlight into chemical energy inside the chloroplast of the leaf.\n\n\
             [page 6]\nThe derivative of a constant is zero, and the slope of a line is constant.\n\n\
             [page 7]\nThe contrary contrast between the two paintings is a matter of color, not of subject.\n"
        );
        let pool = db::open(&temp_sqlite()).await.unwrap();
        let project = db::new_id();
        let file = db::new_id();
        sqlx::query("INSERT INTO projects (id, user_id, name) VALUES (?, ?, 'Books')")
            .bind(&project)
            .bind(db::LOCAL_USER)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO files (id, user_id, kind, media_type, bytes) VALUES (?, ?, 'upload', 'text/plain', 1)",
        )
        .bind(&file)
        .bind(db::LOCAL_USER)
        .execute(&pool)
        .await
        .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        store(&mut conn, &project, &file, "book.txt", &text)
            .await
            .unwrap();
        drop(conn);

        let bulgarian = "Защо се разпадна империята?".to_owned();
        let paraphrase = "Why did the empire fall apart?".to_owned();
        // Page 1 is the realm and page 2 the festival that shares the query's
        // words. A hit also quotes the next page, so rank is by page number.
        let at = |found: &[Found], page: i64| found.iter().position(|hit| hit.page == Some(page));

        let keyword = search(&pool, None, &project, std::slice::from_ref(&bulgarian))
            .await
            .unwrap();
        assert!(
            at(&keyword, 1).is_none(),
            "keyword search matched a translation: {keyword:?}"
        );
        let keyword = search(&pool, None, &project, std::slice::from_ref(&paraphrase))
            .await
            .unwrap();
        assert!(
            at(&keyword, 1).is_none(),
            "keyword search matched a paraphrase: {keyword:?}"
        );
        assert!(
            at(&keyword, 2).is_some(),
            "keyword search missed the words it does share: {keyword:?}"
        );

        let embedder = Embedder::local(embed_cache());
        let stored = backfill(&pool, &embedder).await.unwrap();
        assert!(stored >= 1, "nothing was embedded");
        let chunks: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM project_passage_vectors \
             WHERE passage_id = (SELECT rowid FROM project_passages WHERE text LIKE '%disintegrated%' LIMIT 1)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            chunks > 1,
            "the answer sits past the model's window, so the passage needs more than one vector, got {chunks}"
        );

        let found = search(&pool, Some(&embedder), &project, &[bulgarian])
            .await
            .unwrap();
        let realm = at(&found, 1).expect("bulgarian question missed the passage");
        assert!(realm < 5, "not in the top 5: {found:?}");
        if let Some(festival) = at(&found, 2) {
            assert!(
                realm < festival,
                "the festival outranked the realm: {found:?}"
            );
        }

        let found = search(&pool, Some(&embedder), &project, &[paraphrase])
            .await
            .unwrap();
        let realm = at(&found, 1).expect("paraphrase missed the passage");
        assert!(realm < 5, "not in the top 5: {found:?}");
        if let Some(festival) = at(&found, 2) {
            assert!(
                realm < festival,
                "the festival outranked the realm: {found:?}"
            );
        }

        let found = search(&pool, Some(&embedder), &project, &["chloroplast".into()])
            .await
            .unwrap();
        assert_eq!(
            found.first().and_then(|hit| hit.page),
            Some(5),
            "an exact word was not first: {found:?}"
        );
        let found = search(&pool, Some(&embedder), &project, &["депозит".into()])
            .await
            .unwrap();
        assert_eq!(
            found.first().and_then(|hit| hit.page),
            Some(3),
            "a bulgarian keyword was not first: {found:?}"
        );

        sqlx::query("DELETE FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(&project)
            .bind(&file)
            .execute(&pool)
            .await
            .unwrap();
        let left: i64 =
            sqlx::query_scalar("SELECT count(*) FROM project_passage_vectors WHERE project_id = ?")
                .bind(&project)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(left, 0, "deleting the file left its vectors behind");
    }

    fn temp_sqlite() -> String {
        std::env::temp_dir()
            .join(format!("dancho-embed-{}.sqlite", db::new_id()))
            .to_string_lossy()
            .into_owned()
    }

    fn embed_cache() -> std::path::PathBuf {
        std::env::var_os("DANCHO_EMBED_CACHE").map_or_else(
            || {
                std::env::var_os("HOME")
                    .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
                    .join(".cache/dancho-embed")
            },
            std::path::PathBuf::from,
        )
    }
}

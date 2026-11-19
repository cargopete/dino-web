//! The document panel: a reply opened beside the chat as a document, edited by
//! hand or by asking Dancho to rewrite a selected passage. Every change is a
//! version, and any version can be restored.

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::post;
use dancho_protocol::ModelEvent;
use dancho_protocol::TurnInput;
use futures_util::StreamExt;
use serde::Deserialize;
use serde::Serialize;
use sqlx::FromRow;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::db;
use crate::db::Source;

type ApiResult<T> = Result<T, ApiError>;

/// About a 150-page report, well past what a reply can hold.
const MAX_DOCUMENT_CHARS: usize = 400_000;
const MAX_SELECTION_CHARS: usize = 40_000;
const MAX_INSTRUCTION_CHARS: usize = 2_000;
const MAX_TITLE_CHARS: usize = 200;
/// Around a selection, how much of a long document goes with it as context.
const CONTEXT_CHARS: usize = 30_000;
const REVISE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

const REVISE_PROMPT: &str = "You revise one passage of a document that the person is writing \
     with you. You are given the document, with the passage to change between <selection> and \
     </selection>, and what the person wants done to it. Reply with the new text for that \
     passage and nothing else: no preamble, no comment, no fence around it, and none of the \
     text before or after it. Write Markdown in the document's own language and style. Keep \
     its heading levels, tables and LaTeX maths, and keep each citation such as [3](https://...) \
     with the claim it supports unless that claim goes; never invent a citation or a source. \
     If the selection starts or ends mid-sentence, your text starts and ends at the same points.";

pub fn routes() -> Router<Engine> {
    Router::new()
        .route(
            "/api/chats/{id}/documents",
            get(list_documents).post(create_document),
        )
        .route(
            "/api/documents/{id}",
            get(get_document).put(save_document).delete(delete_document),
        )
        .route("/api/documents/{id}/versions/{version}", get(get_version))
        .route(
            "/api/documents/{id}/versions/{version}/restore",
            post(restore_version),
        )
        .route("/api/documents/{id}/revise", post(revise))
        .route("/api/documents/{id}/project", post(keep_in_project))
}

/// The newest version kept as a source of the chat's project, with the
/// sources it cites listed under it.
async fn keep_in_project(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<(StatusCode, Json<Vec<crate::projects::ProjectFile>>)> {
    let doc = load(&engine, &user, &id).await?;
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM chats WHERE id = ? AND user_id = ?")
            .bind(&doc.chat_id)
            .bind(&user)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?
            .flatten();
    let Some(project) = project else {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_in_project",
            "the chat is not in a project",
        ));
    };
    let text = with_cited_sources(&doc.markdown, &doc.sources);
    let added = crate::projects::keep_markdown(&engine, &user, &project, &doc.title, &text).await?;
    Ok((StatusCode::ACCEPTED, Json(added)))
}

/// Citations are links in the text; listed under it too, a later search of
/// the kept file still finds where each came from.
fn with_cited_sources(markdown: &str, sources: &[Source]) -> String {
    use std::fmt::Write as _;

    let cited: Vec<&Source> = sources
        .iter()
        .filter(|s| !s.url.is_empty() && markdown.contains(&format!("]({})", s.url)))
        .collect();
    let mut out = markdown.trim_end().to_owned();
    if !cited.is_empty() {
        out.push_str("\n\n## Sources\n");
        for (n, source) in sources.iter().enumerate() {
            if cited.iter().any(|c| c.url == source.url) {
                let _ = write!(out, "\n{}. [{}]({})", n + 1, source.title, source.url);
            }
        }
    }
    out
}

fn not_found() -> ApiError {
    ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such document")
}

fn kept_only(chat: &str) -> ApiResult<()> {
    if db::is_ghost(chat) {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_in_ghost",
            "a ghost chat keeps no documents",
        ));
    }
    Ok(())
}

fn checked_markdown(markdown: &str) -> ApiResult<()> {
    if markdown.chars().count() > MAX_DOCUMENT_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!("a document is at most {MAX_DOCUMENT_CHARS} characters"),
        ));
    }
    Ok(())
}

fn title_of(title: &str, markdown: &str) -> String {
    let title = title.trim();
    if !title.is_empty() {
        return title.chars().take(MAX_TITLE_CHARS).collect();
    }
    markdown
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("Document")
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`'))
        .take(MAX_TITLE_CHARS)
        .collect()
}

#[derive(Serialize, FromRow)]
struct Summary {
    id: String,
    title: String,
    message_id: Option<String>,
    updated_at: String,
}

async fn list_documents(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(chat): Path<String>,
) -> ApiResult<Json<Vec<Summary>>> {
    if db::is_ghost(&chat) {
        return Ok(Json(Vec::new()));
    }
    let found = sqlx::query_as::<_, Summary>(
        "SELECT id, title, message_id, updated_at FROM documents \
         WHERE chat_id = ? AND user_id = ? ORDER BY updated_at DESC",
    )
    .bind(&chat)
    .bind(&user)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(found))
}

#[derive(Deserialize)]
struct NewDocument {
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    title: String,
    markdown: String,
}

#[derive(Serialize)]
struct Version {
    id: i64,
    author: String,
    note: String,
    chars: i64,
    created_at: String,
}

#[derive(Serialize)]
struct Document {
    id: String,
    chat_id: String,
    message_id: Option<String>,
    title: String,
    sources: Vec<Source>,
    markdown: String,
    /// The version `markdown` is, the newest.
    version: i64,
    versions: Vec<Version>,
}

/// One document per reply: opening a reply again gives the one already made.
async fn create_document(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(chat): Path<String>,
    Json(body): Json<NewDocument>,
) -> ApiResult<(StatusCode, Json<Document>)> {
    kept_only(&chat)?;
    checked_markdown(&body.markdown)?;
    db::get_chat(&engine.pool, &user, &chat)
        .await?
        .ok_or_else(|| ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such chat"))?;
    let mut sources = "[]".to_owned();
    if let Some(message) = &body.message_id {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM documents WHERE chat_id = ? AND user_id = ? AND message_id = ?",
        )
        .bind(&chat)
        .bind(&user)
        .bind(message)
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
        if let Some(id) = existing {
            return Ok((StatusCode::OK, Json(load(&engine, &user, &id).await?)));
        }
        sources = sqlx::query_scalar(
            "SELECT sources FROM messages WHERE id = ? AND chat_id = ? AND role = 'assistant'",
        )
        .bind(message)
        .bind(&chat)
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(|| ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such reply"))?;
    }
    let id = db::new_id();
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    sqlx::query(
        "INSERT INTO documents (id, user_id, chat_id, message_id, title, sources) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&user)
    .bind(&chat)
    .bind(&body.message_id)
    .bind(title_of(&body.title, &body.markdown))
    .bind(&sources)
    .execute(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    let author = if body.message_id.is_some() {
        "dancho"
    } else {
        "person"
    };
    add_version(&mut tx, &id, &body.markdown, author, "").await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok((StatusCode::CREATED, Json(load(&engine, &user, &id).await?)))
}

async fn add_version(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
    markdown: &str,
    author: &str,
    note: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO document_versions (document_id, markdown, author, note) VALUES (?, ?, ?, ?)",
    )
    .bind(id)
    .bind(markdown)
    .bind(author)
    .bind(note.chars().take(MAX_INSTRUCTION_CHARS).collect::<String>())
    .execute(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    sqlx::query(
        "UPDATE documents SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(())
}

async fn load(engine: &Engine, user: &str, id: &str) -> ApiResult<Document> {
    let row: Option<(String, Option<String>, String, String)> = sqlx::query_as(
        "SELECT chat_id, message_id, title, sources FROM documents WHERE id = ? AND user_id = ?",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let (chat_id, message_id, title, sources) = row.ok_or_else(not_found)?;
    let versions: Vec<(i64, String, String, i64, String)> = sqlx::query_as(
        "SELECT id, author, note, length(markdown), created_at FROM document_versions \
         WHERE document_id = ? ORDER BY id",
    )
    .bind(id)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let version = versions.last().map_or(0, |v| v.0);
    let markdown: String =
        sqlx::query_scalar("SELECT markdown FROM document_versions WHERE id = ?")
            .bind(version)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?
            .unwrap_or_default();
    Ok(Document {
        id: id.to_owned(),
        chat_id,
        message_id,
        title,
        sources: serde_json::from_str(&sources).unwrap_or_default(),
        markdown,
        version,
        versions: versions
            .into_iter()
            .map(|(id, author, note, chars, created_at)| Version {
                id,
                author,
                note,
                chars,
                created_at,
            })
            .collect(),
    })
}

async fn get_document(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Document>> {
    Ok(Json(load(&engine, &user, &id).await?))
}

#[derive(Deserialize)]
struct Save {
    markdown: String,
    #[serde(default)]
    title: Option<String>,
    /// The version the edit was made on. A newer one means another tab or
    /// Dancho changed it meanwhile, and the edit is refused rather than lost.
    base: i64,
}

async fn save_document(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Save>,
) -> ApiResult<Json<Document>> {
    checked_markdown(&body.markdown)?;
    let current = load(&engine, &user, &id).await?;
    if body.base != current.version {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "changed",
            "the document changed since it was opened",
        ));
    }
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    if let Some(title) = &body.title {
        sqlx::query("UPDATE documents SET title = ? WHERE id = ?")
            .bind(title_of(title, &body.markdown))
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
    }
    if body.markdown != current.markdown {
        add_version(&mut tx, &id, &body.markdown, "person", "").await?;
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(load(&engine, &user, &id).await?))
}

async fn delete_document(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let done = sqlx::query("DELETE FROM documents WHERE id = ? AND user_id = ?")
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

async fn version_text(engine: &Engine, user: &str, id: &str, version: i64) -> ApiResult<String> {
    sqlx::query_scalar(
        "SELECT v.markdown FROM document_versions v JOIN documents d ON d.id = v.document_id \
         WHERE v.id = ? AND d.id = ? AND d.user_id = ?",
    )
    .bind(version)
    .bind(id)
    .bind(user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(not_found)
}

#[derive(Serialize)]
struct VersionText {
    markdown: String,
}

async fn get_version(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, version)): Path<(String, i64)>,
) -> ApiResult<Json<VersionText>> {
    Ok(Json(VersionText {
        markdown: version_text(&engine, &user, &id, version).await?,
    }))
}

/// Restoring adds the old text as the newest version, so nothing is lost.
async fn restore_version(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, version)): Path<(String, i64)>,
) -> ApiResult<Json<Document>> {
    let markdown = version_text(&engine, &user, &id, version).await?;
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    add_version(
        &mut tx,
        &id,
        &markdown,
        "person",
        &format!("restored {version}"),
    )
    .await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(load(&engine, &user, &id).await?))
}

#[derive(Deserialize)]
struct Revise {
    /// Where the selection starts in the newest version, in characters.
    start: usize,
    selection: String,
    instruction: String,
    base: i64,
    /// Look the selection up in the chat's project and cite what supports it.
    #[serde(default)]
    cite: bool,
    #[serde(default)]
    lang: crate::lang::Lang,
}

/// Of the project's passages found for a selection, how many go with it.
const CITE_PASSAGES: usize = 6;
const CITE_RULE: &str = "Passages from the project's files follow the document, each numbered \
     after the document's own sources and with its link. Add a citation like [n](link) right \
     after each claim in the selection that one of them supports, with that passage's number \
     and link exactly as given. Cite only what a passage says; change the wording only as \
     much as a citation needs, and leave a claim no passage supports as it is.";

/// The chat's project passages for a selection, numbered after `known`.
async fn passages_for(
    engine: &Engine,
    (user, chat): (&str, &str),
    selection: &str,
    known: &[Source],
    lang: crate::lang::Lang,
) -> ApiResult<Vec<crate::tools::Passage>> {
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM chats WHERE id = ? AND user_id = ?")
            .bind(chat)
            .bind(user)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?
            .flatten();
    let Some(project) = project else {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_in_project",
            "the chat is not in a project",
        ));
    };
    let ask = crate::retrieve::Ask {
        queries: vec![selection.chars().take(1_000).collect()],
        file: None,
        page: None,
        page_to: None,
        section: None,
    };
    let found =
        crate::projects::search(&engine.pool, engine.embeddings.as_deref(), &project, &ask).await?;
    let mut passages: Vec<crate::tools::Passage> = Vec::new();
    for hit in found {
        let passage = engine.project_passage(&project, lang, hit);
        let seen = known.iter().any(|s| s.url == passage.source.url)
            || passages.iter().any(|p| p.source.url == passage.source.url);
        if !seen && passages.len() < CITE_PASSAGES {
            passages.push(passage);
        }
    }
    Ok(passages)
}

fn with_passages(ask: String, passages: &[crate::tools::Passage], first: usize) -> String {
    use std::fmt::Write as _;

    let mut out = ask;
    out.push_str("\n\n<passages>");
    for (i, p) in passages.iter().enumerate() {
        let _ = write!(
            out,
            "\n[{}] {} {}\n{}\n",
            first + i,
            p.source.title,
            p.source.url,
            p.text
        );
    }
    out.push_str("</passages>");
    out
}

/// The passages the rewrite cites join the document's sources, numbered in
/// the order given; the rest are dropped and the numbers in `text` closed up.
fn cited_passages(
    text: &str,
    passages: &[crate::tools::Passage],
    known: usize,
) -> (String, Vec<Source>) {
    let mut text = text.to_owned();
    let mut added = Vec::new();
    for (i, p) in passages.iter().enumerate() {
        let link = format!("]({})", p.source.url);
        if !text.contains(&link) {
            continue;
        }
        let (was, now) = (known + i + 1, known + added.len() + 1);
        if was != now {
            text = text.replace(&format!("[{was}{link}"), &format!("[{now}{link}"));
        }
        added.push(Source {
            read: true,
            ..p.source.clone()
        });
    }
    (text, added)
}

/// Rewrites the selected passage as asked and keeps the rest of the document
/// as it was, character for character.
#[allow(clippy::too_many_lines)]
async fn revise(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Revise>,
) -> ApiResult<Json<Document>> {
    let instruction = body.instruction.trim();
    if body.selection.trim().is_empty() || instruction.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "select a passage and say what to do with it",
        ));
    }
    if body.selection.chars().count() > MAX_SELECTION_CHARS
        || instruction.chars().count() > MAX_INSTRUCTION_CHARS
    {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!("a selection is at most {MAX_SELECTION_CHARS} characters"),
        ));
    }
    let current = load(&engine, &user, &id).await?;
    if body.base != current.version {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "changed",
            "the document changed since it was opened",
        ));
    }
    let Some((before, after)) = split_at_selection(&current.markdown, body.start, &body.selection)
    else {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "changed",
            "the selection is not in the document any more",
        ));
    };
    let passages = if body.cite {
        let found = passages_for(
            &engine,
            (&user, &current.chat_id),
            &body.selection,
            &current.sources,
            body.lang,
        )
        .await?;
        if found.is_empty() {
            return Err(ApiError::coded(
                StatusCode::NOT_FOUND,
                "no_passages",
                "nothing in the project's files was found for the selection",
            ));
        }
        found
    } else {
        Vec::new()
    };
    if !crate::auth::take_message(&engine.accounts, &user, engine.daily_limit).await? {
        return Err(ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "the daily limit of {} messages is reached",
                engine.daily_limit
            ),
        ));
    }
    let mut ask = format!(
        "{}\n\nWhat to do with the selection: {instruction}",
        marked(before, &body.selection, after)
    );
    let mut prompt = REVISE_PROMPT.to_owned();
    if !passages.is_empty() {
        ask = with_passages(ask, &passages, current.sources.len() + 1);
        prompt = format!("{REVISE_PROMPT} {CITE_RULE}");
    }
    let model = reply_model(&engine, current.message_id.as_deref()).await?;
    let replacement = match tokio::time::timeout(
        REVISE_TIMEOUT,
        complete(&engine, &model, &prompt, ask.clone()),
    )
    .await
    {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(error)) => match crate::models::backup(&model, engine.offer) {
            Some(backup) => {
                tracing::warn!("revise on {model} failed, trying {backup}: {error}");
                complete(&engine, backup, &prompt, ask).await
            }
            None => Err(error),
        },
        Err(_) => Err("the model took too long".to_owned()),
    }
    .map_err(|error| {
        tracing::error!(document = %id, "revise failed: {error}");
        ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "model_failed",
            "the rewrite failed; try again",
        )
    })?;
    let replacement = cleaned(&replacement, &body.selection);
    if replacement.trim().is_empty() {
        return Err(ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "model_failed",
            "the rewrite came back empty; try again",
        ));
    }
    let (replacement, added) = cited_passages(&replacement, &passages, current.sources.len());
    let markdown = format!("{before}{replacement}{after}");
    checked_markdown(&markdown)?;
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    if !added.is_empty() {
        let mut sources = current.sources.clone();
        sources.extend(added);
        sqlx::query("UPDATE documents SET sources = ? WHERE id = ?")
            .bind(json_sources(&sources))
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
    }
    add_version(&mut tx, &id, &markdown, "dancho", instruction).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(load(&engine, &user, &id).await?))
}

/// A document Dancho wrote or changed in a reply, as the browser is told of it.
#[derive(Debug, Clone)]
pub(crate) struct Written {
    pub id: String,
    pub title: String,
    pub version: i64,
    /// How many versions it has, the newest being this one.
    pub versions: i64,
    pub chars: usize,
}

/// The chat's documents, newest first, for the prompt: id, title and length.
pub(crate) async fn listed(
    pool: &sqlx::SqlitePool,
    user: &str,
    chat: &str,
) -> anyhow::Result<Vec<(String, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.title, (SELECT length(markdown) FROM document_versions v \
         WHERE v.document_id = d.id ORDER BY v.id DESC LIMIT 1) FROM documents d \
         WHERE d.chat_id = ? AND d.user_id = ? ORDER BY d.updated_at DESC LIMIT 20",
    )
    .bind(chat)
    .bind(user)
    .fetch_all(pool)
    .await?)
}

/// The newest text of one of the person's documents in this chat: its title,
/// markdown and version.
pub(crate) async fn newest(
    pool: &sqlx::SqlitePool,
    (user, chat): (&str, &str),
    id: &str,
) -> anyhow::Result<Option<(String, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT d.title, v.markdown, v.id FROM documents d JOIN document_versions v \
         ON v.document_id = d.id WHERE d.id = ? AND d.user_id = ? AND d.chat_id = ? \
         ORDER BY v.id DESC LIMIT 1",
    )
    .bind(id)
    .bind(user)
    .bind(chat)
    .fetch_optional(pool)
    .await?)
}

/// Writes a whole document for the model: a new one, or a new version of `id`.
/// The sources are the reply's so far, which its citations are numbered by.
pub(crate) async fn write(
    pool: &sqlx::SqlitePool,
    (user, chat): (&str, &str),
    id: Option<&str>,
    (title, markdown): (&str, &str),
    sources: &[Source],
    note: &str,
) -> Result<Written, String> {
    if markdown.trim().is_empty() {
        return Err("the document is empty; give its whole text as markdown".into());
    }
    if markdown.chars().count() > MAX_DOCUMENT_CHARS {
        return Err(format!(
            "a document is at most {MAX_DOCUMENT_CHARS} characters"
        ));
    }
    let failed = |e: sqlx::Error| e.to_string();
    let mut tx = pool.begin().await.map_err(failed)?;
    let id = if let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT title FROM documents WHERE id = ? AND user_id = ? AND chat_id = ?",
        )
        .bind(id)
        .bind(user)
        .bind(chat)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?;
        let Some(kept) = found else {
            return Err(format!(
                "no document {id} in this chat; leave out the id to start a new one"
            ));
        };
        let title = if title.trim().is_empty() {
            kept
        } else {
            title_of(title, markdown)
        };
        sqlx::query("UPDATE documents SET title = ?, sources = ? WHERE id = ?")
            .bind(&title)
            .bind(json_sources(sources))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        id.to_owned()
    } else {
        let id = db::new_id();
        sqlx::query(
            "INSERT INTO documents (id, user_id, chat_id, title, sources) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(user)
        .bind(chat)
        .bind(title_of(title, markdown))
        .bind(json_sources(sources))
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
        id
    };
    add_version(&mut tx, &id, markdown, "dancho", note)
        .await
        .map_err(|_| "the document could not be saved".to_owned())?;
    tx.commit().await.map_err(failed)?;
    written(pool, &id).await
}

/// Replaces passages of a document, each found exactly once in its newest
/// version, so a long document is changed without being written again.
pub(crate) async fn edit(
    pool: &sqlx::SqlitePool,
    (user, chat): (&str, &str),
    id: &str,
    edits: &[(String, String)],
    sources: &[Source],
    note: &str,
) -> Result<Written, String> {
    if edits.is_empty() {
        return Err("give at least one edit, each with find and replace".into());
    }
    let (title, markdown, _) = newest(pool, (user, chat), id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no document {id} in this chat"))?;
    let markdown = applied(&markdown, edits)?;
    write(
        pool,
        (user, chat),
        Some(id),
        (&title, &markdown),
        sources,
        note,
    )
    .await
}

fn applied(markdown: &str, edits: &[(String, String)]) -> Result<String, String> {
    let mut out = markdown.to_owned();
    for (n, (find, replace)) in edits.iter().enumerate() {
        let n = n + 1;
        if find.is_empty() {
            return Err(format!("edit {n}: find is empty"));
        }
        match out.matches(find.as_str()).count() {
            1 => out = out.replacen(find.as_str(), replace, 1),
            0 => {
                return Err(format!(
                    "edit {n}: the text to find is not in the document as it now stands; \
                     copy it exactly, or write the document again with write_document"
                ));
            }
            many => {
                return Err(format!(
                    "edit {n}: the text to find occurs {many} times; include more of it so \
                     it is found once"
                ));
            }
        }
    }
    Ok(out)
}

fn json_sources(sources: &[Source]) -> String {
    serde_json::to_string(sources).unwrap_or_else(|_| "[]".into())
}

async fn written(pool: &sqlx::SqlitePool, id: &str) -> Result<Written, String> {
    let (title, version, chars, versions): (String, i64, i64, i64) = sqlx::query_as(
        "SELECT d.title, v.id, length(v.markdown), \
         (SELECT count(*) FROM document_versions WHERE document_id = d.id) \
         FROM documents d JOIN document_versions v \
         ON v.document_id = d.id WHERE d.id = ? ORDER BY v.id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Written {
        id: id.to_owned(),
        title,
        version,
        versions,
        chars: usize::try_from(chars).unwrap_or_default(),
    })
}

/// Documents written in a reply belong to it once it is stored, so opening
/// that reply as a document opens the one it wrote.
pub(crate) async fn belong_to(
    pool: &sqlx::SqlitePool,
    ids: &[String],
    reply: &str,
) -> anyhow::Result<()> {
    for id in ids {
        sqlx::query("UPDATE documents SET message_id = ? WHERE id = ? AND message_id IS NULL")
            .bind(reply)
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// The text before and after the selection, when it is where the browser says.
/// The browser counts UTF-16 units; a Bulgarian letter is one either way, so
/// a count in chars is close enough to find it nearby.
fn split_at_selection<'a>(
    markdown: &'a str,
    start: usize,
    selection: &str,
) -> Option<(&'a str, &'a str)> {
    let at = markdown
        .char_indices()
        .nth(start)
        .map_or(markdown.len(), |(i, _)| i);
    let found = if markdown[at..].starts_with(selection) {
        Some(at)
    } else {
        // Nearest occurrence to where it was said to be.
        markdown
            .match_indices(selection)
            .map(|(i, _)| i)
            .min_by_key(|i| i.abs_diff(at))
    }?;
    Some((&markdown[..found], &markdown[found + selection.len()..]))
}

fn floor_boundary(text: &str, mut i: usize) -> usize {
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The document with the selection marked, cut to the stretch around it when long.
fn marked(before: &str, selection: &str, after: &str) -> String {
    let before = if before.len() > CONTEXT_CHARS {
        format!(
            "[...]\n{}",
            &before[floor_boundary(before, before.len() - CONTEXT_CHARS)..]
        )
    } else {
        before.to_owned()
    };
    let after = if after.len() > CONTEXT_CHARS {
        format!("{}\n[...]", &after[..floor_boundary(after, CONTEXT_CHARS)])
    } else {
        after.to_owned()
    };
    format!("<document>\n{before}<selection>{selection}</selection>{after}\n</document>")
}

/// The passage alone: models sometimes fence it or echo the tags. The
/// selection's own leading and trailing whitespace is kept, so paragraphs
/// around it stay apart.
fn cleaned(reply: &str, selection: &str) -> String {
    let mut text = reply.trim();
    if text.starts_with("```") && text.ends_with("```") && text.len() > 6 {
        text = text[3..text.len() - 3]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric())
            .trim();
    }
    let text = text
        .trim_start_matches("<selection>")
        .trim_end_matches("</selection>")
        .trim();
    let lead = &selection[..selection.len() - selection.trim_start().len()];
    let tail = &selection[selection.trim_end().len()..];
    format!("{lead}{text}{tail}")
}

/// The model of the reply the document came from, when still offered.
async fn reply_model(engine: &Engine, message: Option<&str>) -> ApiResult<String> {
    let model: Option<String> = match message {
        Some(message) => sqlx::query_scalar("SELECT model FROM messages WHERE id = ?")
            .bind(message)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?
            .flatten(),
        None => None,
    };
    Ok(model
        .filter(|m| crate::models::is_offered(m, &engine.default_model, engine.offer))
        .unwrap_or_else(|| engine.default_model.clone()))
}

async fn complete(
    engine: &Engine,
    model: &str,
    prompt: &str,
    ask: String,
) -> Result<String, String> {
    let mut session = engine
        .sessions
        .create(model, prompt.into(), Vec::new())
        .map_err(|e| e.to_string())?;
    let mut stream = session
        .next(TurnInput::User { content: ask })
        .await
        .map_err(|e| e.to_string())?;
    let mut out = String::new();
    while let Some(event) = stream.next().await {
        if let ModelEvent::TextDelta { text } = event.map_err(|e| e.to_string())? {
            out.push_str(&text);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_is_found_where_it_was_or_nearest_to_it() {
        let doc = "# Title\n\nОтчет. Отчет.\n\nEnd.";
        let second = doc.find("Отчет.").unwrap() + "Отчет. ".len();
        let start = doc[..second].chars().count();
        let (before, after) = split_at_selection(doc, start, "Отчет.").unwrap();
        assert_eq!(before, "# Title\n\nОтчет. ");
        assert_eq!(after, "\n\nEnd.");
        let (before, _) = split_at_selection(doc, start + 3, "Отчет.").unwrap();
        assert_eq!(
            before, "# Title\n\nОтчет. ",
            "an offset a little out still finds the nearest"
        );
        assert!(split_at_selection(doc, 0, "missing").is_none());
    }

    #[test]
    fn a_long_document_goes_with_the_stretch_around_the_selection() {
        let before = "а".repeat(CONTEXT_CHARS);
        let text = marked(&before, "X", "b");
        assert!(text.starts_with("<document>\n[...]\n"));
        assert!(text.contains("<selection>X</selection>b"));
        assert!(text.len() < before.len() + 100);
    }

    #[test]
    fn a_fenced_or_tagged_reply_is_the_passage_with_the_selection_spacing() {
        assert_eq!(
            cleaned("```markdown\nNew text.\n```", "Old text.\n\n"),
            "New text.\n\n"
        );
        assert_eq!(cleaned("<selection>New</selection>", " old "), " New ");
        assert_eq!(cleaned("  New.  ", "Old."), "New.");
    }

    #[test]
    fn edits_apply_in_order_and_each_must_be_found_once() {
        let doc = "# A\n\nOne. Two. Two.";
        let edit = |f: &str, r: &str| (f.to_owned(), r.to_owned());
        assert_eq!(
            applied(doc, &[edit("One.", "Uno."), edit("Uno. Two.", "Both.")]).unwrap(),
            "# A\n\nBoth. Two."
        );
        assert!(
            applied(doc, &[edit("Two.", "x")])
                .unwrap_err()
                .contains("2 times")
        );
        assert!(
            applied(doc, &[edit("Three", "x")])
                .unwrap_err()
                .contains("not in")
        );
    }

    #[test]
    fn only_cited_passages_join_the_sources_numbered_without_gaps() {
        let passage = |url: &str| crate::tools::Passage {
            source: Source {
                title: url.into(),
                url: url.into(),
                ..Source::default()
            },
            text: String::new(),
            score: 1.0,
        };
        let passages = [passage("https://a"), passage("https://b")];
        let (text, added) = cited_passages("Claim [4](https://b).", &passages, 2);
        assert_eq!(text, "Claim [3](https://b).");
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].url, "https://b");
        assert!(added[0].read);
    }

    #[test]
    fn a_kept_document_lists_only_the_sources_it_cites() {
        let source = |url: &str| Source {
            title: "T".into(),
            url: url.into(),
            ..Source::default()
        };
        let text = with_cited_sources(
            "Text [2](https://b).",
            &[source("https://a"), source("https://b")],
        );
        assert_eq!(
            text,
            "Text [2](https://b).\n\n## Sources\n\n2. [T](https://b)"
        );
    }

    #[test]
    fn a_title_comes_from_the_first_heading_when_none_is_given() {
        assert_eq!(title_of("", "\n## Доклад за *X*\n\nText"), "Доклад за X");
        assert_eq!(title_of(" Mine ", "# Other"), "Mine");
    }
}

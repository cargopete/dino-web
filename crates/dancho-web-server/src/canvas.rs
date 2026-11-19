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
}

/// Rewrites the selected passage as asked and keeps the rest of the document
/// as it was, character for character.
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
    let ask = format!(
        "{}\n\nWhat to do with the selection: {instruction}",
        marked(before, &body.selection, after)
    );
    let model = reply_model(&engine, current.message_id.as_deref()).await?;
    let replacement =
        match tokio::time::timeout(REVISE_TIMEOUT, complete(&engine, &model, ask.clone())).await {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(error)) => match crate::models::backup(&model, engine.offer) {
                Some(backup) => {
                    tracing::warn!("revise on {model} failed, trying {backup}: {error}");
                    complete(&engine, backup, ask).await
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
    let markdown = format!("{before}{replacement}{after}");
    checked_markdown(&markdown)?;
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    add_version(&mut tx, &id, &markdown, "dancho", instruction).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(load(&engine, &user, &id).await?))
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

async fn complete(engine: &Engine, model: &str, ask: String) -> Result<String, String> {
    let mut session = engine
        .sessions
        .create(model, REVISE_PROMPT.into(), Vec::new())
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
    fn a_title_comes_from_the_first_heading_when_none_is_given() {
        assert_eq!(title_of("", "\n## Доклад за *X*\n\nText"), "Доклад за X");
        assert_eq!(title_of(" Mine ", "# Other"), "Mine");
    }
}

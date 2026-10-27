use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use futures_util::Stream;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::auth;
use crate::auth::CurrentUser;
use crate::chat::Ask;
use crate::chat::Attachment;
use crate::chat::Engine;
use crate::db;
use crate::lang::Lang;

const MAX_MESSAGE_CHARS: usize = 32_000;
const MAX_TITLE_CHARS: usize = 120;

pub fn router(engine: Engine) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/chats", get(list_chats).post(create_chat))
        .route(
            "/api/chats/{id}",
            get(get_chat).patch(rename_chat).delete(delete_chat),
        )
        .route("/api/chats/{id}/messages", post(send_message))
        .route("/api/messages/{id}/feedback", post(feedback))
        .route("/api/models", get(models))
        .route("/api/compare", post(compare))
        .route(
            "/api/uploads",
            post(upload).layer(axum::extract::DefaultBodyLimit::max(
                crate::images::MAX_DOCUMENT_BYTES + 1024,
            )),
        )
        .route("/api/files/{id}", get(file))
        .route("/api/me/memory", get(get_memory).put(put_memory))
        .merge(auth::routes())
        .merge(crate::admin::routes())
        .with_state(engine)
}

#[derive(Debug)]
pub struct ApiError(StatusCode, String, Option<&'static str>);

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self(status, message.into(), None)
    }

    /// With a stable `code` the frontend translates, as the message is English.
    pub fn coded(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self(status, message.into(), Some(code))
    }

    pub fn rate_limited() -> Self {
        Self::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many attempts; wait a few minutes",
        )
    }

    pub fn unauthorized() -> Self {
        Self::coded(StatusCode::UNAUTHORIZED, "unauthorized", "sign in first")
    }

    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "no such chat")
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1, "code": self.2 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!("request failed: {error:#}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "ok": true }))
}

async fn list_chats(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<db::Chat>>> {
    Ok(Json(db::list_chats(&engine.pool, &user).await?))
}

async fn create_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    Ok((
        StatusCode::CREATED,
        Json(db::create_chat(&engine.pool, &user).await?),
    ))
}

async fn get_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let messages = db::messages(&engine.pool, &chat.id, engine.files_base()).await?;
    Ok(Json(json!({
        "id": chat.id,
        "title": chat.title,
        "updated_at": chat.updated_at,
        "messages": messages,
    })))
}

#[derive(Deserialize)]
struct Rename {
    title: String,
}

async fn rename_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Rename>,
) -> ApiResult<Json<db::Chat>> {
    let title = body.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a title is 1 to {MAX_TITLE_CHARS} characters"
        )));
    }
    let chat = db::rename_chat(&engine.pool, &user, &id, &title)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(chat))
}

async fn delete_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    if db::delete_chat(&engine.pool, &user, &id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct NewMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    lang: Lang,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
}

const MAX_DOCUMENTS: usize = 3;

const MAX_IMAGES: usize = 4;

async fn send_message(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewMessage>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let content = body.content.trim().to_owned();
    if content.is_empty() && body.images.is_empty() && body.files.is_empty() {
        return Err(ApiError::bad_request("the message is empty"));
    }
    let model = body.model.unwrap_or_else(|| engine.default_model.clone());
    if !crate::models::is_offered(&model) {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "unknown_model",
            format!("{model} is not offered"),
        ));
    }
    if body.images.len() > MAX_IMAGES {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_IMAGES} photos per message"
        )));
    }
    if !body.images.is_empty() && !crate::models::can_see(&model) {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "model_cannot_see",
            format!("{model} cannot read photos"),
        ));
    }
    if body.files.len() > MAX_DOCUMENTS {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_DOCUMENTS} files per message"
        )));
    }
    let images = attachments(&engine, &user, &body.images).await?;
    let documents = documents(&engine, &user, &body.files).await?;
    if body.images.is_empty() && !crate::models::can_see(&model) {
        // Earlier photos are in the history the model is sent; one that cannot
        // see would fail partway into the reply instead of here.
        let photos: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM message_images mi JOIN messages m ON m.id = mi.message_id \
             WHERE m.chat_id = ? AND m.role = 'user'",
        )
        .bind(&id)
        .fetch_one(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
        if photos > 0 {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "model_cannot_see",
                format!("this chat has photos, and {model} cannot read them"),
            ));
        }
    }
    if content.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a message is at most {MAX_MESSAGE_CHARS} characters"
        )));
    }
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    let busy = engine
        .claim(&chat.id)
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "this chat is already answering"))?;
    if !auth::take_message(&engine.pool, &user, engine.daily_limit).await? {
        return Err(ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "the daily limit of {} messages is reached",
                engine.daily_limit
            ),
        ));
    }

    let (tx, rx) = mpsc::channel(64);
    let ask = Ask {
        user,
        chat,
        content,
        lang: body.lang,
        model,
        images,
        documents,
    };
    tokio::spawn(engine.reply(ask, tx, busy));
    Ok(events(rx))
}

fn events(
    rx: mpsc::Receiver<crate::chat::Event>,
) -> Sse<impl Stream<Item = Result<sse::Event, Infallible>>> {
    let stream = ReceiverStream::new(rx).map(|event| {
        Ok(sse::Event::default()
            .event(event.name())
            .data(event.data().to_string()))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct CompareBody {
    #[serde(default)]
    content: String,
    models: Vec<String>,
    #[serde(default)]
    lang: Lang,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
}

async fn compare(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<CompareBody>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let content = body.content.trim().to_owned();
    if content.is_empty() && body.images.is_empty() && body.files.is_empty() {
        return Err(ApiError::bad_request("the message is empty"));
    }
    if content.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a message is at most {MAX_MESSAGE_CHARS} characters"
        )));
    }
    let [first, second] = <[String; 2]>::try_from(body.models)
        .map_err(|_| ApiError::bad_request("compare exactly two models"))?;
    for model in [&first, &second] {
        if !crate::models::is_offered(model) {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "unknown_model",
                format!("{model} is not offered"),
            ));
        }
        if !body.images.is_empty() && !crate::models::can_see(model) {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "model_cannot_see",
                format!("{model} cannot read photos"),
            ));
        }
    }
    if first == second {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "same_model",
            "pick two different models",
        ));
    }
    if body.images.len() > MAX_IMAGES || body.files.len() > MAX_DOCUMENTS {
        return Err(ApiError::bad_request("too many attachments"));
    }
    let images = attachments(&engine, &user, &body.images).await?;
    let documents = documents(&engine, &user, &body.files).await?;
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    // Both answers are paid for before anything is made, so a refusal leaves no chat.
    if !auth::take_messages(&engine.pool, &user, engine.daily_limit, 2).await? {
        return Err(ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "a comparison needs two of today's {} messages",
                engine.daily_limit
            ),
        ));
    }
    let chat = db::create_chat(&engine.pool, &user).await?;
    let busy = engine
        .claim(&chat.id)
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "this chat is already answering"))?;
    let (tx, rx) = mpsc::channel(128);
    let ask = Ask {
        user,
        chat,
        content,
        lang: body.lang,
        model: first,
        images,
        documents,
    };
    tokio::spawn(engine.compare(ask, second, tx, busy));
    Ok(events(rx))
}

#[derive(Deserialize)]
struct FeedbackBody {
    rating: i64,
    #[serde(default)]
    comment: Option<String>,
}

const MAX_COMMENT_CHARS: usize = 2_000;

async fn feedback(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<FeedbackBody>,
) -> ApiResult<Json<db::Feedback>> {
    if body.rating != 1 && body.rating != -1 {
        return Err(ApiError::bad_request("a rating is 1 or -1"));
    }
    let comment = body
        .comment
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty());
    if comment
        .as_ref()
        .is_some_and(|c| c.chars().count() > MAX_COMMENT_CHARS)
    {
        return Err(ApiError::bad_request(format!(
            "a comment is at most {MAX_COMMENT_CHARS} characters"
        )));
    }
    // Only a reply in one of this person's own chats.
    let owned: Option<String> = sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id \
         WHERE m.id = ? AND c.user_id = ? AND m.role = 'assistant'",
    )
    .bind(&id)
    .bind(&user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if owned.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such reply"));
    }
    sqlx::query(
        "INSERT INTO feedback (message_id, user_id, rating, comment) VALUES (?, ?, ?, ?) \
         ON CONFLICT(message_id) DO UPDATE SET rating = excluded.rating, \
         comment = excluded.comment, created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(&id)
    .bind(&user)
    .bind(body.rating)
    .bind(&comment)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(db::Feedback {
        rating: body.rating,
        comment,
    }))
}

async fn models(State(engine): State<Engine>, _: CurrentUser) -> Json<Vec<crate::models::Choice>> {
    Json(crate::models::offered(&engine.default_model))
}

/// Photos the sender uploaded, read back from disk in the order given.
async fn attachments(engine: &Engine, user: &str, ids: &[String]) -> ApiResult<Vec<Attachment>> {
    let Some(files) = &engine.files else {
        return if ids.is_empty() {
            Ok(Vec::new())
        } else {
            Err(ApiError::bad_request("photos are not available"))
        };
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let file = files
            .load(id)
            .await?
            .filter(|file| file.user_id == user && file.kind == "upload")
            .ok_or_else(|| {
                ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such photo")
            })?;
        out.push(Attachment {
            image: crate::images::ImageRef {
                id: id.clone(),
                url: files.url(id),
            },
            media_type: file.media_type,
            bytes: file.bytes,
        });
    }
    Ok(out)
}

async fn upload(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let Some(files) = &engine.files else {
        return Err(ApiError::bad_request("photos are not available"));
    };
    if let Some(media_type) = crate::images::sniff_document(&body) {
        if engine.extractor.is_none() {
            return Err(ApiError::coded(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "not_supported",
                "documents are not available",
            ));
        }
        if body.len() > crate::images::MAX_DOCUMENT_BYTES {
            return Err(ApiError::coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "a document is at most 10 MB",
            ));
        }
        let name = headers
            .get("x-filename")
            .and_then(|v| v.to_str().ok())
            .map(unpercent)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("document.{}", crate::docs::extension(media_type)));
        // The stored title is the name without its extension; downloads add it back.
        let title = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_owned();
        let saved = files
            .save(&user, "upload", media_type, &body, Some(&title))
            .await?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "id": saved.id,
                "url": saved.url,
                "media_type": media_type,
                "name": crate::docs::filename(&title, media_type),
            })),
        ));
    }
    if body.len() > crate::images::MAX_UPLOAD_BYTES {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a photo is at most 5 MB",
        ));
    }
    // The bytes decide the type; the header is the client's opinion.
    let media_type = crate::images::sniff(&body).ok_or_else(|| {
        ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "send a photo (JPEG, PNG, WebP), a PDF or a Word file",
        )
    })?;
    let image = files.save(&user, "upload", media_type, &body, None).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": image.id, "url": image.url, "media_type": media_type })),
    ))
}

#[derive(Deserialize)]
struct FileQuery {
    #[serde(default)]
    download: Option<String>,
}

async fn file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<FileQuery>,
) -> ApiResult<Response> {
    let Some(files) = &engine.files else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    };
    let file = files.load(&id).await?;
    let allowed = match &file {
        Some(file) if file.user_id == user => true,
        Some(_) => crate::admin::is_admin(&engine, &user).await?,
        None => false,
    };
    let Some(file) = file.filter(|_| allowed) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    };
    // A `download` attribute is ignored across origins, so the server says it.
    // Documents always download; images only when asked.
    let document = !file.media_type.starts_with("image/");
    let disposition = if query.download.is_some() || document {
        let name =
            crate::docs::filename(file.prompt.as_deref().unwrap_or("dancho"), &file.media_type);
        let ascii: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_graphic() || c == ' ' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        // RFC 6266: a plain fallback, and the real name percent-encoded for browsers that read it.
        format!(
            "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
            percent(&name)
        )
    } else {
        "inline".to_owned()
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, file.media_type),
            (axum::http::header::CONTENT_DISPOSITION, disposition),
            (
                axum::http::header::CACHE_CONTROL,
                "private, max-age=31536000, immutable".to_owned(),
            ),
        ],
        file.bytes,
    )
        .into_response())
}

fn percent(text: &str) -> String {
    use std::fmt::Write as _;
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

/// Documents the sender uploaded, with their text read out, in the order given.
async fn documents(
    engine: &Engine,
    user: &str,
    ids: &[String],
) -> ApiResult<Vec<crate::chat::DocumentIn>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let (Some(files), Some(extractor)) = (&engine.files, &engine.extractor) else {
        return Err(ApiError::bad_request("documents are not available"));
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let file = files
            .load(id)
            .await?
            .filter(|f| {
                f.user_id == user && f.kind == "upload" && !f.media_type.starts_with("image/")
            })
            .ok_or_else(|| {
                ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file")
            })?;
        let title = file.prompt.clone().unwrap_or_default();
        let read = extractor.text(&files.path(id), &file.media_type).await;
        let (text, cut) = match read {
            Ok((text, cut)) => (Ok(text), cut),
            Err(error) => (Err(error.to_string()), false),
        };
        out.push(crate::chat::DocumentIn {
            file: crate::images::FileRef {
                id: id.clone(),
                url: files.url(id),
                name: crate::docs::filename(&title, &file.media_type),
                media_type: file.media_type,
            },
            text,
            cut,
        });
    }
    Ok(out)
}

/// `encodeURIComponent` undone; anything malformed is kept as it came.
fn unpercent(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&raw[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Deserialize, serde::Serialize)]
struct Memory {
    memory: String,
}

async fn get_memory(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Memory>> {
    Ok(Json(Memory {
        memory: db::memory(&engine.pool, &user).await?,
    }))
}

async fn put_memory(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Memory>,
) -> ApiResult<Json<Memory>> {
    let memory = body.memory.trim().to_owned();
    if memory.chars().count() > crate::chat::MAX_MEMORY_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!(
                "the note is at most {} characters",
                crate::chat::MAX_MEMORY_CHARS
            ),
        ));
    }
    db::set_memory(&engine.pool, &user, &memory).await?;
    Ok(Json(Memory { memory }))
}

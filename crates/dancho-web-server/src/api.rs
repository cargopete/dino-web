use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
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
use tokio::io::AsyncReadExt;
use tokio::io::AsyncSeekExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::auth;
use crate::auth::CurrentUser;
use crate::chat::Ask;
use crate::chat::Attachment;
use crate::chat::Engine;
use crate::db;
use crate::lang::Lang;

const MAX_MESSAGE_CHARS: usize = 32_000;
const MAX_TITLE_CHARS: usize = 120;

pub fn router(mut engine: Engine) -> Router {
    engine.ensure_ingest();
    Router::new()
        .route("/api/health", get(health))
        .route("/api/chats", get(list_chats).post(create_chat))
        .route("/api/chats/search", get(search_chats))
        .route(
            "/api/chats/{id}",
            get(get_chat).patch(rename_chat).delete(delete_chat),
        )
        .route("/api/chats/{id}/messages", post(send_message))
        .route("/api/chats/{id}/live", get(follow_reply))
        .route("/api/chats/{id}/stop", post(stop_reply))
        .route("/api/chats/{id}/split", post(split_chat))
        .route("/api/messages/{id}/feedback", post(feedback))
        .route("/api/messages/{id}/call-timing", post(call_timing))
        .route("/api/messages/{id}/misheard", post(misheard))
        .route("/api/models", get(models))
        .route(
            "/api/uploads",
            post(upload).layer(axum::extract::DefaultBodyLimit::max(
                crate::images::MAX_PROJECT_FILE_BYTES + 1024,
            )),
        )
        .route("/api/files/{id}", get(file))
        .route("/api/voice", get(voice))
        .route("/api/speak", post(speak))
        .route(
            "/api/transcribe",
            post(transcribe).layer(axum::extract::DefaultBodyLimit::max(
                crate::voice::MAX_AUDIO_BYTES + 1024,
            )),
        )
        .route("/api/me/memory", get(get_memory).put(put_memory))
        .merge(auth::routes())
        .merge(crate::admin::routes())
        .merge(crate::projects::routes())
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
    Json(json!({ "ok": true, "version": crate::VERSION, "commit": crate::COMMIT }))
}

async fn list_chats(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<db::Chat>>> {
    Ok(Json(db::list_chats(&engine.pool, &user).await?))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

/// The chats whose title or messages hold every word of `q`. Ghost chats are
/// in another database and are never among them.
async fn search_chats(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<Search>,
) -> ApiResult<Json<Vec<crate::search::Found>>> {
    use crate::search::MAX_QUERY_CHARS;
    use crate::search::MIN_QUERY_CHARS;
    let q = query.q.trim();
    if q.chars().filter(|c| c.is_alphanumeric()).count() < MIN_QUERY_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_short",
            format!("a search needs at least {MIN_QUERY_CHARS} letters or digits"),
        ));
    }
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!("a search is at most {MAX_QUERY_CHARS} characters"),
        ));
    }
    Ok(Json(crate::search::chats(&engine.pool, &user, q).await?))
}

#[derive(Deserialize, Default)]
struct Ghostly {
    #[serde(default)]
    ghost: bool,
    /// A project file may be up to 300 MB. A message attachment stays at 10 MB.
    #[serde(default)]
    project: bool,
}

#[derive(Deserialize)]
struct NewChat {
    #[serde(default)]
    ghost: bool,
    project: Option<String>,
}

async fn create_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<NewChat>,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    let chat = match (query.ghost, &query.project) {
        (true, Some(_)) => {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "not_in_ghost",
                "a ghost chat cannot be in a project",
            ));
        }
        (true, None) => {
            let place = engine.place(true).ok_or_else(no_ghosts)?;
            db::create_ghost_chat(&place.pool, &user).await?
        }
        (false, Some(project)) => {
            if !crate::projects::owns(&engine.pool, &user, project).await? {
                return Err(ApiError::coded(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "no such project",
                ));
            }
            db::create_chat(&engine.pool, &user, Some(project)).await?
        }
        (false, None) => db::create_chat(&engine.pool, &user, None).await?,
    };
    Ok((StatusCode::CREATED, Json(chat)))
}

fn no_ghosts() -> ApiError {
    ApiError::coded(
        StatusCode::NOT_FOUND,
        "not_supported",
        "ghost chats are not available",
    )
}

/// The engine for a chat's own database; an unknown ghost is just not found.
fn place(engine: &Engine, chat: &str) -> ApiResult<Engine> {
    engine.for_chat(chat).ok_or_else(ApiError::not_found)
}

async fn get_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let engine = place(&engine, &id)?;
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let messages = db::messages(&engine.pool, &chat.id, engine.files_base()).await?;
    Ok(Json(json!({
        "id": chat.id,
        "title": chat.title,
        "updated_at": chat.updated_at,
        "project_id": chat.project_id,
        "messages": messages,
        "answering": engine.is_answering(&chat.id),
        "ghost": engine.ghost,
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
    let engine = place(&engine, &id)?;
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
    let engine = place(&engine, &id)?;
    if !engine.ghost {
        return if db::delete_chat(&engine.pool, &user, &id).await? {
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(ApiError::not_found())
        };
    }
    let files = db::delete_ghost_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if let Some(store) = &engine.files {
        for file in files {
            store.remove(&file).await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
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
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    texts: Vec<crate::chat::TextIn>,
    /// Spoken in a call: answered by `models::CALL`, whatever was picked.
    #[serde(default)]
    call: bool,
}

impl NewMessage {
    fn is_empty(&self) -> bool {
        self.content.trim().is_empty()
            && self.images.is_empty()
            && self.files.is_empty()
            && self.texts.is_empty()
    }
}

/// What files the browser read itself may hold, together, in characters.
const MAX_TEXT_CHARS: usize = 160_000;

fn check_sensitive(engine: &Engine, body: &NewMessage) -> ApiResult<()> {
    if !body.sensitive && body.texts.is_empty() {
        return Ok(());
    }
    // The stand-in map lives in the tab; a kept chat would outlive it.
    if !engine.ghost {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "sensitive_needs_ghost",
            "a sensitive message goes only to a ghost chat",
        ));
    }
    if !body.images.is_empty() || !body.files.is_empty() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "sensitive_local_only",
            "a sensitive chat reads files in the browser and takes no uploads",
        ));
    }
    if body.texts.len() > MAX_DOCUMENTS {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_DOCUMENTS} files per message"
        )));
    }
    let chars: usize = body
        .texts
        .iter()
        .map(|t| t.text.chars().count() + t.name.chars().count())
        .sum();
    if chars > MAX_TEXT_CHARS {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_long",
            format!("the files hold at most {MAX_TEXT_CHARS} characters together"),
        ));
    }
    Ok(())
}

const MAX_DOCUMENTS: usize = 3;

const MAX_IMAGES: usize = 4;

/// Stops the chat's reply and waits, up to 15 s, until it has saved what it kept.
async fn stop_and_wait(engine: &Engine, chat: &str) {
    if engine.live.stop(chat) {
        for _ in 0..150 {
            if !engine.is_answering(chat) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

async fn send_message(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewMessage>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let accounts = engine;
    let engine = place(&accounts, &id)?;
    check_sensitive(&engine, &body)?;
    if body.is_empty() {
        return Err(ApiError::bad_request("the message is empty"));
    }
    let content = body.content.trim().to_owned();
    let model = if body.call {
        if !engine.can_call() {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "call_unavailable",
                "calls are not set up",
            ));
        }
        crate::models::CALL.to_owned()
    } else {
        body.model.unwrap_or_else(|| engine.default_model.clone())
    };
    if !body.call && !crate::models::is_offered(&model, &engine.default_model, engine.offer) {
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
    if body.files.len() > MAX_DOCUMENTS {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_DOCUMENTS} files per message"
        )));
    }
    let images = attachments(&engine, &user, &body.images).await?;
    let documents = documents(&engine, &user, &body.files).await?;
    if content.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad_request(format!(
            "a message is at most {MAX_MESSAGE_CHARS} characters"
        )));
    }
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if !auth::consented(&accounts, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    if auth::must_change_password(&accounts, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "password_change_required",
            "choose a new password first",
        ));
    }
    if engine.is_draining() {
        return Err(restarting());
    }
    if !auth::take_message(&engine.accounts, &user, engine.daily_limit).await? {
        return Err(ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "the daily limit of {} messages is reached",
                engine.daily_limit
            ),
        ));
    }

    let ask = Ask {
        user,
        chat,
        content,
        lang: body.lang,
        model,
        images,
        documents,
        texts: body.texts,
        sensitive: body.sensitive,
        call: body.call,
    };
    let plain = ask.images.is_empty() && ask.documents.is_empty() && ask.texts.is_empty();
    let (ticket, folded) = engine.queue.push(&ask.chat.id, ask.content.clone(), plain);
    let (out, rx) = mpsc::unbounded_channel();
    tokio::spawn(take_turn(engine, ask, ticket, folded, out));
    Ok(Sse::new(UnboundedReceiverStream::new(rx).map(Ok)).keep_alive(KeepAlive::default()))
}

fn restarting() -> ApiError {
    ApiError::coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "restarting",
        "the server is restarting; try again in a minute",
    )
}

/// Answers the question once the chat is free and it is first in line, or
/// says `folded` if the reply already running took it in. A question sent
/// mid-reply no longer stops that reply; Stop does.
async fn take_turn(
    engine: Engine,
    ask: Ask,
    ticket: u64,
    mut folded: tokio::sync::oneshot::Receiver<db::Message>,
    out: mpsc::UnboundedSender<sse::Event>,
) {
    let chat = ask.chat.id.clone();
    loop {
        if engine.queue.is_first(&chat, ticket)
            && let Some(busy) = engine.claim(&chat)
        {
            if engine.queue.leave(&chat, ticket) {
                let tx = engine.live.start(&chat);
                let mut rx = engine
                    .live
                    .follow(&chat)
                    .expect("the reply was just started");
                tokio::spawn(engine.clone().reply(ask, tx, busy));
                // The reply carries on if the browser leaves.
                while let Some(event) = rx.recv().await {
                    if out.send(to_sse(&event)).is_err() {
                        break;
                    }
                }
                return;
            }
            drop(busy);
        }
        if engine.is_draining() && engine.queue.leave(&chat, ticket) {
            let _ = out.send(to_sse(&crate::chat::Event::Error {
                message: "the server is restarting; try again in a minute".into(),
                code: Some("restarting".into()),
            }));
            return;
        }
        tokio::select! {
            asked = &mut folded => {
                let event = match asked {
                    Ok(asked) => sse::Event::default().event("folded").data(json!(asked).to_string()),
                    Err(_) => to_sse(&crate::chat::Event::Error {
                        message: "the question could not be saved".into(),
                        code: None,
                    }),
                };
                let _ = out.send(event);
                return;
            }
            () = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    }
}

fn to_sse(event: &crate::chat::Event) -> sse::Event {
    sse::Event::default()
        .event(event.name())
        .data(event.data().to_string())
}

fn events(
    rx: mpsc::UnboundedReceiver<crate::chat::Event>,
) -> Sse<impl Stream<Item = Result<sse::Event, Infallible>>> {
    let stream = UnboundedReceiverStream::new(rx).map(|event| Ok(to_sse(&event)));
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// The reply being written in this chat, from its start; 204 when there is none,
/// so the page reads the saved chat instead.
async fn follow_reply(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let engine = place(&engine, &id)?;
    db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(match engine.live.follow(&id) {
        Some(rx) => events(rx).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

#[derive(Deserialize)]
struct Split {
    reply: String,
}

/// Moves a new subject, from the question `reply` answered, into a chat of its own.
async fn split_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Split>,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    let engine = place(&engine, &id)?;
    if engine.is_answering(&id) {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "busy",
            "wait for the reply to finish",
        ));
    }
    let (moved, first) = db::split_chat(&engine.pool, &user, &id, &body.reply)
        .await?
        .ok_or_else(ApiError::not_found)?;
    db::rename_chat(&engine.pool, &user, &id, &crate::chat::title_from(&first)).await?;
    Ok((StatusCode::CREATED, Json(moved)))
}

async fn stop_reply(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let engine = place(&engine, &id)?;
    db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    // Answer once the reply has saved what it kept.
    stop_and_wait(&engine, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct FeedbackBody {
    rating: i64,
    #[serde(default)]
    comment: Option<String>,
}

const MAX_COMMENT_CHARS: usize = 2_000;

/// How long each step of a spoken turn took in the browser, in milliseconds
/// from the end of speech.
#[derive(Deserialize)]
struct CallTiming {
    transcribed: u32,
    first_text: Option<u32>,
    first_sound: Option<u32>,
    /// Times the microphone was reopened for silence since the last reply.
    #[serde(default)]
    revived: u32,
    /// Utterances transcribed as nothing since the last reply.
    #[serde(default)]
    unheard: u32,
}

/// Adds the browser's side of a call turn to its reply's trace, which only
/// the server's side would otherwise hold.
async fn call_timing(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(timing): Json<CallTiming>,
) -> ApiResult<StatusCode> {
    use std::fmt::Write as _;
    let seconds = |ms: Option<u32>| {
        ms.map_or_else(
            || "none".to_owned(),
            |ms| format!("{:.1} s", f64::from(ms) / 1000.0),
        )
    };
    let mut note = format!(
        "call: transcribed {}, first word {}, first sound {}",
        seconds(Some(timing.transcribed)),
        seconds(timing.first_text),
        seconds(timing.first_sound),
    );
    if timing.revived > 0 {
        let _ = write!(note, ", mic revived {}", timing.revived);
    }
    if timing.unheard > 0 {
        let _ = write!(note, ", heard nothing {}", timing.unheard);
    }
    let updated = sqlx::query(&format!(
        "UPDATE traces SET trace = {NOTED} \
         WHERE assistant_message_id = ? AND assistant_message_id IN ( \
           SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id \
           WHERE c.user_id = ? AND m.role = 'assistant')",
    ))
    .bind(&note)
    .bind(&id)
    .bind(&user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such reply"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A trace with `?` added to its notes.
const NOTED: &str = "json_set(trace, '$.notes', \
    json(json_insert(coalesce(json_extract(trace, '$.notes'), '[]'), '$[#]', ?)))";

/// The note a question gets when the person said it was misheard.
pub const MISHEARD: &str = "call: misheard";

/// Marks a spoken question as misheard, on its latest answer's trace, so a
/// review can find what Scribe got wrong.
async fn misheard(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let updated = sqlx::query(&format!(
        "UPDATE traces SET trace = {NOTED} WHERE id = ( \
           SELECT max(t.id) FROM traces t JOIN messages m ON m.id = t.user_message_id \
           JOIN chats c ON c.id = m.chat_id \
           WHERE t.user_message_id = ? AND c.user_id = ? AND m.role = 'user')",
    ))
    .bind(MISHEARD)
    .bind(&id)
    .bind(&user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such question"));
    }
    Ok(StatusCode::NO_CONTENT)
}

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
    Json(crate::models::offered(&engine.default_model, engine.offer))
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

/// Whether dictation goes to the server, or stays with the browser's own.
async fn voice(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
) -> Json<serde_json::Value> {
    Json(json!({ "available": engine.voice.is_some(), "call": engine.can_call() }))
}

#[derive(Deserialize)]
struct SpeakBody {
    text: String,
    #[serde(default)]
    previous: Option<String>,
    #[serde(default)]
    lang: Lang,
}

/// A piece of a spoken answer, as MP3 passed through while it is made.
async fn speak(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
    Json(body): Json<SpeakBody>,
) -> ApiResult<Response> {
    let Some(speaker) = &engine.speaker else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_available",
            "text to speech is not set up",
        ));
    };
    let text = body.text.trim();
    if text.is_empty() || text.chars().count() > crate::voice::MAX_SPEECH_CHARS {
        return Err(ApiError::bad_request(format!(
            "speak between 1 and {} characters",
            crate::voice::MAX_SPEECH_CHARS
        )));
    }
    let upstream = speaker
        .speak(
            text,
            body.previous.as_deref().filter(|p| !p.trim().is_empty()),
            body.lang,
        )
        .await
        .map_err(|error| {
            ApiError::coded(StatusCode::BAD_GATEWAY, "failed", format!("{error:#}"))
        })?;
    Response::builder()
        .header(axum::http::header::CONTENT_TYPE, "audio/mpeg")
        .header(axum::http::header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from_stream(upstream.bytes_stream()))
        .map_err(|error| {
            ApiError::coded(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed",
                error.to_string(),
            )
        })
}

#[derive(Deserialize)]
struct Heard {
    /// Set by a call; dictation leaves the language to be guessed.
    lang: Option<Lang>,
}

async fn transcribe(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
    Query(heard): Query<Heard>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<Json<serde_json::Value>> {
    let Some(voice) = &engine.voice else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_available",
            "speech to text is not set up",
        ));
    };
    let media_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !media_type.starts_with("audio/") && !media_type.starts_with("video/") {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "send the recording as audio",
        ));
    }
    if body.is_empty() || body.len() > crate::voice::MAX_AUDIO_BYTES {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a recording is at most 25 MB",
        ));
    }
    let text = voice
        .transcribe(body.to_vec(), media_type, heard.lang)
        .await
        .map_err(|error| {
            ApiError::coded(StatusCode::BAD_GATEWAY, "failed", format!("{error:#}"))
        })?;
    Ok(Json(json!({ "text": text })))
}

async fn upload(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<Ghostly>,
    headers: axum::http::HeaderMap,
    body: axum::body::Body,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let engine = engine.place(query.ghost).ok_or_else(no_ghosts)?;
    let Some(files) = &engine.files else {
        return Err(ApiError::bad_request("photos are not available"));
    };
    let sent_name = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(unpercent)
        .filter(|n| !n.trim().is_empty());
    // Ghost chats have no projects. The larger limit is only for a project file.
    let project = query.project && !engine.ghost;
    let incoming = receive_upload(
        files,
        body,
        sent_name.as_deref().unwrap_or_default(),
        project,
    )
    .await?;
    let media_type = incoming.media_type;
    let image = media_type.starts_with("image/");
    if !image && engine.extractor.is_none() {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    }
    let size = i64::try_from(incoming.written).unwrap_or(i64::MAX);
    let held = files.used_bytes(&user).await?;
    if held.saturating_add(size) > crate::images::MAX_ACCOUNT_BYTES {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "quota",
            "an account holds at most 2 GB of files",
        ));
    }
    let prompt = if image {
        None
    } else {
        let name =
            sent_name.unwrap_or_else(|| format!("document.{}", crate::docs::extension(media_type)));
        // The stored title is the name without its extension; downloads add it back.
        Some(
            name.rsplit_once('.')
                .map_or(name.as_str(), |(stem, _)| stem)
                .to_owned(),
        )
    };
    let saved = files
        .adopt(
            &user,
            "upload",
            media_type,
            size,
            prompt.as_deref(),
            &incoming.path,
        )
        .await?;
    if image {
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "id": saved.id, "url": saved.url, "media_type": media_type })),
        ));
    }
    let title = prompt.unwrap_or_default();
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": saved.id,
            "url": saved.url,
            "media_type": media_type,
            "name": crate::docs::filename(&title, media_type),
        })),
    ))
}

/// How much of the start of a file is enough to tell a PDF, a photo or an
/// Office document apart. The Office names sit in the first zip entries.
const SNIFF_LIMIT: usize = 2 * 1024 * 1024;

struct Incoming {
    path: std::path::PathBuf,
    written: u64,
    media_type: &'static str,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        // `adopt` has renamed it away, or the upload was refused and this removes it.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Streams the body to disk. Only the first [`SNIFF_LIMIT`] bytes are kept in
/// memory, and reading stops once the file is larger than its kind allows.
async fn receive_upload(
    files: &crate::images::Store,
    body: axum::body::Body,
    name: &str,
    project: bool,
) -> ApiResult<Incoming> {
    let path = files.path(&format!(".incoming-{}", crate::db::new_id()));
    let mut out = tokio::fs::File::create(&path)
        .await
        .map_err(anyhow::Error::from)?;
    // Dropped on every error path, which deletes a refused upload.
    let mut incoming = Incoming {
        path,
        written: 0,
        media_type: "",
    };
    let mut head = Vec::new();
    let mut saw_nul = false;
    let mut cap = crate::images::MAX_PROJECT_FILE_BYTES as u64;
    let mut known: Option<&'static str> = None;
    let mut stream = body.into_data_stream();
    while let Some(next) = stream.next().await {
        let chunk = match next {
            Ok(chunk) => chunk,
            Err(error) => {
                let too_big = incoming.written >= cap
                    || error.to_string().to_lowercase().contains("length limit");
                if too_big {
                    return Err(too_large(known, project));
                }
                return Err(ApiError::bad_request("the upload was interrupted"));
            }
        };
        if chunk.contains(&0) {
            saw_nul = true;
        }
        if known.is_none() {
            let room = SNIFF_LIMIT.saturating_sub(head.len());
            if room > 0 {
                head.extend(chunk.iter().take(room).copied());
            }
            if let Some(media) = classify(&head, name, saw_nul) {
                known = Some(media);
                cap = byte_limit(media, project);
            } else if head.len() >= SNIFF_LIMIT {
                return Err(unsupported_upload());
            }
        }
        let next_len = incoming
            .written
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if next_len > cap {
            return Err(too_large(known, project));
        }
        out.write_all(&chunk).await.map_err(anyhow::Error::from)?;
        incoming.written = next_len;
    }
    drop(out);
    if incoming.written == 0 {
        return Err(ApiError::bad_request("the file is empty"));
    }
    let Some(media_type) = known.or_else(|| classify(&head, name, saw_nul)) else {
        return Err(unsupported_upload());
    };
    if incoming.written > byte_limit(media_type, project) {
        return Err(too_large(Some(media_type), project));
    }
    incoming.media_type = media_type;
    Ok(incoming)
}

fn classify(head: &[u8], name: &str, saw_nul: bool) -> Option<&'static str> {
    if let Some(media) = crate::images::sniff(head) {
        return Some(media);
    }
    let media = crate::images::sniff_document(head, name)?;
    let text = media == crate::docs::CSV
        || (media == crate::docs::XLS && !head.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"));
    if text && saw_nul {
        return None;
    }
    Some(media)
}

fn byte_limit(media: &str, project: bool) -> u64 {
    if media.starts_with("image/") {
        crate::images::MAX_UPLOAD_BYTES as u64
    } else if project {
        crate::images::MAX_PROJECT_FILE_BYTES as u64
    } else {
        crate::images::MAX_DOCUMENT_BYTES as u64
    }
}

fn too_large(media: Option<&str>, project: bool) -> ApiError {
    let message = if media.is_some_and(|m| m.starts_with("image/")) {
        "a photo is at most 5 MB"
    } else if project {
        "a project file is at most 300 MB"
    } else {
        "a document is at most 10 MB"
    };
    ApiError::coded(StatusCode::PAYLOAD_TOO_LARGE, "too_large", message)
}

fn unsupported_upload() -> ApiError {
    ApiError::coded(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "not_supported",
        "send a photo (JPEG, PNG, WebP), a PDF, a Word, PowerPoint or Excel file, or a CSV",
    )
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
    Query(query): Query<FileQuery>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let mut located = None;
    if let Some(store) = &engine.files
        && let Some(meta) = store.meta(&id).await?
    {
        located = Some((meta, store.path(&id), false));
    }
    if located.is_none()
        && let Some(ghost_files) = engine.place(true).and_then(|engine| engine.files)
        && let Some(meta) = ghost_files.meta(&id).await?
    {
        located = Some((meta, ghost_files.path(&id), true));
    }
    let Some((meta, path, ghost)) = located else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    };
    let allowed =
        meta.user_id == user || (!ghost && crate::admin::is_admin(&engine, &user).await?);
    if !allowed {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    }
    let total = match tokio::fs::metadata(&path).await {
        Ok(info) => info.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
        }
        Err(error) => return Err(anyhow::Error::from(error).into()),
    };
    // A `download` attribute is ignored across origins, so the server says it.
    // Documents always download; images only when asked.
    let document = !meta.media_type.starts_with("image/");
    let disposition = if query.download.is_some() || document {
        let name =
            crate::docs::filename(meta.prompt.as_deref().unwrap_or("dancho"), &meta.media_type);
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
    let range = headers
        .get(axum::http::header::RANGE)
        .and_then(|v| v.to_str().ok());
    let (status, start, end) = if let Some(range) = range {
        match parse_range(range, total) {
            Ok((start, end)) => (StatusCode::PARTIAL_CONTENT, start, end),
            Err(()) => {
                return Ok(Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(
                        axum::http::header::CONTENT_RANGE,
                        format!("bytes */{total}"),
                    )
                    .body(axum::body::Body::empty())
                    .unwrap());
            }
        }
    } else if total == 0 {
        (StatusCode::OK, 0, 0)
    } else {
        (StatusCode::OK, 0, total - 1)
    };
    let length = if total == 0 { 0 } else { end - start + 1 };
    let mut opened = tokio::fs::File::open(&path)
        .await
        .map_err(anyhow::Error::from)?;
    if start > 0 {
        opened
            .seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(anyhow::Error::from)?;
    }
    let mut response = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, meta.media_type)
        .header(axum::http::header::CONTENT_DISPOSITION, disposition)
        .header(axum::http::header::CONTENT_LENGTH, length)
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(
            axum::http::header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        );
    if status == StatusCode::PARTIAL_CONTENT {
        response = response.header(
            axum::http::header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        );
    }
    Ok(response.body(byte_stream(opened, length)).unwrap())
}

/// `bytes=start-end`, `bytes=start-` or `bytes=-suffix`, as inclusive bounds.
fn parse_range(header: &str, total: u64) -> Result<(u64, u64), ()> {
    if total == 0 {
        return Err(());
    }
    let spec = header.trim().strip_prefix("bytes=").ok_or(())?;
    let spec = spec.split(',').next().unwrap_or(spec).trim();
    if let Some(suffix) = spec.strip_prefix('-') {
        let n: u64 = suffix.parse().map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        let n = n.min(total);
        return Ok((total - n, total - 1));
    }
    let (start, end) = spec.split_once('-').ok_or(())?;
    let start: u64 = start.parse().map_err(|_| ())?;
    if start >= total {
        return Err(());
    }
    let end = if end.is_empty() {
        total - 1
    } else {
        end.parse::<u64>().map_err(|_| ())?.min(total - 1)
    };
    if end < start {
        return Err(());
    }
    Ok((start, end))
}

fn byte_stream(file: tokio::fs::File, left: u64) -> axum::body::Body {
    let stream = futures_util::stream::unfold((file, left), |(mut file, left)| async move {
        if left == 0 {
            return None;
        }
        let take = usize::try_from(left.min(64 * 1024)).unwrap_or(64 * 1024);
        let mut buf = vec![0_u8; take];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                let n = u64::try_from(n).unwrap_or(0);
                Some((
                    Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)),
                    (file, left.saturating_sub(n)),
                ))
            }
            Err(error) => Some((Err(error), (file, 0))),
        }
    });
    axum::body::Body::from_stream(stream)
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
            .meta(id)
            .await?
            .filter(|f| {
                f.user_id == user && f.kind == "upload" && !f.media_type.starts_with("image/")
            })
            .ok_or_else(|| {
                ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file")
            })?;
        if file.bytes > i64::try_from(crate::images::MAX_DOCUMENT_BYTES).unwrap_or(i64::MAX) {
            return Err(ApiError::coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "a document in a message is at most 10 MB; add a larger file to a project",
            ));
        }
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

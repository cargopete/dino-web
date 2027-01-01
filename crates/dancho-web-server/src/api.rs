use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use axum::routing::put;
use futures_util::Stream;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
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

pub fn router(engine: Engine) -> Router {
    crate::ingest::start(&engine);
    crate::sources::start(&engine);
    crate::summary::start(&engine);
    Router::new()
        .route("/api/health", get(health))
        .route("/api/chats", get(list_chats).post(create_chat))
        .route("/api/chats/search", get(search_chats))
        .route(
            "/api/chats/{id}",
            get(get_chat).patch(rename_chat).delete(delete_chat),
        )
        .route("/api/chats/{id}/socratic", put(set_socratic))
        .route("/api/chats/{id}/messages", post(send_message))
        .route("/api/chats/{id}/continue", post(continue_reply))
        .route("/api/chats/{id}/retry", post(retry_reply))
        .route("/api/chats/{id}/live", get(follow_reply))
        .route("/api/chats/{id}/stop", post(stop_reply))
        .route("/api/chats/{id}/split", post(split_chat))
        .route("/api/messages/{id}/feedback", post(feedback))
        .route("/api/feedback", post(product_feedback))
        .route("/api/messages/{id}/call-timing", post(call_timing))
        .route("/api/messages/{id}/misheard", post(misheard))
        .route("/api/models", get(models))
        .route(
            "/api/uploads",
            post(upload).layer(axum::extract::DefaultBodyLimit::max(
                crate::images::MAX_PROJECT_FILE_BYTES,
            )),
        )
        .route(
            "/api/pdf",
            post(pdf).layer(axum::extract::DefaultBodyLimit::max(
                crate::docs::MAX_REPLY_DOCX_BYTES,
            )),
        )
        .route("/api/uploads/{id}", get(upload_status))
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
        .merge(crate::audit::routes())
        .merge(crate::projects::routes())
        .merge(crate::agents::routes())
        .merge(crate::sources::routes())
        .merge(crate::google::routes())
        .merge(crate::filing::routes())
        .merge(crate::study::routes())
        .merge(crate::canvas::routes())
        .merge(crate::push::routes())
        .merge(crate::help::routes())
        .merge(crate::chorus::routes())
        .layer(axum::middleware::map_response(untransformed))
        .with_state(engine)
}

/// A compressing proxy, such as Next's own server behind its `/api` rewrite,
/// gzips an event stream and holds it back until about half a megabyte has
/// built up: minutes of reasoning. `no-transform` tells it to pass it through.
async fn untransformed(mut response: Response) -> Response {
    let stream = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
    if stream {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-transform"),
        );
    }
    response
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

    pub fn message(&self) -> &str {
        &self.1
    }

    pub fn code(&self) -> Option<&'static str> {
        self.2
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
    Json(json!({
        "ok": true,
        "version": crate::VERSION,
        "commit": crate::COMMIT,
        "disk_used_percent": crate::disk::latest(),
    }))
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
    let q = checked_query(&query.q)?;
    Ok(Json(
        crate::search::chats(&engine.pool, &user, None, q).await?,
    ))
}

pub fn checked_query(q: &str) -> ApiResult<&str> {
    use crate::search::MAX_QUERY_CHARS;
    use crate::search::MIN_QUERY_CHARS;
    let q = q.trim();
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
    Ok(q)
}

#[derive(Deserialize, Default)]
struct Ghostly {
    #[serde(default)]
    ghost: bool,
}

#[derive(Deserialize)]
struct NewChat {
    #[serde(default)]
    ghost: bool,
    project: Option<String>,
    agent: Option<String>,
}

async fn create_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<NewChat>,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    if let Some(agent) = &query.agent {
        return agent_chat(&engine, &user, &query, agent).await;
    }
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
            if crate::projects::role(&engine.pool, &user, project)
                .await?
                .is_none()
            {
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

/// A chat with one of this person's agents, opened with its message if it has one.
async fn agent_chat(
    engine: &Engine,
    user: &str,
    query: &NewChat,
    agent: &str,
) -> ApiResult<(StatusCode, Json<db::Chat>)> {
    if query.ghost || query.project.is_some() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_with_agent",
            "an agent's chat is neither a ghost chat nor in a project",
        ));
    }
    let agent = crate::agents::find(&engine.pool, user, agent)
        .await?
        .ok_or_else(|| ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such agent"))?;
    let mut chat = db::create_agent_chat(&engine.pool, user, &agent.id).await?;
    let opening = agent.opening.trim();
    if !opening.is_empty() {
        db::add_message(&engine.pool, &chat.id, "assistant", opening, &[], None).await?;
    }
    chat.agent_name = Some(agent.name);
    chat.agent_avatar = Some(agent.avatar);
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
        "agent_id": chat.agent_id,
        "agent_name": chat.agent_name,
        "agent_avatar": chat.agent_avatar,
        "socratic": chat.socratic,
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

#[derive(Deserialize)]
struct Socratic {
    on: bool,
}

async fn set_socratic(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Socratic>,
) -> ApiResult<StatusCode> {
    let engine = place(&engine, &id)?;
    if db::set_socratic(&engine.pool, &user, &id, body.on).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

async fn delete_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let engine = place(&engine, &id)?;
    let files = db::delete_chat_and_files(&engine.pool, &user, &id)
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
#[allow(clippy::struct_excessive_bools)]
struct NewMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    lang: Lang,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    texts: Vec<crate::chat::TextIn>,
    /// Spoken in a call: use the voice route.
    #[serde(default)]
    call: bool,
    /// The Research switch, in a kept chat only.
    #[serde(default)]
    research: bool,
    /// The БГ-мама switch: the forum is read as well, and cited apart.
    #[serde(default)]
    bgmamma: bool,
    /// The document open beside the chat, which "this" may mean.
    #[serde(default)]
    document: Option<String>,
    /// The Socratic switch, kept with the chat; absent leaves it as it is.
    #[serde(default)]
    socratic: Option<bool>,
    /// The research plan as the person approved it.
    #[serde(default)]
    plan: Option<serde_json::Value>,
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

#[allow(clippy::too_many_lines)]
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
    if body.call && !engine.can_call() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "call_unavailable",
            "calls are not set up",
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
    let mut chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if let Some(on) = body.socratic
        && on != chat.socratic
    {
        db::set_socratic(&engine.pool, &user, &id, on).await?;
        chat.socratic = on;
    }
    let agent = match &chat.agent_id {
        Some(agent) => crate::agents::find(&engine.pool, &user, agent).await?,
        None => None,
    };
    let bgmamma = body.bgmamma || agent.as_ref().is_some_and(|a| a.bgmamma);
    let mut route = crate::routing::Route::select(
        &content,
        crate::routing::Context {
            previous: db::previous_task(&engine.pool, &id, None).await?,
            images: !images.is_empty(),
            documents: chat.project_id.is_some()
                || !documents.is_empty()
                || !body.texts.is_empty()
                || body.document.is_some(),
            research: body.research || bgmamma || body.plan.is_some(),
            history_tokens: history_tokens(&engine, &id, &content).await?,
        },
        engine.offer,
        body.call,
    )
    .ok_or_else(no_route)?;
    route.apply_limits(&engine.breaker, &provider_spend(&engine).await?);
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
        model: route.first().to_owned(),
        route,
        images,
        documents,
        texts: body.texts,
        sensitive: body.sensitive,
        call: body.call,
        research: body.research && !body.call && !engine.ghost,
        bgmamma: bgmamma && !body.call && !body.sensitive && !engine.ghost,
        document: body.document.filter(|_| !engine.ghost),
        plan: body
            .plan
            .as_ref()
            .map(crate::chat::plan_questions)
            .filter(|plan| !plan.is_empty()),
        asked: None,
    };
    let plain = ask.images.is_empty() && ask.documents.is_empty() && ask.texts.is_empty();
    let (ticket, folded) = engine.queue.push(&ask.chat.id, ask.content.clone(), plain);
    let (out, rx) = mpsc::unbounded_channel();
    tokio::spawn(take_turn(engine, ask, ticket, folded, out));
    Ok(Sse::new(UnboundedReceiverStream::new(rx).map(Ok)).keep_alive(KeepAlive::default()))
}

fn no_route() -> ApiError {
    ApiError::bad_request("no available model supports this input")
}

#[derive(Deserialize)]
struct ContinueBody {
    #[serde(default)]
    lang: Lang,
}

/// Appends to the chat's last reply when that reply was cut off at the output limit.
async fn continue_reply(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<ContinueBody>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let accounts = engine;
    let engine = place(&accounts, &id)?;
    if engine.is_draining() {
        return Err(restarting());
    }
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
    if engine.is_answering(&id) {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "answering",
            "a reply is still being written",
        ));
    }
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let last = db::messages(&engine.pool, &id, engine.files_base())
        .await?
        .pop();
    let Some(message) = last else {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "nothing_to_continue",
            "the last reply is not cut off",
        ));
    };
    if message.role != "assistant" || !message.truncated {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "nothing_to_continue",
            "the last reply is not cut off",
        ));
    }
    let model = message
        .model
        .clone()
        .filter(|model| crate::models::routable(model, engine.offer))
        .unwrap_or_else(|| engine.default_model.clone());
    let job = crate::chat::Resume {
        user,
        chat,
        message,
        lang: body.lang,
        model,
    };
    let (out, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let Some(busy) = engine.claim(&job.chat.id) else {
            let _ = out.send(to_sse(&crate::chat::Event::Error {
                message: "a reply is still being written".into(),
                code: Some("answering".into()),
            }));
            return;
        };
        let tx = engine.live.start(&job.chat.id);
        let mut events = engine
            .live
            .follow(&job.chat.id)
            .expect("the continuation was just started");
        tokio::spawn(engine.resume(job, tx, busy));
        while let Some(event) = events.recv().await {
            if out.send(to_sse(&event)).is_err() {
                break;
            }
        }
    });
    Ok(Sse::new(UnboundedReceiverStream::new(rx).map(Ok)).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize)]
struct RetryBody {
    #[serde(default)]
    lang: Lang,
    #[serde(default)]
    sensitive: bool,
}

/// Answers the chat's last question again without storing it a second time.
/// A question whose reply never came was counted when it was sent; a finished
/// reply asked for again is replaced, and counts as a new message.
#[allow(clippy::too_many_lines)]
async fn retry_reply(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<RetryBody>,
) -> ApiResult<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>> {
    let accounts = engine;
    let engine = place(&accounts, &id)?;
    if engine.is_draining() {
        return Err(restarting());
    }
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
    if engine.is_answering(&id) {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "answering",
            "a reply is still being written",
        ));
    }
    let chat = db::get_chat(&engine.pool, &user, &id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mut messages = db::messages(&engine.pool, &id, engine.files_base()).await?;
    let nothing = || {
        ApiError::coded(
            StatusCode::CONFLICT,
            "nothing_to_retry",
            "the chat has no question to ask again",
        )
    };
    let replaced = match messages.last() {
        Some(last) if last.role == "assistant" => messages.pop().map(|reply| reply.id),
        _ => None,
    };
    let asked = messages
        .pop()
        .filter(|m| m.role == "user")
        .ok_or_else(nothing)?;
    let image_ids: Vec<String> = asked.images.iter().map(|i| i.id.clone()).collect();
    let file_ids: Vec<String> = asked.files.iter().map(|f| f.id.clone()).collect();
    let images = attachments(&engine, &user, &image_ids).await?;
    let documents = documents(&engine, &user, &file_ids).await?;
    let agent = match &chat.agent_id {
        Some(agent) => crate::agents::find(&engine.pool, &user, agent).await?,
        None => None,
    };
    let bgmamma = agent.as_ref().is_some_and(|a| a.bgmamma) && !body.sensitive && !engine.ghost;
    let mut route = crate::routing::Route::select(
        &asked.content,
        crate::routing::Context {
            previous: db::previous_task(&engine.pool, &id, replaced.as_deref()).await?,
            images: !images.is_empty(),
            documents: chat.project_id.is_some() || !documents.is_empty(),
            research: bgmamma,
            history_tokens: history_tokens(&engine, &id, &asked.content).await?,
        },
        engine.offer,
        false,
    )
    .ok_or_else(no_route)?;
    route.apply_limits(&engine.breaker, &provider_spend(&engine).await?);
    if replaced.is_some()
        && !auth::take_message(&engine.accounts, &user, engine.daily_limit).await?
    {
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
        content: asked.content.clone(),
        lang: body.lang,
        model: route.first().to_owned(),
        route,
        images,
        documents,
        texts: Vec::new(),
        sensitive: body.sensitive,
        call: false,
        research: false,
        bgmamma,
        document: None,
        plan: None,
        asked: Some(asked),
    };
    let (out, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let Some(busy) = engine.claim(&ask.chat.id) else {
            let _ = out.send(to_sse(&crate::chat::Event::Error {
                message: "a reply is still being written".into(),
                code: Some("answering".into()),
            }));
            return;
        };
        if let Some(reply) = &replaced
            && let Err(error) = db::drop_reply(&engine.pool, &ask.chat.id, reply).await
        {
            tracing::error!(chat = %ask.chat.id, "the reply to replace was not removed: {error:#}");
            let _ = out.send(to_sse(&crate::chat::Event::Error {
                message: "the reply could not be replaced".into(),
                code: None,
            }));
            return;
        }
        let tx = engine.live.start(&ask.chat.id);
        let mut events = engine
            .live
            .follow(&ask.chat.id)
            .expect("the reply was just started");
        tokio::spawn(engine.clone().reply(ask, tx, busy));
        while let Some(event) = events.recv().await {
            if out.send(to_sse(&event)).is_err() {
                break;
            }
        }
    });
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
    /// When the server said it had the question.
    accepted: Option<u32>,
    first_text: Option<u32>,
    first_sound: Option<u32>,
    /// `tool` or `wait` when the first sound was a filler.
    filler: Option<String>,
    /// When the answer itself began to play, after any filler.
    answer_sound: Option<u32>,
    /// Sentences whose speech never came, shown instead of said.
    #[serde(default)]
    unspoken: u32,
    /// Sounds played while the browser's audio was suspended, so not heard.
    #[serde(default)]
    silent: u32,
    /// Times the microphone was reopened for silence since the last reply.
    #[serde(default)]
    revived: u32,
    /// Utterances transcribed as nothing since the last reply.
    #[serde(default)]
    unheard: u32,
    /// Pieces of the utterance transcribed while it was still being said.
    #[serde(default)]
    pieces: u32,
    /// Utterances not sent, heard while waiting to be addressed by name.
    #[serde(default)]
    ignored: u32,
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
    match timing.filler.as_deref() {
        Some("tool") => note.push_str(" (the tool filler)"),
        Some("wait") => note.push_str(" (the waiting filler)"),
        _ => {}
    }
    if timing.filler.is_some() {
        match timing.answer_sound {
            Some(ms) => {
                let _ = write!(note, ", answer heard {}", seconds(Some(ms)));
            }
            None => note.push_str(", answer never spoken"),
        }
    }
    if timing.unspoken > 0 {
        let _ = write!(note, ", unspoken {}", timing.unspoken);
    }
    if timing.silent > 0 {
        let _ = write!(note, ", audio suspended {}", timing.silent);
    }
    if let Some(accepted) = timing.accepted {
        let _ = write!(note, ", accepted {}", seconds(Some(accepted)));
    }
    if timing.revived > 0 {
        let _ = write!(note, ", mic revived {}", timing.revived);
    }
    if timing.unheard > 0 {
        let _ = write!(note, ", heard nothing {}", timing.unheard);
    }
    if timing.pieces > 1 {
        let _ = write!(note, ", in {} pieces", timing.pieces);
    }
    if timing.ignored > 0 {
        let _ = write!(note, ", not addressed and ignored {}", timing.ignored);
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

// Older clients still fetch the picker catalogue.
async fn models(_: CurrentUser) -> Json<Vec<serde_json::Value>> {
    Json(Vec::new())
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
        let meta = files
            .meta(id)
            .await?
            .filter(|file| {
                file.user_id == user
                    && file.kind == "upload"
                    && file.media_type.starts_with("image/")
            })
            .ok_or_else(|| {
                ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such photo")
            })?;
        if meta.bytes > i64::try_from(crate::images::MAX_UPLOAD_BYTES).unwrap_or(i64::MAX) {
            return Err(ApiError::coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "a photo is at most 5 MB",
            ));
        }
        let file = files.load(id).await?.ok_or_else(|| {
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
/// A reply or document as PDF, from the .docx the browser builds of it, so maths, tables and
/// Cyrillic come out as they do in Word rather than as a browser prints them.
async fn pdf(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
    body: axum::body::Bytes,
) -> ApiResult<Response> {
    let Some(docgen) = &engine.docgen else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_available",
            "PDFs are not set up",
        ));
    };
    if !body.starts_with(b"PK\x03\x04") {
        return Err(ApiError::bad_request("send a .docx"));
    }
    let pdf = docgen.pdf_of_docx(&body).await.map_err(|error| {
        ApiError::coded(StatusCode::BAD_GATEWAY, "failed", format!("{error:#}"))
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        pdf,
    )
        .into_response())
}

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
) -> Result<Response, ApiError> {
    let engine = engine.place(query.ghost).ok_or_else(no_ghosts)?;
    let Some(files) = &engine.files else {
        return Err(ApiError::bad_request("photos are not available"));
    };
    let for_project = header_is(&headers, "x-for", "project");
    if for_project && query.ghost {
        return Err(ApiError::bad_request("a ghost chat has no project"));
    }
    let sent_name = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(unpercent)
        .filter(|n| !n.trim().is_empty());
    if header_u64(&headers, "x-upload-total").is_some()
        || headers.get("x-upload-id").is_some()
        || header_u64(&headers, "x-upload-offset").is_some()
    {
        return chunked(&engine, &user, for_project, sent_name, &headers, body).await;
    }
    // The whole file, streamed to disk. Chat documents stay at 10 MB; a project
    // file may be a textbook. The type is sniffed from the file afterwards.
    let cap = if for_project {
        crate::images::MAX_PROJECT_FILE_BYTES as u64
    } else {
        crate::images::MAX_DOCUMENT_BYTES as u64
    };
    let room = account_room(files, &user).await?;
    let id = db::new_id();
    let temp = files.path(&format!(".part-{id}"));
    let written = match write_body(body, &temp, cap.min(room), false).await {
        Ok(n) => n,
        Err(WriteError::TooLarge) => {
            let _ = tokio::fs::remove_file(&temp).await;
            let limit = if for_project { "512 MB" } else { "10 MB" };
            return Err(if room < cap {
                quota_error()
            } else {
                ApiError::coded(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "too_large",
                    format!("a file is at most {limit}"),
                )
            });
        }
        Err(WriteError::Io(error)) => return Err(error.into()),
    };
    let saved = classify_and_store(
        files,
        &engine,
        &user,
        &id,
        &temp,
        written,
        sent_name,
        for_project,
    )
    .await;
    if saved.is_err() {
        let _ = tokio::fs::remove_file(&temp).await;
    }
    Ok(saved?.into_response())
}

#[allow(clippy::too_many_lines)]
async fn chunked(
    engine: &Engine,
    user: &str,
    for_project: bool,
    sent_name: Option<String>,
    headers: &axum::http::HeaderMap,
    body: axum::body::Body,
) -> Result<Response, ApiError> {
    if !for_project {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_large",
            "a large upload is for a project file",
        ));
    }
    let Some(files) = &engine.files else {
        return Err(ApiError::bad_request("photos are not available"));
    };
    let total = header_u64(headers, "x-upload-total")
        .ok_or_else(|| ApiError::bad_request("say how large the file is"))?;
    let offset = header_u64(headers, "x-upload-offset").unwrap_or(0);
    if total == 0 || total > crate::images::MAX_PROJECT_FILE_BYTES as u64 {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a project file is at most 512 MB",
        ));
    }
    let existing = match headers.get("x-upload-id").and_then(|v| v.to_str().ok()) {
        Some(id) if plain_id(id) => Some(id.to_owned()),
        Some(_) => return Err(ApiError::bad_request("no such upload")),
        None => None,
    };
    let (id, path) = if let Some(id) = existing {
        let meta = files
            .meta_any(&id)
            .await?
            .filter(|f| f.user_id == user && !f.complete)
            .ok_or_else(|| ApiError::bad_request("no such upload"))?;
        if offset != u64::try_from(meta.bytes).unwrap_or(u64::MAX) {
            return Ok(offset_conflict(meta.bytes));
        }
        let path = files.path(&id);
        (id, path)
    } else {
        if offset != 0 {
            return Err(ApiError::bad_request(
                "a new upload starts at the beginning",
            ));
        }
        let id = db::new_id();
        let room = account_room(files, user).await?;
        if total > room {
            return Err(quota_error());
        }
        let name = sent_name.clone().unwrap_or_else(|| "document".to_owned());
        let title = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_owned();
        files
            .insert(
                &id,
                user,
                "upload",
                "application/octet-stream",
                0,
                Some(&title),
                false,
            )
            .await?;
        let path = files.path(&id);
        (id, path)
    };
    // `id` is a UUID from this server, or one we just checked in the database.
    let file_id = id.clone();
    let written = match write_body(body, &path, total.saturating_sub(offset), offset > 0).await {
        Ok(n) => n,
        Err(WriteError::TooLarge) => {
            return Err(ApiError::coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "a project file is at most 512 MB",
            ));
        }
        Err(WriteError::Io(error)) => return Err(error.into()),
    };
    let size = offset + written;
    if size > total {
        return Err(ApiError::bad_request(
            "the upload grew past the size that was announced",
        ));
    }
    files
        .set_progress(&file_id, i64::try_from(size).unwrap_or(i64::MAX))
        .await?;
    if size < total {
        return Ok(Json(json!({
            "id": file_id,
            "offset": size,
            "complete": false,
        }))
        .into_response());
    }
    let title = files
        .meta_any(&file_id)
        .await?
        .and_then(|m| m.prompt)
        .unwrap_or_default();
    let name = if title.is_empty() {
        sent_name.unwrap_or_else(|| "document".to_owned())
    } else if let Some(sent) = &sent_name {
        sent.clone()
    } else {
        title.clone()
    };
    let media = match crate::images::sniff_file(&path, &name).await? {
        None if for_project && is_zip(&path, &name).await => Some(crate::docs::ZIP),
        sniffed => sniffed,
    };
    let Some(media) = media else {
        let _ = files.remove(&file_id).await;
        let _ = sqlx::query("DELETE FROM files WHERE id = ?")
            .bind(&file_id)
            .execute(&engine.pool)
            .await;
        return Err(unsupported());
    };
    let mut media = media;
    let mut size = size;
    if media.starts_with("image/") && for_project {
        let wrapped = path.with_extension("pdf");
        let wrapped_ok = match &engine.extractor {
            Some(extractor) => extractor.image_pdf(&path, &wrapped).await.is_ok(),
            None => false,
        };
        if wrapped_ok && tokio::fs::rename(&wrapped, &path).await.is_ok() {
            size = tokio::fs::metadata(&path).await.map_or(size, |m| m.len());
            media = "application/pdf";
        } else {
            let _ = tokio::fs::remove_file(&wrapped).await;
        }
    }
    if media.starts_with("image/") {
        let _ = files.remove(&file_id).await;
        let _ = sqlx::query("DELETE FROM files WHERE id = ?")
            .bind(&file_id)
            .execute(&engine.pool)
            .await;
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "a project file is a PDF, Word, PowerPoint, Excel or CSV file",
        ));
    }
    if let Some(refused) = recording_refused(engine, media, true) {
        let _ = files.remove(&file_id).await;
        let _ = sqlx::query("DELETE FROM files WHERE id = ?")
            .bind(&file_id)
            .execute(&engine.pool)
            .await;
        return Err(refused);
    }
    if engine.extractor.is_none() {
        let _ = files.remove(&file_id).await;
        let _ = sqlx::query("DELETE FROM files WHERE id = ?")
            .bind(&file_id)
            .execute(&engine.pool)
            .await;
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    }
    let stem = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem)
        .to_owned();
    files
        .finish(
            &file_id,
            media,
            i64::try_from(size).unwrap_or(i64::MAX),
            Some(&stem),
        )
        .await?;
    let saved = files.url(&file_id);
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": file_id,
            "url": saved,
            "offset": size,
            "complete": true,
            "media_type": media,
            "name": crate::docs::filename(&stem, media),
        })),
    )
        .into_response())
}

/// A .zip that is not an Office file, which a project unpacks into files of its own.
async fn is_zip(path: &std::path::Path, name: &str) -> bool {
    use tokio::io::AsyncReadExt as _;
    let named = std::path::Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let mut head = [0u8; 4];
    let read = async {
        tokio::fs::File::open(path)
            .await?
            .read_exact(&mut head)
            .await
    };
    named && read.await.is_ok() && head == *b"PK\x03\x04"
}

async fn upload_status(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let Some(files) = &engine.files else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such upload"));
    };
    let meta = files
        .meta_any(&id)
        .await?
        .filter(|f| f.user_id == user)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such upload"))?;
    Ok(Json(json!({
        "id": id,
        "offset": meta.bytes,
        "complete": meta.complete,
    })))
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
    let Some(files) = &engine.files else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    };
    let mut located = files.meta(&id).await?.map(|meta| (meta, files.clone()));
    let mut ghost = false;
    if located.is_none()
        && let Some(files) = engine.place(true).and_then(|g| g.files)
    {
        located = files.meta(&id).await?.map(|meta| (meta, files));
        ghost = true;
    }
    let allowed = match &located {
        Some((file, _)) if file.user_id == user => true,
        Some(_) if !ghost && crate::projects::shares_file(&engine.pool, &user, &id).await? => true,
        // The operator sees saved chats' files, never a ghost chat's.
        Some(_) if !ghost => crate::admin::is_admin(&engine, &user).await?,
        _ => false,
    };
    let Some((file, store)) = located.filter(|_| allowed) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such file"));
    };
    let mut disk = tokio::fs::File::open(store.path(&id))
        .await
        .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "no such file"))?;
    let len = disk.metadata().await.map_err(anyhow::Error::from)?.len();
    let range = headers
        .get(axum::http::header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|value| parse_range(value, len));
    let (status, start, end) = match range {
        None if len == 0 => (StatusCode::OK, 0, 0),
        None => (StatusCode::OK, 0, len - 1),
        Some(Ok((start, end))) => (StatusCode::PARTIAL_CONTENT, start, end),
        Some(Err(())) => {
            return Ok(Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(axum::http::header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(axum::body::Body::empty())
                .map_err(anyhow::Error::from)?);
        }
    };
    if len > 0 {
        use tokio::io::AsyncSeekExt;
        disk.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(anyhow::Error::from)?;
    }
    // A `download` attribute is ignored across origins, so the server says it.
    // A PDF opens in the browser, at the page a citation names; other
    // documents always download, and images only when asked.
    let pdf = file.media_type == "application/pdf";
    let shown = file.media_type.starts_with("image/") || pdf;
    let disposition = if query.download.is_some() || !shown || pdf {
        let how = if query.download.is_none() && pdf {
            "inline"
        } else {
            "attachment"
        };
        let name = crate::docs::filename(
            file.prompt.as_deref().unwrap_or("dino-web"),
            &file.media_type,
        );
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
            "{how}; filename=\"{ascii}\"; filename*=UTF-8''{}",
            percent(&name)
        )
    } else {
        "inline".to_owned()
    };
    let slice = if len == 0 { 0 } else { end - start + 1 };
    let mut response = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, file.media_type)
        .header(axum::http::header::CONTENT_DISPOSITION, disposition)
        .header(axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::CONTENT_LENGTH, slice)
        .header(
            axum::http::header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        );
    if status == StatusCode::PARTIAL_CONTENT {
        response = response.header(
            axum::http::header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{len}"),
        );
    }
    Ok(response
        .body(slice_body(disk, start, end, len))
        .map_err(anyhow::Error::from)?)
}

pub(crate) fn percent(text: &str) -> String {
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

/// Pages of a chat attachment that OCR may read when the file has no text layer.
async fn history_tokens(engine: &Engine, chat: &str, content: &str) -> ApiResult<u32> {
    let chars: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(length(content)), 0) FROM messages WHERE chat_id = ?",
    )
    .bind(chat)
    .fetch_one(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let chars = u64::try_from(chars.max(0)).unwrap_or(0) + content.chars().count() as u64;
    // About two characters a token for Bulgarian, so the estimate is not low.
    Ok(u32::try_from(chars / 2).unwrap_or(u32::MAX))
}

async fn provider_spend(engine: &Engine) -> ApiResult<Vec<(crate::breaker::Provider, f64)>> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT coalesce(model, ''), cost FROM messages WHERE role = 'assistant' AND created_at >= strftime('%Y-%m-%dT00:00:00Z', 'now')",
    )
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let mut totals = std::collections::HashMap::new();
    for (model, cost) in rows {
        let Some(provider) = crate::breaker::Provider::of(&model) else {
            continue;
        };
        let usd = cost
            .and_then(|c| serde_json::from_str::<serde_json::Value>(&c).ok())
            .and_then(|v| v.get("usd").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0);
        *totals.entry(provider).or_insert(0.0) += usd;
    }
    Ok(totals.into_iter().collect())
}

const MAX_CHAT_OCR_PAGES: i64 = 20;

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
                "a document in a message is at most 10 MB",
            ));
        }
        let title = file.prompt.clone().unwrap_or_default();
        let mut read = extractor.text(&files.path(id), &file.media_type).await;
        // A scan has no text layer. Read it the way a project does, with OCR,
        // within the same 10 MB cap and a page cap so the reply is not held up.
        if matches!(&read, Ok((text, _)) if text.trim().is_empty()) {
            match extractor
                .ocr_text(&files.path(id), &file.media_type, MAX_CHAT_OCR_PAGES)
                .await
            {
                Ok((text, cut, ocr_pages)) if !text.is_empty() => {
                    tracing::info!(file = %id, ocr_pages, cut, "a chat attachment with no text layer was read with OCR");
                    read = Ok((text, cut));
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(file = %id, "OCR of a chat attachment failed: {error}");
                }
            }
        }
        let (text, cut) = match read {
            Ok((text, cut)) => (Ok(text), cut),
            Err(error) => {
                tracing::warn!(file = %id, media_type = %file.media_type, "an attached file could not be read: {error}");
                (Err(error.to_string()), false)
            }
        };
        out.push(crate::chat::DocumentIn {
            file: crate::images::FileRef {
                id: id.clone(),
                url: files.url(id),
                name: crate::docs::filename(&title, &file.media_type),
                media_type: file.media_type,
                pdf: None,
                contents: None,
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

enum WriteError {
    TooLarge,
    Io(anyhow::Error),
}

impl From<std::io::Error> for WriteError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.into())
    }
}

impl From<axum::Error> for WriteError {
    fn from(error: axum::Error) -> Self {
        Self::Io(error.into())
    }
}

/// Copies the body onto disk in small pieces, stopping once `limit` bytes are in.
async fn write_body(
    body: axum::body::Body,
    path: &std::path::Path,
    limit: u64,
    append: bool,
) -> Result<u64, WriteError> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(path)
        .await?;
    let mut stream = body.into_data_stream();
    let mut written = 0_u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        written += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if written > limit {
            return Err(WriteError::TooLarge);
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(written)
}

async fn account_room(files: &crate::images::Store, user: &str) -> Result<u64, ApiError> {
    let held = files.used_bytes(user).await?;
    Ok(u64::try_from(crate::images::MAX_ACCOUNT_BYTES.saturating_sub(held)).unwrap_or(0))
}

fn quota_error() -> ApiError {
    ApiError::coded(
        StatusCode::PAYLOAD_TOO_LARGE,
        "quota",
        "the account has room for 4 GB of files",
    )
}

fn unsupported() -> ApiError {
    ApiError::coded(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "not_supported",
        "send a photo (JPEG, PNG, WebP), a PDF, a Word, PowerPoint or Excel file, or a CSV",
    )
}

fn offset_conflict(bytes: i64) -> Response {
    let offset = u64::try_from(bytes).unwrap_or(0);
    (
        StatusCode::CONFLICT,
        [(
            axum::http::header::HeaderName::from_static("x-upload-offset"),
            axum::http::HeaderValue::from_str(&offset.to_string())
                .unwrap_or(axum::http::HeaderValue::from_static("0")),
        )],
        Json(json!({
            "error": "the upload continues from a different offset",
            "code": "offset",
            "offset": offset,
        })),
    )
        .into_response()
}

fn header_is(headers: &axum::http::HeaderMap, name: &'static str, value: &str) -> bool {
    headers.get(name).and_then(|v| v.to_str().ok()) == Some(value)
}

fn header_u64(headers: &axum::http::HeaderMap, name: &'static str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A recording is only read by a project, which transcribes it.
fn recording_refused(engine: &Engine, media: &str, for_project: bool) -> Option<ApiError> {
    if !crate::images::is_recording(media) {
        return None;
    }
    let why = if !for_project {
        "a recording can be added to a project, not sent in a chat"
    } else if engine.voice.is_none() {
        "recordings cannot be transcribed here"
    } else {
        return None;
    };
    Some(ApiError::coded(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "not_supported",
        why,
    ))
}

/// A photo added to a project is stored as a one-page PDF, so the project reads
/// it the way it reads a scan.
#[allow(clippy::too_many_arguments)]
async fn store_project_photo(
    files: &crate::images::Store,
    engine: &Engine,
    user: &str,
    id: &str,
    temp: &std::path::Path,
    written: u64,
    name: &str,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    if written > crate::images::MAX_UPLOAD_BYTES as u64 {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a photo is at most 5 MB",
        ));
    }
    let Some(extractor) = &engine.extractor else {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    };
    let wrapped = temp.with_extension("pdf");
    if let Err(error) = extractor.image_pdf(temp, &wrapped).await {
        tracing::warn!("a project photo could not be wrapped as a PDF: {error}");
        let _ = tokio::fs::remove_file(&wrapped).await;
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "the photo could not be read",
        ));
    }
    let pdf_bytes = tokio::fs::metadata(&wrapped)
        .await
        .map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX));
    let saved = files
        .adopt(
            id,
            user,
            "upload",
            "application/pdf",
            &wrapped,
            pdf_bytes,
            Some(name),
        )
        .await?;
    let _ = tokio::fs::remove_file(temp).await;
    let _ = tokio::fs::remove_file(&wrapped).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": saved.id, "url": saved.url, "media_type": "application/pdf" })),
    ))
}

#[allow(clippy::too_many_arguments)]
async fn classify_and_store(
    files: &crate::images::Store,
    engine: &Engine,
    user: &str,
    id: &str,
    temp: &std::path::Path,
    written: u64,
    sent_name: Option<String>,
    for_project: bool,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let name = sent_name.unwrap_or_default();
    let media = crate::images::sniff_file(temp, &name)
        .await?
        .ok_or_else(unsupported)?;
    let bytes = i64::try_from(written).unwrap_or(i64::MAX);
    if media.starts_with("image/") && for_project {
        return store_project_photo(files, engine, user, id, temp, written, &name).await;
    }
    if media.starts_with("image/") {
        if written > crate::images::MAX_UPLOAD_BYTES as u64 {
            return Err(ApiError::coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "a photo is at most 5 MB",
            ));
        }
        let saved = files
            .adopt(id, user, "upload", media, temp, bytes, None)
            .await?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "id": saved.id, "url": saved.url, "media_type": media })),
        ));
    }
    if let Some(refused) = recording_refused(engine, media, for_project) {
        return Err(refused);
    }
    if engine.extractor.is_none() {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    }
    let cap = if for_project {
        crate::images::MAX_PROJECT_FILE_BYTES
    } else {
        crate::images::MAX_DOCUMENT_BYTES
    };
    if written > cap as u64 {
        let limit = if for_project { "512 MB" } else { "10 MB" };
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!("a file is at most {limit}"),
        ));
    }
    let name = if name.is_empty() {
        format!("document.{}", crate::docs::extension(media))
    } else {
        name
    };
    let title = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem)
        .to_owned();
    let saved = files
        .adopt(id, user, "upload", media, temp, bytes, Some(&title))
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": saved.id,
            "url": saved.url,
            "media_type": media,
            "name": crate::docs::filename(&title, media),
        })),
    ))
}

/// `start` and `end` are inclusive. `len == 0` yields an empty body.
fn slice_body(file: tokio::fs::File, start: u64, end: u64, len: u64) -> axum::body::Body {
    let stream = futures_util::stream::unfold(
        (file, start, false),
        move |(mut file, pos, failed)| async move {
            if failed || len == 0 || pos > end {
                return None;
            }
            let want = usize::try_from((end - pos + 1).min(64 * 1024)).unwrap_or(64 * 1024);
            let mut buf = vec![0_u8; want];
            match tokio::io::AsyncReadExt::read(&mut file, &mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    let next = pos + u64::try_from(n).unwrap_or(0);
                    Some((
                        Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)),
                        (file, next, false),
                    ))
                }
                Err(error) => Some((Err(error), (file, pos, true))),
            }
        },
    );
    axum::body::Body::from_stream(stream)
}

/// `bytes=start-end`, `bytes=start-` or `bytes=-suffix`. One range; the end is inclusive.
fn parse_range(header: &str, len: u64) -> Result<(u64, u64), ()> {
    if len == 0 {
        return Err(());
    }
    let spec = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or(())?
        .split(',')
        .next()
        .ok_or(())?
        .trim();
    if let Some(suffix) = spec.strip_prefix('-') {
        let n: u64 = suffix.parse().map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        let n = n.min(len);
        return Ok((len - n, len - 1));
    }
    let (start, end) = spec.split_once('-').ok_or(())?;
    let start: u64 = start.parse().map_err(|_| ())?;
    if start >= len {
        return Err(());
    }
    let end = if end.is_empty() {
        len - 1
    } else {
        end.parse::<u64>().map_err(|_| ())?.min(len - 1)
    };
    if end < start {
        return Err(());
    }
    Ok((start, end))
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

#[derive(Deserialize)]
struct ProductFeedbackBody {
    message: String,
    chat_id: Option<String>,
    page: String,
    app_version: String,
    #[serde(default)]
    attach_chat: bool,
}

async fn product_feedback(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<ProductFeedbackBody>,
) -> ApiResult<StatusCode> {
    let message = body.message.trim();
    if message.is_empty() || body.message.chars().count() > 4000 {
        return Err(ApiError::bad_request(
            "message must contain 1 to 4000 characters",
        ));
    }
    if body.page.is_empty() || body.page.len() > 2048 || body.app_version.len() > 128 {
        return Err(ApiError::bad_request("invalid page or app version"));
    }
    if body.attach_chat && body.chat_id.is_none() {
        return Err(ApiError::bad_request("attaching requires a chat"));
    }
    if let Some(chat) = &body.chat_id {
        let owned: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM chats WHERE id = ? AND user_id = ?)")
                .bind(chat)
                .bind(&user)
                .fetch_one(&engine.pool)
                .await
                .map_err(anyhow::Error::from)?;
        if !owned {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "no such chat"));
        }
    }
    // The limit check and insert share one SQLite write statement.
    let inserted = sqlx::query(
        "INSERT INTO feedback (user_id, comment, chat_id, page, app_version, attach_chat) \
         SELECT ?, ?, ?, ?, ?, ? WHERE (SELECT count(*) FROM feedback \
         WHERE user_id = ? AND rating IS NULL AND created_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-1 hour')) < 10"
    ).bind(&user).bind(message).bind(&body.chat_id).bind(&body.page)
        .bind(&body.app_version).bind(body.attach_chat).bind(&user)
        .execute(&engine.pool).await.map_err(anyhow::Error::from)?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "at most 10 reports per hour",
        ));
    }
    Ok(StatusCode::CREATED)
}

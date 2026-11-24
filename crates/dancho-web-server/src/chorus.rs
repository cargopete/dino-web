//! Chorus: one question put to every model at once. The models run in the
//! chorus service on this host (`DANCHO_WEB_CHORUS`), on the operator's own CLI
//! logins and keys; this only checks who is asking and passes its stream on.

use std::time::Duration;
use std::time::Instant;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::api::ApiError;
use crate::auth;
use crate::auth::CurrentUser;
use crate::chat::Engine;

/// Chorus gives each model five minutes, then writes the summary.
const ASK_TIMEOUT: Duration = Duration::from_mins(15);
const QUESTION_CHARS: usize = 8_000;
/// Opus reads every answer before its first word of the summary, and that silence
/// was cut at 128 s on 21 Nov (#359), so a quiet stream gets a line of its own.
const KEEP_ALIVE: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(15)
};
/// What the answers handed back for a summary or a chat may hold, together.
const ANSWERS_CHARS: usize = 150_000;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/chorus", post(ask))
        .route("/api/chorus/summary", post(summary))
        .route("/api/chorus/chat", post(to_chat))
        .route("/api/chorus/models", get(models))
}

#[derive(Deserialize)]
struct Ask {
    question: String,
}

#[derive(Deserialize, serde::Serialize)]
struct Answer {
    name: String,
    text: String,
}

#[derive(Deserialize)]
struct Answered {
    question: String,
    answers: Vec<Answer>,
    #[serde(default)]
    summary: Option<String>,
}

impl Answered {
    fn check(&self) -> Result<(), ApiError> {
        let question = self.question.trim();
        let chars: usize = self
            .answers
            .iter()
            .map(|a| a.name.chars().count() + a.text.chars().count())
            .sum::<usize>()
            + self.summary.as_deref().map_or(0, |s| s.chars().count());
        if question.is_empty() || question.chars().count() > QUESTION_CHARS {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("a question, under {QUESTION_CHARS} characters"),
            ));
        }
        if self.answers.is_empty() || self.answers.len() > 12 || chars > ANSWERS_CHARS {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("1 to 12 answers, under {ANSWERS_CHARS} characters together"),
            ));
        }
        Ok(())
    }
}

fn base(engine: &Engine) -> Result<&str, ApiError> {
    engine.chorus.as_deref().ok_or_else(|| {
        ApiError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "chorus_off",
            "chorus is not set up",
        )
    })
}

fn down() -> ApiError {
    ApiError::coded(
        StatusCode::BAD_GATEWAY,
        "chorus_down",
        "chorus is not answering",
    )
}

async fn models(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let base = base(&engine)?;
    let response = reqwest::Client::new()
        .get(format!("{base}/models"))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| down())?;
    Ok(Json(response.json().await.map_err(|_| down())?))
}

async fn ask(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Ask>,
) -> Result<Response, ApiError> {
    let base = base(&engine)?.to_owned();
    let question = body.question.trim();
    if question.is_empty() || question.chars().count() > QUESTION_CHARS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("a question, under {QUESTION_CHARS} characters"),
        ));
    }
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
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
    let upstream = reqwest::Client::new()
        .post(format!("{base}/ask"))
        .timeout(ASK_TIMEOUT)
        .json(&json!({ "question": question }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| down())?;
    tracing::info!(user = %user, chars = question.chars().count(), "chorus question");
    Ok(relay(upstream, user, "question"))
}

/// The summary again, from answers the page already has, when the first one failed.
async fn summary(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Answered>,
) -> Result<Response, ApiError> {
    let base = base(&engine)?.to_owned();
    body.check()?;
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    let upstream = reqwest::Client::new()
        .post(format!("{base}/summary"))
        .timeout(ASK_TIMEOUT)
        .json(&json!({ "question": body.question.trim(), "answers": body.answers }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| down())?;
    tracing::info!(user = %user, answers = body.answers.len(), "chorus summary again");
    Ok(relay(upstream, user, "summary again"))
}

/// A kept chat holding the question and what Chorus said, to carry on from.
async fn to_chat(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Answered>,
) -> Result<Json<Value>, ApiError> {
    use std::fmt::Write as _;

    body.check()?;
    if !auth::consented(&engine, &user).await? {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "accept the privacy notice first",
        ));
    }
    let question = body.question.trim();
    let mut said = String::new();
    if let Some(summary) = body
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = write!(said, "{summary}\n\n---\n\n");
    }
    for answer in &body.answers {
        let _ = write!(
            said,
            "### {}\n\n{}\n\n",
            answer.name.trim(),
            answer.text.trim()
        );
    }
    let internal =
        |e: anyhow::Error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let chat = crate::db::create_chat(&engine.pool, &user, None)
        .await
        .map_err(internal)?;
    let title: String = question.chars().take(60).collect();
    crate::db::rename_chat(&engine.pool, &user, &chat.id, title.trim())
        .await
        .map_err(internal)?;
    crate::db::add_message(&engine.pool, &chat.id, "user", question, &[], None)
        .await
        .map_err(internal)?;
    crate::db::add_message(
        &engine.pool,
        &chat.id,
        "assistant",
        said.trim_end(),
        &[],
        Some(CHORUS),
    )
    .await
    .map_err(internal)?;
    tracing::info!(user = %user, chat = %chat.id, "chorus carried into a chat");
    Ok(Json(json!({ "id": chat.id, "title": title.trim() })))
}

/// The model a chat carried over from Chorus names on its first reply.
pub const CHORUS: &str = "chorus";

#[derive(Default)]
struct Run {
    started: Option<Instant>,
    ended: Option<(Instant, String)>,
    searches: u32,
}

/// Passes chorus's lines on whole, with a keep-alive line in any quiet spell, and
/// logs how each model and the summary ended once the stream does.
fn relay(upstream: reqwest::Response, user: String, what: &'static str) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<String, std::convert::Infallible>>(64);
    tokio::spawn(async move {
        let begun = Instant::now();
        let run = crate::db::new_id();
        let mut models: Vec<(String, Run)> = Vec::new();
        let mut body = upstream.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let ping = json!({ "model": "", "kind": "ping", "text": "" }).to_string() + "\n";
        let ending = loop {
            let chunk = match tokio::time::timeout(KEEP_ALIVE, body.next()).await {
                Err(_) => {
                    if tx.send(Ok(ping.clone())).await.is_err() {
                        break "the page left".to_owned();
                    }
                    continue;
                }
                Ok(None) => break "finished".to_owned(),
                Ok(Some(Err(error))) => break format!("chorus dropped the stream: {error}"),
                Ok(Some(Ok(chunk))) => chunk,
            };
            buffer.extend_from_slice(&chunk);
            let mut left = false;
            while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line).into_owned();
                note(&run, &mut models, &line);
                if tx.send(Ok(line)).await.is_err() {
                    left = true;
                    break;
                }
            }
            if left {
                break "the page left".to_owned();
            }
        };
        let outcomes: Vec<String> = models
            .iter()
            .map(|(model, r)| {
                let start = r.started.unwrap_or(begun);
                let searches = r.searches;
                match &r.ended {
                    Some((at, how)) => format!(
                        "{model} {how} {:.1}s, {searches} searches",
                        (*at - start).as_secs_f64()
                    ),
                    None => format!(
                        "{model} unfinished {:.1}s, {searches} searches",
                        start.elapsed().as_secs_f64()
                    ),
                }
            })
            .collect();
        tracing::info!(
            run = %run,
            user = %user,
            secs = format!("{:.1}", begun.elapsed().as_secs_f64()),
            "chorus {what} ended, {ending}: {}",
            outcomes.join("; ")
        );
    });
    Response::builder()
        .header("content-type", "application/x-ndjson")
        // Not an event stream, so `untransformed` misses it, but it must pass through as unbuffered.
        .header("cache-control", "no-store, no-transform")
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .expect("valid response")
}

fn note(run: &str, models: &mut Vec<(String, Run)>, line: &str) {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let (Some(model), Some(kind)) = (event["model"].as_str(), event["kind"].as_str()) else {
        return;
    };
    let at = models
        .iter()
        .position(|(m, _)| m == model)
        .unwrap_or_else(|| {
            models.push((model.to_owned(), Run::default()));
            models.len() - 1
        });
    let entry = &mut models[at].1;
    entry.started.get_or_insert_with(Instant::now);
    match kind {
        "done" => entry.ended = Some((Instant::now(), "done".into())),
        "searching" => entry.searches += 1,
        "error" => {
            let text = event["text"].as_str().unwrap_or_default();
            tracing::warn!(run = %run, model = %model, "chorus model failed: {text}");
            entry.ended = Some((Instant::now(), format!("failed ({text})")));
        }
        "reset" => {
            tracing::warn!(run = %run, model = %model, "chorus {model} dropped and is being written again");
        }
        _ => {}
    }
}

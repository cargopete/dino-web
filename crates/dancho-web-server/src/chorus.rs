//! Chorus: one question put to every model at once. The models run in the
//! chorus service on this host (`DANCHO_WEB_CHORUS`), on the operator's own CLI
//! logins and keys; this only checks who is asking and passes its stream on.

use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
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

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/chorus", post(ask))
        .route("/api/chorus/models", get(models))
}

#[derive(Deserialize)]
struct Ask {
    question: String,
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
    Ok(Response::builder()
        .header("content-type", "application/x-ndjson")
        // Not an event stream, so `untransformed` misses it, but it must pass through as unbuffered.
        .header("cache-control", "no-store, no-transform")
        .body(Body::from_stream(upstream.bytes_stream()))
        .expect("valid response"))
}

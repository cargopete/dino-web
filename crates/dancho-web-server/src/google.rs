//! Private Google Drive files as project sources. A person connects their
//! Google account once with the `drive.file` scope, which reaches only the
//! files they pick in Google's Picker, so no restricted-scope review is
//! needed. The refresh token is kept encrypted; an access token is made from
//! it each time a file is fetched, and for the Picker in the browser.

use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use axum::Json;
use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Redirect;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::KeyInit;
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::Aead;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;

const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
/// A connection started and not finished within this is refused.
const STATE_MINUTES: i64 = 10;

/// Everything Google needs: the OAuth client, the Picker's browser key and
/// project number, and the key the refresh tokens are encrypted with.
#[derive(Clone)]
pub struct Google {
    pub client_id: String,
    pub client_secret: String,
    pub picker_key: String,
    pub app_id: String,
    /// 32 bytes.
    pub token_key: [u8; 32],
    /// Where Google sends the person back, `/api/google/callback` on the app.
    pub redirect_url: String,
    /// The page the person lands on when it is done.
    pub app_url: String,
    pub endpoints: Endpoints,
}

#[derive(Clone)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
    pub drive: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            drive: "https://www.googleapis.com/drive/v3".into(),
        }
    }
}

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/google", get(status).delete(disconnect))
        .route("/api/google/connect", get(connect))
        .route("/api/google/callback", get(callback))
        .route("/api/google/token", post(token))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("a client with a timeout and an agent builds")
}

fn off() -> ApiError {
    ApiError::coded(
        StatusCode::NOT_FOUND,
        "not_supported",
        "Google Drive is not set up here",
    )
}

fn google(engine: &Engine) -> Result<&Google, ApiError> {
    engine.google.as_deref().ok_or_else(off)
}

async fn connected(pool: &SqlitePool, user: &str) -> anyhow::Result<bool> {
    let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM google_accounts WHERE user_id = ?")
        .bind(user)
        .fetch_optional(pool)
        .await?;
    Ok(found.is_some())
}

async fn status(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let Some(google) = engine.google.as_deref() else {
        return Ok(Json(json!({ "available": false, "connected": false })));
    };
    Ok(Json(json!({
        "available": true,
        "connected": connected(&engine.pool, &user).await?,
        "client_id": google.client_id,
        "picker_key": google.picker_key,
        "app_id": google.app_id,
    })))
}

/// Sends the person to Google's consent page. The state is single-use and
/// tied to them, so a callback cannot connect someone else's account.
async fn connect(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> Result<Redirect, ApiError> {
    let google = google(&engine)?;
    let state = crate::db::new_id();
    sqlx::query("INSERT INTO google_states (state, user_id) VALUES (?, ?)")
        .bind(&state)
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let mut url = reqwest::Url::parse(&google.endpoints.auth).map_err(anyhow::Error::from)?;
    url.query_pairs_mut()
        .append_pair("client_id", &google.client_id)
        .append_pair("redirect_uri", &google.redirect_url)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("access_type", "offline")
        // Without it a second connection gets no refresh token.
        .append_pair("prompt", "consent")
        .append_pair("include_granted_scopes", "true")
        .append_pair("state", &state);
    Ok(Redirect::to(url.as_str()))
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Query(back): Query<Callback>,
) -> Result<Response, ApiError> {
    let google = google(&engine)?;
    let done = |outcome: &str| {
        Redirect::to(&format!("{}/?google={outcome}", google.app_url)).into_response()
    };
    let Some(state) = back.state else {
        return Ok(done("refused"));
    };
    let taken = sqlx::query(&format!(
        "DELETE FROM google_states WHERE state = ? AND user_id = ? \
         AND created_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-{STATE_MINUTES} minutes')"
    ))
    .bind(&state)
    .bind(&user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if taken.rows_affected() == 0 || back.error.is_some() {
        return Ok(done("refused"));
    }
    let Some(code) = back.code else {
        return Ok(done("refused"));
    };
    let reply = match exchange(
        google,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &google.redirect_url),
        ],
    )
    .await
    {
        Ok(reply) => reply,
        Err(error) => {
            tracing::warn!("Google refused the connection: {error:#}");
            return Ok(done("failed"));
        }
    };
    let Some(refresh) = reply["refresh_token"].as_str() else {
        tracing::warn!("Google gave no refresh token");
        return Ok(done("failed"));
    };
    sqlx::query(
        "INSERT INTO google_accounts (user_id, refresh_token) VALUES (?, ?) \
         ON CONFLICT (user_id) DO UPDATE SET refresh_token = excluded.refresh_token, \
         connected_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(&user)
    .bind(seal(&google.token_key, refresh)?)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(done("connected"))
}

/// A short-lived access token for the Picker in the browser. It reaches only
/// the files this app may already open and the ones the person picks.
async fn token(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let google = google(&engine)?;
    let access = access_token(google, &engine.pool, &user).await?;
    Ok(Json(json!({ "access_token": access })))
}

async fn disconnect(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> Result<StatusCode, ApiError> {
    let google = google(&engine)?;
    let sealed: Option<String> =
        sqlx::query_scalar("DELETE FROM google_accounts WHERE user_id = ? RETURNING refresh_token")
            .bind(&user)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    if let Some(refresh) = sealed.and_then(|s| open(&google.token_key, &s).ok()) {
        let revoked = client()
            .post(&google.endpoints.revoke)
            .form(&[("token", refresh.as_str())])
            .send()
            .await;
        if let Err(error) = revoked {
            tracing::warn!("could not revoke a Google token: {error}");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn exchange(google: &Google, form: &[(&str, &str)]) -> anyhow::Result<Value> {
    let mut form = form.to_vec();
    form.push(("client_id", &google.client_id));
    form.push(("client_secret", &google.client_secret));
    let response = client()
        .post(&google.endpoints.token)
        .form(&form)
        .send()
        .await
        .context("Google could not be reached")?;
    let status = response.status();
    let reply: Value = response.json().await.context("Google replied oddly")?;
    if !status.is_success() {
        bail!(
            "Google refused ({status}): {}",
            reply["error_description"]
                .as_str()
                .or_else(|| reply["error"].as_str())
                .unwrap_or("no reason")
        );
    }
    Ok(reply)
}

fn not_connected() -> ApiError {
    ApiError::coded(
        StatusCode::FORBIDDEN,
        "not_connected",
        "connect Google Drive first",
    )
}

/// A fresh access token for the person's Drive. A token Google no longer
/// honours, because access was withdrawn, ends the connection.
pub async fn access_token(
    google: &Google,
    pool: &SqlitePool,
    user: &str,
) -> Result<String, ApiError> {
    let sealed: Option<String> =
        sqlx::query_scalar("SELECT refresh_token FROM google_accounts WHERE user_id = ?")
            .bind(user)
            .fetch_optional(pool)
            .await
            .map_err(anyhow::Error::from)?;
    let refresh = open(&google.token_key, &sealed.ok_or_else(not_connected)?)?;
    match exchange(
        google,
        &[("grant_type", "refresh_token"), ("refresh_token", &refresh)],
    )
    .await
    {
        Ok(reply) => reply["access_token"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("Google gave no access token").into()),
        Err(error) if error.to_string().contains("invalid_grant") => {
            let _ = sqlx::query("DELETE FROM google_accounts WHERE user_id = ?")
                .bind(user)
                .execute(pool)
                .await;
            Err(not_connected())
        }
        Err(error) => Err(ApiError::coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unreachable",
            format!("{error:#}"),
        )),
    }
}

/// A Drive file this person may read, as bytes, with its name. Google's own
/// documents are exported to their Office form.
pub async fn download(
    google: &Google,
    pool: &SqlitePool,
    user: &str,
    file: &str,
) -> Result<(String, Vec<u8>), ApiError> {
    let unreachable =
        |message: String| ApiError::coded(StatusCode::UNPROCESSABLE_ENTITY, "unreachable", message);
    let access = access_token(google, pool, user).await?;
    let http = client();
    let base = format!("{}/files/{file}", google.endpoints.drive);
    let meta = http
        .get(&base)
        .bearer_auth(&access)
        .query(&[("fields", "name,mimeType"), ("supportsAllDrives", "true")])
        .send()
        .await
        .map_err(|_| unreachable("Google Drive could not be reached".into()))?;
    if !meta.status().is_success() {
        return Err(unreachable(format!(
            "Google Drive would not hand over the file ({})",
            meta.status()
        )));
    }
    let meta: Value = meta
        .json()
        .await
        .map_err(|_| unreachable("Google Drive replied oddly".into()))?;
    let name = meta["name"].as_str().unwrap_or("Drive file").to_owned();
    let export = match meta["mimeType"].as_str().unwrap_or_default() {
        "application/vnd.google-apps.document" => Some((crate::docs::DOCX, "docx")),
        "application/vnd.google-apps.spreadsheet" => Some((crate::docs::XLSX, "xlsx")),
        "application/vnd.google-apps.presentation" => Some((crate::docs::PPTX, "pptx")),
        _ => None,
    };
    let request = match export {
        Some((media_type, _)) => http
            .get(format!("{base}/export"))
            .query(&[("mimeType", media_type)]),
        None => http
            .get(&base)
            .query(&[("alt", "media"), ("supportsAllDrives", "true")]),
    };
    let response = request
        .bearer_auth(&access)
        .send()
        .await
        .map_err(|_| unreachable("Google Drive could not be reached".into()))?;
    if !response.status().is_success() {
        return Err(unreachable(format!(
            "Google Drive would not hand over the file ({})",
            response.status()
        )));
    }
    if response
        .content_length()
        .is_some_and(|n| n > crate::images::MAX_PROJECT_FILE_BYTES as u64)
    {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a project file is at most 512 MB",
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| unreachable("the file stopped arriving".into()))?;
    let name = match export {
        Some((_, ext)) => format!("{name}.{ext}"),
        None => name,
    };
    Ok((name, bytes.to_vec()))
}

/// The token encrypted under the server's key, a fresh nonce in front.
fn seal(key: &[u8; 32], plain: &str) -> anyhow::Result<String> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce = [0_u8; 24];
    getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let sealed = cipher
        .encrypt((&nonce).into(), plain.as_bytes())
        .map_err(|_| anyhow::anyhow!("the token could not be encrypted"))?;
    let mut out = nonce.to_vec();
    out.extend(sealed);
    Ok(STANDARD.encode(out))
}

fn open(key: &[u8; 32], sealed: &str) -> anyhow::Result<String> {
    let raw = STANDARD
        .decode(sealed)
        .context("a stored token is garbled")?;
    if raw.len() < 24 {
        bail!("a stored token is garbled");
    }
    let (nonce, body) = raw.split_at(24);
    let plain = XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), body)
        .map_err(|_| anyhow::anyhow!("a stored token does not open with this key"))?;
    String::from_utf8(plain).context("a stored token is garbled")
}

/// Reads the key the refresh tokens are encrypted with: 32 bytes in base64.
pub fn token_key(raw: &str) -> anyhow::Result<[u8; 32]> {
    let bytes = STANDARD
        .decode(raw.trim())
        .context("DANCHO_WEB_TOKEN_KEY is not base64")?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("DANCHO_WEB_TOKEN_KEY must be 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_opens_only_with_its_key() {
        let key = [7_u8; 32];
        let sealed = seal(&key, "1//refresh").unwrap();
        assert!(!sealed.contains("refresh"));
        assert_ne!(
            seal(&key, "1//refresh").unwrap(),
            sealed,
            "a nonce each time"
        );
        assert_eq!(open(&key, &sealed).unwrap(), "1//refresh");
        assert!(open(&[8_u8; 32], &sealed).is_err());
        assert!(token_key(&STANDARD.encode([1_u8; 32])).is_ok());
        assert!(token_key(&STANDARD.encode([1_u8; 16])).is_err());
    }
}

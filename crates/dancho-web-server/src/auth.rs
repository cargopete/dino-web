//! Username and password accounts, sessions, and the daily message allowance.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use argon2::Argon2;
use argon2::PasswordHash;
use argon2::PasswordHasher;
use argon2::PasswordVerifier;
use argon2::password_hash::SaltString;
use axum::Json;
use axum::Router;
use axum::extract::FromRequestParts;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::chat::Engine;
use crate::config::Auth;
use crate::config::Password;
use crate::db;

const SESSION_COOKIE: &str = "dancho_session";
const SESSION_SECONDS: u32 = 30 * 24 * 60 * 60;
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";
const MIN_PASSWORD: usize = 8;
const MAX_PASSWORD: usize = 256;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/password", post(change_password))
        .route("/api/auth/forgot", post(forgot))
        .route("/api/me", get(me).delete(delete_account))
        .route("/api/consent", post(consent))
        .route("/api/me/news", post(news_seen))
}

/// Shown to people before they can chat. Bump it when the notice changes.
pub const CONSENT_VERSION: &str = "2026-11-14";

/// Whether this person has accepted the notice. Development needs no notice.
pub async fn consented(engine: &Engine, user: &str) -> anyhow::Result<bool> {
    if matches!(*engine.auth, Auth::Dev) {
        return Ok(true);
    }
    Ok(current_consent(engine, user).await?.as_deref() == Some("accepted"))
}

/// The answer given to the notice now in force. An answer to an older notice
/// is no answer, so a changed notice is put to everyone again.
async fn current_consent(engine: &Engine, user: &str) -> anyhow::Result<Option<String>> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT consent, consent_version FROM users WHERE id = ?")
            .bind(user)
            .fetch_optional(&engine.pool)
            .await?;
    Ok(row.and_then(|(consent, version)| {
        consent.filter(|_| version.as_deref() == Some(CONSENT_VERSION))
    }))
}

/// Whether the admin set this person's password and they have yet to choose their own.
pub async fn must_change_password(engine: &Engine, user: &str) -> anyhow::Result<bool> {
    if matches!(*engine.auth, Auth::Dev) {
        return Ok(false);
    }
    Ok(
        sqlx::query_scalar("SELECT must_change_password FROM users WHERE id = ?")
            .bind(user)
            .fetch_optional(&engine.pool)
            .await?
            .unwrap_or(false),
    )
}

/// Who is asking: the signed-in user, or the local user in development.
pub struct CurrentUser(pub String);

impl FromRequestParts<Engine> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, engine: &Engine) -> Result<Self, ApiError> {
        if matches!(*engine.auth, Auth::Dev) {
            return Ok(Self(db::LOCAL_USER.into()));
        }
        let token = cookie(&parts.headers, SESSION_COOKIE).ok_or_else(ApiError::unauthorized)?;
        let user: Option<String> = sqlx::query_scalar(&format!(
            "SELECT user_id FROM sessions WHERE token_hash = ? AND expires_at > {NOW}"
        ))
        .bind(hash(&token))
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
        let user = user.ok_or_else(ApiError::unauthorized)?;
        // At most once every five minutes, so reading a chat is not a write.
        sqlx::query(&format!(
            "UPDATE users SET last_seen_at = {NOW} WHERE id = ? AND \
             (last_seen_at IS NULL OR last_seen_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-5 minutes'))"
        ))
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
        Ok(Self(user))
    }
}

/// (action, client address) to (window start, attempts in it).
type Attempts = HashMap<(&'static str, String), (Instant, u32)>;

/// Attempts per client address in a window, for sign-in and sign-up.
#[derive(Default)]
pub struct Limiter {
    seen: Mutex<Attempts>,
}

impl Limiter {
    fn allow(&self, action: &'static str, client: &str, max: u32, window: Duration) -> bool {
        let now = Instant::now();
        let mut seen = self.seen.lock().expect("limiter");
        if seen.len() > 10_000 {
            seen.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_hours(1));
        }
        let entry = seen.entry((action, client.to_owned())).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        entry.1 += 1;
        entry.1 <= max
    }
}

/// The address the front proxy saw. Caddy sets this itself and does not pass
/// on a value the client sent, so it cannot be chosen by the caller.
fn client(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map_or_else(|| "direct".into(), |ip| ip.trim().to_owned())
}

/// Counts one message against today's allowance. `false` once it is spent.
/// Counts one picture against today's allowance. `false` once it is spent.
pub async fn take_image(pool: &SqlitePool, user: &str, limit: u32) -> anyhow::Result<bool> {
    sqlx::query("INSERT INTO usage (user_id, day) VALUES (?, date('now')) ON CONFLICT DO NOTHING")
        .bind(user)
        .execute(pool)
        .await?;
    let taken: Option<i64> = sqlx::query_scalar(
        "UPDATE usage SET images = images + 1 \
         WHERE user_id = ? AND day = date('now') AND images < ? RETURNING images",
    )
    .bind(user)
    .bind(limit)
    .fetch_optional(pool)
    .await?;
    Ok(taken.is_some())
}

/// A drawing that failed is not charged.
pub async fn give_back_image(pool: &SqlitePool, user: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE usage SET images = images - 1 WHERE user_id = ? AND day = date('now') AND images > 0",
    )
    .bind(user)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn take_message(pool: &SqlitePool, user: &str, limit: u32) -> anyhow::Result<bool> {
    sqlx::query("INSERT INTO usage (user_id, day) VALUES (?, date('now')) ON CONFLICT DO NOTHING")
        .bind(user)
        .execute(pool)
        .await?;
    let taken: Option<i64> = sqlx::query_scalar(
        "UPDATE usage SET messages = messages + 1 \
         WHERE user_id = ? AND day = date('now') AND messages < ? RETURNING messages",
    )
    .bind(user)
    .bind(limit)
    .fetch_optional(pool)
    .await?;
    Ok(taken.is_some())
}

async fn me_json(engine: &Engine, user: &str) -> Result<serde_json::Value, ApiError> {
    let row: Option<(String, Option<String>, bool)> =
        sqlx::query_as("SELECT name, username, must_change_password FROM users WHERE id = ?")
            .bind(user)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    let (name, username, must_change_password) = row.ok_or_else(ApiError::unauthorized)?;
    let consent = if matches!(*engine.auth, Auth::Dev) {
        Some("accepted".to_owned())
    } else {
        current_consent(engine, user).await?
    };
    let admin = username
        .as_ref()
        .is_some_and(|name| engine.admins.contains(name));
    let (today, images_today): (i64, i64) = sqlx::query_as(
        "SELECT messages, images FROM usage WHERE user_id = ? AND day = date('now')",
    )
    .bind(user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?
    .unwrap_or((0, 0));
    let mut usage = json!({ "used": today, "limit": engine.daily_limit });
    if engine.painter.is_some() {
        usage["images_used"] = images_today.into();
        usage["images_limit"] = engine.daily_images.into();
    }
    let news_seen: Vec<String> =
        sqlx::query_scalar("SELECT version FROM news_seen WHERE user_id = ?")
            .bind(user)
            .fetch_all(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    Ok(json!({
        "id": user,
        "name": name,
        "username": username,
        "consent": consent,
        "must_change_password": must_change_password && !matches!(*engine.auth, Auth::Dev),
        "admin": admin,
        "usage": usage,
        "news_seen": news_seen,
    }))
}

/// Also renews the session: the page asks on every load and after every
/// reply, so someone who keeps using dancho is never signed out.
async fn me(
    State(engine): State<Engine>,
    headers: HeaderMap,
    CurrentUser(user): CurrentUser,
) -> Result<Response, ApiError> {
    let body = Json(me_json(&engine, &user).await?);
    let (Auth::Password(settings), Some(token)) = (&*engine.auth, cookie(&headers, SESSION_COOKIE))
    else {
        return Ok(body.into_response());
    };
    sqlx::query(
        "UPDATE sessions SET expires_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '+30 days') \
         WHERE token_hash = ?",
    )
    .bind(hash(&token))
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let renewed = set_cookie(settings, &token, SESSION_SECONDS);
    Ok(([(header::SET_COOKIE, renewed)], body).into_response())
}

fn password_auth(engine: &Engine) -> Result<&Password, ApiError> {
    match &*engine.auth {
        Auth::Password(password) => Ok(password),
        Auth::Dev => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "sign-in is off in development",
        )),
    }
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    #[serde(default)]
    code: Option<String>,
    /// Where they live, asked at sign-up so that a first local question has a place.
    #[serde(default)]
    town: Option<String>,
}

/// The note a new account starts with. A town is one short line, nothing else.
fn first_note(town: Option<&str>) -> String {
    let town: String = town
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let town = town.trim();
    if town.is_empty() {
        String::new()
    } else {
        format!("Lives in {town}.")
    }
}

fn normalise_username(raw: &str) -> Result<String, ApiError> {
    let username = raw.trim().to_lowercase();
    let valid = (3..=32).contains(&username.chars().count())
        && username
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'));
    if valid {
        Ok(username)
    } else {
        Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "invalid_username",
            "a username is 3 to 32 letters, digits, dots, dashes or underscores",
        ))
    }
}

fn check_length(password: &str) -> Result<(), ApiError> {
    if (MIN_PASSWORD..=MAX_PASSWORD).contains(&password.chars().count()) {
        Ok(())
    } else {
        Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "weak_password",
            format!("a password is {MIN_PASSWORD} to {MAX_PASSWORD} characters"),
        ))
    }
}

async fn register(
    State(engine): State<Engine>,
    headers: HeaderMap,
    Json(body): Json<Credentials>,
) -> Result<Response, ApiError> {
    let settings = password_auth(&engine)?;
    if !engine
        .limiter
        .allow("register", &client(&headers), 5, Duration::from_hours(1))
    {
        return Err(ApiError::rate_limited());
    }
    if let Some(expected) = &settings.signup_code
        && body.code.as_deref().map(str::trim) != Some(expected.as_str())
    {
        return Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "bad_code",
            "the sign-up code is wrong",
        ));
    }
    let username = normalise_username(&body.username)?;
    check_length(&body.password)?;
    let password_hash = hash_password(body.password).await?;
    let created = sqlx::query(
        "INSERT INTO users (id, name, username, password_hash, memory) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT DO NOTHING",
    )
    .bind(db::new_id())
    .bind(&username)
    .bind(&username)
    .bind(password_hash)
    .bind(first_note(body.town.as_deref()))
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if created.rows_affected() == 0 {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "username_taken",
            "that username is taken",
        ));
    }
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(&username)
        .fetch_one(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    tracing::info!(user = %user, "account created");
    signed_in(&engine, settings, &user).await
}

async fn login(
    State(engine): State<Engine>,
    headers: HeaderMap,
    Json(body): Json<Credentials>,
) -> Result<Response, ApiError> {
    let settings = password_auth(&engine)?;
    if !engine
        .limiter
        .allow("login", &client(&headers), 10, Duration::from_mins(15))
    {
        return Err(ApiError::rate_limited());
    }
    let username = body.username.trim().to_lowercase();
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ?")
            .bind(&username)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    // An unknown name still costs a hash, so timing does not say which names exist.
    let (user, stored) = row.unwrap_or_else(|| (String::new(), DUMMY_HASH.into()));
    let ok = verify_password(body.password, stored).await?;
    if !ok || user.is_empty() {
        return Err(ApiError::coded(
            StatusCode::UNAUTHORIZED,
            "bad_credentials",
            "wrong username or password",
        ));
    }
    signed_in(&engine, settings, &user).await
}

async fn signed_in(engine: &Engine, settings: &Password, user: &str) -> Result<Response, ApiError> {
    let token = random_token();
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) \
         VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '+30 days'))",
    )
    .bind(hash(&token))
    .bind(user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let cookie = set_cookie(settings, &token, SESSION_SECONDS);
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(me_json(engine, user).await?),
    )
        .into_response())
}

async fn logout(State(engine): State<Engine>, headers: HeaderMap) -> Result<Response, ApiError> {
    let settings = password_auth(&engine)?;
    if let Some(token) = cookie(&headers, SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(hash(&token))
            .execute(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    }
    let cleared = set_cookie(settings, "", 0);
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cleared)]).into_response())
}

#[derive(Deserialize)]
struct Forgotten {
    username: String,
    /// How to reach them, as they choose to say.
    #[serde(default)]
    note: Option<String>,
}

/// Typed by anyone, so one line of printable text, cut short.
fn one_line(raw: &str, max: usize) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control() && *c != '`')
        .take(max)
        .collect()
}

/// Someone who cannot sign in asks the admin for a new password. The answer is
/// the same whether or not the name exists, so it does not say which names do.
async fn forgot(
    State(engine): State<Engine>,
    headers: HeaderMap,
    Json(body): Json<Forgotten>,
) -> Result<StatusCode, ApiError> {
    let settings = password_auth(&engine)?;
    let username = one_line(&body.username, 64).to_lowercase();
    if username.is_empty() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "invalid_username",
            "give the username you signed up with",
        ));
    }
    let hour = Duration::from_hours(1);
    if !engine.limiter.allow("forgot", &client(&headers), 5, hour)
        || !engine.limiter.allow("forgot-name", &username, 3, hour)
    {
        return Err(ApiError::rate_limited());
    }
    let note = one_line(body.note.as_deref().unwrap_or_default(), 200);
    let user: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(&username)
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query("INSERT INTO password_requests (id, username, user_id, note) VALUES (?, ?, ?, ?)")
        .bind(db::new_id())
        .bind(&username)
        .bind(&user)
        .bind(&note)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    tracing::info!(exists = user.is_some(), "forgotten password asked");
    if let Some(alerter) = &settings.alerter {
        let admin = format!("{}/admin", settings.app_url);
        let (account, link) = match &user {
            Some(id) => ("an account", format!("{admin}?user={id}")),
            None => ("no such account", admin),
        };
        let note = if note.is_empty() {
            String::new()
        } else {
            format!("\nNote: {note}")
        };
        alerter.post(&format!(
            "Forgotten password: `{username}` ({account}).{note}\n{link}"
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Answered: the person can sign in again.
async fn clear_password_requests(engine: &Engine, user: &str) -> Result<(), ApiError> {
    sqlx::query("DELETE FROM password_requests WHERE user_id = ?")
        .bind(user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(())
}

#[derive(Deserialize)]
struct PasswordChange {
    current: String,
    password: String,
}

/// The person's own new password. Their other sessions end, since one of them
/// may be the reason for the change.
async fn change_password(
    State(engine): State<Engine>,
    headers: HeaderMap,
    CurrentUser(user): CurrentUser,
    Json(body): Json<PasswordChange>,
) -> Result<Response, ApiError> {
    password_auth(&engine)?;
    if !engine
        .limiter
        .allow("password", &client(&headers), 10, Duration::from_mins(15))
    {
        return Err(ApiError::rate_limited());
    }
    let stored: Option<String> = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(&user)
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?
        .flatten();
    let stored = stored.unwrap_or_else(|| DUMMY_HASH.into());
    if !verify_password(body.current.clone(), stored).await? {
        return Err(ApiError::coded(
            StatusCode::UNAUTHORIZED,
            "bad_credentials",
            "the current password is wrong",
        ));
    }
    check_length(&body.password)?;
    if body.password == body.current {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "same_password",
            "the new password must differ from the current one",
        ));
    }
    let password_hash = hash_password(body.password).await?;
    sqlx::query("UPDATE users SET password_hash = ?, must_change_password = 0 WHERE id = ?")
        .bind(password_hash)
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let current = cookie(&headers, SESSION_COOKIE).map(|token| hash(&token));
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash IS NOT ?")
        .bind(&user)
        .bind(current)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    clear_password_requests(&engine, &user).await?;
    tracing::info!(user = %user, "password changed");
    Ok(Json(me_json(&engine, &user).await?).into_response())
}

/// The admin's reset: a temporary password the person must replace when they
/// next sign in, and every session of theirs ended.
pub async fn set_temporary_password(
    engine: &Engine,
    user: &str,
    password: String,
) -> Result<(), ApiError> {
    password_auth(engine)?;
    check_length(&password)?;
    let password_hash = hash_password(password).await?;
    let done = sqlx::query(
        "UPDATE users SET password_hash = ?, must_change_password = 1 \
         WHERE id = ? AND username IS NOT NULL",
    )
    .bind(password_hash)
    .bind(user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such account"));
    }
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    clear_password_requests(engine, user).await?;
    tracing::info!(user = %user, "temporary password set");
    Ok(())
}

#[derive(Deserialize)]
struct ConsentBody {
    accept: bool,
}

async fn consent(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<ConsentBody>,
) -> Result<Response, ApiError> {
    password_auth(&engine)?;
    sqlx::query(&format!(
        "UPDATE users SET consent = ?, consent_version = ?, consent_at = {NOW} WHERE id = ?"
    ))
    .bind(if body.accept { "accepted" } else { "declined" })
    .bind(CONSENT_VERSION)
    .bind(&user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    tracing::info!(user = %user, accepted = body.accept, "consent recorded");
    Ok(Json(me_json(&engine, &user).await?).into_response())
}

#[derive(Deserialize)]
struct NewsSeen {
    version: String,
}

/// The person closed a release's "what is new" note: not shown to them again.
async fn news_seen(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(NewsSeen { version }): Json<NewsSeen>,
) -> Result<StatusCode, ApiError> {
    let release = version.len() <= 20
        && version.split('.').count() == 3
        && version.split('.').all(|part| part.parse::<u32>().is_ok());
    if !release {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "not a release version",
        ));
    }
    sqlx::query("INSERT OR IGNORE INTO news_seen (user_id, version) VALUES (?, ?)")
        .bind(&user)
        .bind(&version)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes the account and, through the foreign keys, every chat, message,
/// trace, piece of feedback, session and count that belonged to it.
async fn delete_account(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, ApiError> {
    let settings = password_auth(&engine)?;
    // The rows cascade with the user; the bytes would otherwise wait for the next start's sweep.
    let files: Vec<String> = sqlx::query_scalar("SELECT id FROM files WHERE user_id = ?")
        .bind(&user)
        .fetch_all(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    if let Some(store) = &engine.files {
        for file in &files {
            store.remove(file).await?;
        }
    }
    engine.forget_ghosts(&user).await?;
    tracing::info!(user = %user, "account deleted");
    let cleared = set_cookie(settings, "", 0);
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cleared)]).into_response())
}

/// A real Argon2id hash of nothing anyone knows, verified against when the
/// username does not exist.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$ZGFuY2hvLWR1bW15LXNhbHQ$Ky3s0cQe6wuL2ZfLW0mG1mAXqO0GZp2Tjv0b0dQ0b3A";

async fn hash_password(password: String) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || {
        let mut salt = [0_u8; 16];
        getrandom::fill(&mut salt).expect("the OS provides randomness");
        let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow::anyhow!("salt: {e}"))?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|e| anyhow::anyhow!("hashing: {e}"))
    })
    .await?
}

async fn verify_password(password: String, stored: String) -> anyhow::Result<bool> {
    Ok(tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await?)
}

fn set_cookie(settings: &Password, value: &str, max_age: u32) -> HeaderValue {
    let mut cookie =
        format!("{SESSION_COOKIE}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax");
    if settings.secure_cookies() {
        cookie.push_str("; Secure");
    }
    if let Some(domain) = &settings.cookie_domain {
        cookie.push_str("; Domain=");
        cookie.push_str(domain);
    }
    HeaderValue::from_str(&cookie).expect("cookie values are base64url")
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
        .filter(|value| !value.is_empty())
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).expect("the OS provides randomness");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn hash(token: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(token.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_are_lowercased_and_restricted() {
        assert_eq!(normalise_username("  Pete.P ").unwrap(), "pete.p");
        assert!(normalise_username("ab").is_err());
        assert!(normalise_username("has space").is_err());
        assert!(normalise_username("дончо").is_err());
    }

    #[test]
    fn the_dummy_hash_parses() {
        assert!(PasswordHash::new(DUMMY_HASH).is_ok());
    }

    #[test]
    fn the_limiter_counts_per_client_and_resets() {
        let limiter = Limiter::default();
        let window = Duration::from_millis(50);
        assert!(limiter.allow("login", "a", 2, window));
        assert!(limiter.allow("login", "a", 2, window));
        assert!(!limiter.allow("login", "a", 2, window));
        assert!(limiter.allow("login", "b", 2, window));
        std::thread::sleep(window);
        assert!(limiter.allow("login", "a", 2, window));
    }

    #[test]
    fn reads_one_cookie_among_several() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; dancho_session=tok; b=2"),
        );
        assert_eq!(cookie(&headers, SESSION_COOKIE).as_deref(), Some("tok"));
        assert_eq!(cookie(&headers, "missing"), None);
    }
}

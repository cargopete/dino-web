//! A read-only, anonymised export of chats for QA audits.
//!
//! Who wrote a chat is replaced by a salted hash, and everything that could
//! name a person is left out or redacted. Only fields listed here are written.

use std::collections::HashMap;
use std::fmt::Write as _;

use axum::Json;
use axum::Router;
use axum::extract::FromRequestParts;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use sqlx::FromRow;

use crate::admin::Admin;
use crate::api::ApiError;
use crate::chat::Engine;

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
/// A page stops adding chats once its body would pass this; it never cuts one.
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// The bearer token and the salt, both from the environment.
#[derive(Default)]
pub struct Audit {
    pub token: Option<String>,
    pub salt: Option<String>,
}

pub fn routes() -> Router<Engine> {
    Router::new().route("/api/admin/audit/chats", get(chats))
}

/// The audit bearer token, or an admin session.
struct AuditAccess;

impl FromRequestParts<Engine> for AuditAccess {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, engine: &Engine) -> Result<Self, ApiError> {
        if let Some(sent) = bearer(&parts.headers) {
            // A bearer header is the token or nothing; it never falls back to a session.
            return match engine.audit.token.as_deref() {
                Some(token) if !token.is_empty() && equal(token.as_bytes(), sent.as_bytes()) => {
                    Ok(Self)
                }
                _ => Err(ApiError::unauthorized()),
            };
        }
        Admin::from_request_parts(parts, engine).await.map(|_| Self)
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = value.split_once(' ').unwrap_or((value, ""));
    scheme.eq_ignore_ascii_case("bearer").then_some(rest.trim())
}

/// Compared as digests, so neither the length nor the first difference shows.
fn equal(a: &[u8], b: &[u8]) -> bool {
    let (a, b) = (Sha256::digest(a), Sha256::digest(b));
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0u8; BLOCK];
    if key.len() > BLOCK {
        padded[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(padded.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(padded.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// The same `id` of the same `kind` always gets the same 16 hex digits for one salt.
fn pseudonym(salt: &str, kind: &str, id: &str) -> String {
    let mac = hmac_sha256(salt.as_bytes(), format!("{kind}:{id}").as_bytes());
    mac.iter().take(8).fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[derive(Deserialize)]
struct Params {
    limit: Option<usize>,
    cursor: Option<String>,
    since: Option<String>,
    format: Option<String>,
}

#[derive(FromRow)]
struct ChatRow {
    rowid: i64,
    id: String,
    user_id: String,
    agent_id: Option<String>,
    created_at: String,
}

#[derive(FromRow)]
struct MessageRow {
    id: String,
    role: String,
    content: String,
    created_at: String,
    model: Option<String>,
    truncated: bool,
    cost: Option<String>,
    rating: Option<i64>,
}

/// Chats are paged by `(created_at, rowid)`; the cursor holds only those two,
/// so it names no one.
fn encode_cursor(created_at: &str, rowid: i64) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{created_at}|{rowid}"))
}

fn decode_cursor(cursor: &str) -> Option<(String, i64)> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cursor)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (created_at, rowid) = text.rsplit_once('|')?;
    Some((created_at.to_owned(), rowid.parse().ok()?))
}

async fn chats(
    State(engine): State<Engine>,
    _: AuditAccess,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response, ApiError> {
    let Some(salt) = engine.audit.salt.as_deref().filter(|s| !s.is_empty()) else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "audit export not configured",
        ));
    };
    let bad = |message: &str| ApiError::new(StatusCode::BAD_REQUEST, message);
    let after = match params.cursor.as_deref() {
        Some(cursor) => Some(decode_cursor(cursor).ok_or_else(|| bad("invalid cursor"))?),
        None => None,
    };
    let since = match params.since.as_deref() {
        Some(since) => {
            let at: jiff::Timestamp = since.parse().map_err(|_| bad("since is not RFC 3339"))?;
            Some(at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        }
        None => None,
    };
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let ndjson = params.format.as_deref() == Some("ndjson")
        || headers
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("application/x-ndjson"));

    let (after_at, after_row) = after.unwrap_or_default();
    let rows: Vec<ChatRow> = sqlx::query_as(
        "SELECT rowid, id, user_id, agent_id, created_at FROM chats \
         WHERE (created_at > ?1 OR (created_at = ?1 AND rowid > ?2)) AND created_at >= ?3 \
         ORDER BY created_at, rowid LIMIT ?4",
    )
    .bind(after_at)
    .bind(after_row)
    .bind(since.unwrap_or_default())
    .bind(i64::try_from(limit + 1).unwrap_or(i64::MAX))
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;

    let fetched = rows.len();
    let mut page: Vec<Value> = Vec::new();
    let mut size = 0;
    let mut last = None;
    for row in rows.into_iter().take(limit) {
        let chat = chat_value(&engine, salt, &row).await?;
        size += chat.to_string().len() + 1;
        if size > MAX_PAGE_BYTES && !page.is_empty() {
            break;
        }
        last = Some(encode_cursor(&row.created_at, row.rowid));
        page.push(chat);
    }
    let next_cursor = if page.len() < fetched { last } else { None };

    let headers = [(header::CACHE_CONTROL, "no-store")];
    if ndjson {
        let mut body = String::new();
        for chat in &page {
            body.push_str(&chat.to_string());
            body.push('\n');
        }
        body.push_str(&json!({ "next_cursor": next_cursor }).to_string());
        body.push('\n');
        Ok((
            headers,
            [(header::CONTENT_TYPE, "application/x-ndjson")],
            body,
        )
            .into_response())
    } else {
        Ok((
            headers,
            Json(json!({ "chats": page, "next_cursor": next_cursor })),
        )
            .into_response())
    }
}

async fn chat_value(engine: &Engine, salt: &str, chat: &ChatRow) -> anyhow::Result<Value> {
    let rows: Vec<MessageRow> = sqlx::query_as(
        "SELECT m.id, m.role, m.content, m.created_at, m.model, m.truncated, m.cost, \
         f.rating FROM messages m LEFT JOIN feedback f ON f.message_id = m.id \
         WHERE m.chat_id = ? ORDER BY m.seq",
    )
    .bind(&chat.id)
    .fetch_all(&engine.pool)
    .await?;
    let traces: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT t.user_message_id, t.assistant_message_id, t.trace FROM traces t \
         JOIN messages m ON m.id = t.user_message_id WHERE m.chat_id = ?",
    )
    .bind(&chat.id)
    .fetch_all(&engine.pool)
    .await?;
    // A trace belongs on its reply, or on the question when the reply left nothing.
    let mut traces: HashMap<String, Value> = traces
        .into_iter()
        .filter_map(|(asked, answered, trace)| {
            Some((
                answered.unwrap_or(asked),
                serde_json::from_str(&trace).ok()?,
            ))
        })
        .collect();
    let count = rows.len();
    let messages: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let trace = traces.remove(&row.id);
            message_value(index, &row, trace.as_ref())
        })
        .collect();
    Ok(json!({
        "chat": pseudonym(salt, "chat", &chat.id),
        "user": pseudonym(salt, "user", &chat.user_id),
        // Agents are named by the people who make them, so only their hash is kept.
        "agent": chat.agent_id.as_deref().map(|id| pseudonym(salt, "agent", id)),
        "created_at": chat.created_at,
        "message_count": count,
        "messages": messages,
    }))
}

fn message_value(index: usize, row: &MessageRow, trace: Option<&Value>) -> Value {
    let cost = row
        .cost
        .as_deref()
        .and_then(|c| serde_json::from_str::<Value>(c).ok())
        .and_then(|c| c["usd"].as_f64())
        .or_else(|| trace.and_then(|t| t["cost"]["usd"].as_f64()));
    let mut message = json!({
        "index": index,
        "role": row.role,
        "content": redact(&row.content),
        "created_at": row.created_at,
        "model": row.model,
        "truncated": row.truncated,
        "feedback": row.rating.map(|r| if r > 0 { "up" } else { "down" }),
        "cost_usd": cost,
    });
    if let Some(trace) = trace {
        let usage = &trace["usage"];
        message["trace"] = json!({
            "requested_tier": trace["requested_tier"],
            "served_tier": trace["model"],
            "effective_effort": trace["effort"],
            "variant": trace["variant"],
            "routing_reason": trace["routing_reason"],
            "task": trace["task"],
            "duration_ms": trace["duration_ms"],
            "ending": trace["ending"],
            "error": trace["error"].as_str().map(redact),
            "starts_ms": trace["starts_ms"],
            "first_text_ms": trace["marks_ms"]["first_text"],
            "first_reasoning_ms": trace["marks_ms"]["first_reasoning"],
            "usage": {
                "input_tokens": usage["input_tokens"],
                "cached_input_tokens": usage["cached_input_tokens"],
                "output_tokens": usage["output_tokens"],
            },
            "version": trace["version"],
            "tools": trace["tools"].as_array().map(|tools| {
                tools.iter()
                    .map(|t| json!({ "name": t["name"], "duration_ms": t["duration_ms"] }))
                    .collect::<Vec<_>>()
            }),
        });
    }
    message
}

// Redaction is by shape and errs towards leaving prose alone.

/// The text with emails, phone numbers, tokens and IP addresses replaced by
/// `[email]`, `[phone]`, `[token]` and `[ip]`.
pub fn redact(text: &str) -> String {
    redact_phones(&redact_dotted_phones(&redact_secret_values(
        &redact_emails(&redact_words(text)),
    )))
}

fn redact_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous_bearer = false;
    let mut rest = text;
    while !rest.is_empty() {
        let space = rest.len() - rest.trim_start().len();
        out.push_str(&rest[..space]);
        rest = &rest[space..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..end];
        rest = &rest[end..];
        if word.is_empty() {
            continue;
        }
        let start = word.len() - word.trim_start_matches(is_wrapper).len();
        let core_end = word.trim_end_matches(is_wrapper).len().max(start);
        let core = &word[start..core_end];
        out.push_str(&word[..start]);
        if previous_bearer && core.len() >= 8 {
            out.push_str("[token]");
        } else {
            out.push_str(&redact_core(core));
        }
        out.push_str(&word[core_end..]);
        previous_bearer = core.eq_ignore_ascii_case("bearer");
    }
    out
}

/// Every email-shaped token, however it is wrapped: markdown, `mailto:`,
/// `key=value`, glued to punctuation or to another address.
fn redact_emails(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let local_char = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let domain_char = |c: char| c.is_alphanumeric() || ".-".contains(c);
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '@' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < chars.len() && domain_char(chars[end]) {
            end += 1;
        }
        while end > i + 1 && ".-".contains(chars[end - 1]) {
            end -= 1;
        }
        let domain: String = chars[i + 1..end].iter().collect();
        let mut start = out.len();
        while start > 0 && local_char(out[start - 1]) {
            start -= 1;
        }
        while start < out.len() && "._-".contains(out[start]) {
            start += 1;
        }
        if start < out.len() && is_email_domain(&domain) {
            out.truncate(start);
            out.extend("[email]".chars());
            i = end;
        } else {
            out.push('@');
            i += 1;
        }
    }
    out.into_iter().collect()
}

fn is_email_domain(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && labels
            .last()
            .is_some_and(|l| l.chars().count() >= 2 && l.chars().all(char::is_alphabetic))
}

/// The value after `password=`, `token:`, `api_key=` and the like. A value after
/// a colon and a space is taken only for passwords and secrets, so that prose
/// such as "token: a short word" is left alone.
fn redact_secret_values(text: &str) -> String {
    const KEYS: [&str; 10] = [
        "password",
        "passwd",
        "passphrase",
        "pwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "credential",
    ];
    const SPOKEN: [&str; 5] = ["password", "passwd", "passphrase", "pwd", "secret"];
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(char::to_ascii_lowercase).collect();
    let matches_at = |i: usize, key: &str| {
        key.chars()
            .enumerate()
            .all(|(k, c)| lower.get(i + k) == Some(&c))
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let hit = KEYS.iter().find(|k| matches_at(i, k));
        let Some(key) = hit else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let mut j = i + key.len();
        if matches!(chars.get(j), Some('"' | '\'')) {
            j += 1;
        }
        // Plural or compound key names: "passwords=", "api_key_id=" are not values.
        let Some(&sep) = chars.get(j) else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        if sep != '=' && sep != ':' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        j += 1;
        if matches!(chars.get(j), Some('"' | '\'')) {
            j += 1;
        }
        let spaced = sep == ':' && chars.get(j) == Some(&' ');
        if spaced {
            if !SPOKEN.contains(key) {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            while chars.get(j) == Some(&' ') {
                j += 1;
            }
        }
        let value_start = j;
        if chars[value_start..].starts_with(&['[', 't', 'o', 'k', 'e', 'n', ']']) {
            out.extend(chars[i..value_start + 7].iter());
            i = value_start + 7;
            continue;
        }
        while j < chars.len() && !chars[j].is_whitespace() && !"&;,\"'<>)]}".contains(chars[j]) {
            j += 1;
        }
        let value: String = chars[value_start..j].iter().collect();
        if value.is_empty() || value.starts_with("//") {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        out.extend(chars[i..value_start].iter());
        out.push_str("[token]");
        i = j;
    }
    out
}

fn is_wrapper(c: char) -> bool {
    "()[]{}<>\"'`,;:!?.".contains(c)
}

fn redact_core(core: &str) -> String {
    let bare = core.strip_prefix("mailto:").unwrap_or(core);
    if is_email(bare) {
        return "[email]".into();
    }
    if is_ipv4(core) || is_ipv6(core) {
        return "[ip]".into();
    }
    if let Some((scheme, after)) = core.split_once("://") {
        let (authority, tail) = after.split_once('/').map_or((after, ""), |(a, t)| (a, t));
        if let Some((_, host)) = authority.rsplit_once('@') {
            let tail = if tail.is_empty() {
                String::new()
            } else {
                format!("/{}", redact_pieces(tail))
            };
            return format!("{scheme}://[token]@{host}{tail}");
        }
    }
    redact_pieces(core)
}

/// Each piece between `=`, `&`, `?` and `;` is checked for being a token.
fn redact_pieces(core: &str) -> String {
    let mut out = String::new();
    let mut piece = String::new();
    for c in core.chars() {
        if "=&?;".contains(c) {
            out.push_str(&if is_token(&piece) {
                "[token]".into()
            } else {
                std::mem::take(&mut piece)
            });
            piece.clear();
            out.push(c);
        } else {
            piece.push(c);
        }
    }
    out.push_str(&if is_token(&piece) {
        "[token]".into()
    } else {
        piece
    });
    out
}

fn is_email(word: &str) -> bool {
    let Some((local, domain)) = word.split_once('@') else {
        return false;
    };
    let labels: Vec<&str> = domain.split('.').collect();
    !local.is_empty()
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c))
        && labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && labels
            .last()
            .is_some_and(|l| l.len() >= 2 && l.chars().all(|c| c.is_ascii_alphabetic()))
}

fn is_ipv4(word: &str) -> bool {
    // An optional `/24` or `:8080` after the address.
    let address = word.split(['/', ':']).next().unwrap_or_default();
    let parts: Vec<&str> = address.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            (1..=3).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
        && word[address.len()..]
            .chars()
            .all(|c| c.is_ascii_digit() || c == '/' || c == ':')
}

fn is_ipv6(word: &str) -> bool {
    let word = word.trim_matches(['[', ']']);
    let word = word.split('%').next().unwrap_or_default();
    let colons = word.matches(':').count();
    if colons < 2 || !word.bytes().any(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let compressed = word.contains("::");
    if !compressed && colons != 7 {
        return false;
    }
    if word.matches("::").count() > 1 || word.contains(":::") {
        return false;
    }
    let groups: Vec<&str> = word.split(':').collect();
    groups.len() <= 8 + usize::from(compressed)
        && groups
            .iter()
            .all(|g| g.len() <= 4 && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn is_token(piece: &str) -> bool {
    let tail = |prefix: &str, min: usize| {
        piece.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() >= min
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    };
    if tail("sk-", 16)
        || tail("sk_", 16)
        || tail("pk-", 16)
        || tail("rk-", 16)
        || tail("ghp_", 20)
        || tail("gho_", 20)
        || tail("ghu_", 20)
        || tail("ghs_", 20)
        || tail("github_pat_", 20)
        || tail("xoxb-", 10)
        || tail("xoxp-", 10)
        || tail("xoxa-", 10)
        || tail("xoxs-", 10)
        || tail("AIza", 30)
    {
        return true;
    }
    if piece.len() == 20
        && piece.starts_with("AKIA")
        && piece
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return true;
    }
    let b64url = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let parts: Vec<&str> = piece.split('.').collect();
    if piece.starts_with("eyJ") && parts.len() == 3 && parts.iter().all(|p| b64url(p)) {
        return true;
    }
    if piece.len() >= 32 && piece.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    piece.len() >= 32
        && piece
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/_=-".contains(&b))
        && piece.bytes().any(|b| b.is_ascii_uppercase())
        && piece.bytes().any(|b| b.is_ascii_lowercase())
        && piece.bytes().any(|b| b.is_ascii_digit())
}

/// A run of digits with spaces, hyphens or brackets between, of 9 to 15 digits,
/// that starts `+` or `0`, or is written with hyphens or brackets. A bare
/// number such as a price or a count is left alone.
fn redact_phones(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let in_run = |c: char| c.is_ascii_digit() || " +()-".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if !(chars[i].is_ascii_digit() || chars[i] == '+' || chars[i] == '(') {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut end = i;
        let prefixed = matches!(chars[i], '+' | '0');
        while end < chars.len()
            && (in_run(chars[end])
                || (prefixed
                    && chars[end] == '.'
                    && chars.get(end + 1).is_some_and(char::is_ascii_digit)))
        {
            end += 1;
        }
        // Back off to the last digit or closing bracket.
        let mut stop = end;
        while stop > i && !(chars[stop - 1].is_ascii_digit() || chars[stop - 1] == ')') {
            stop -= 1;
        }
        let run: String = chars[i..stop].iter().collect();
        let digits = run.chars().filter(char::is_ascii_digit).count();
        let before = i.checked_sub(1).map(|j| chars[j]);
        let after = chars.get(stop).copied();
        let after_next = chars.get(stop + 1).copied();
        // A leading `+` marks a number, so `tel:+359...` counts; `12:30:45` does not.
        let tel = out
            .get(out.len().saturating_sub(4)..)
            .is_some_and(|s| s.eq_ignore_ascii_case("tel:"));
        let blocked = if run.starts_with('+') || tel {
            "._,/#"
        } else {
            "._,/:#"
        };
        let clear_before = before.is_none_or(|c| !(c.is_alphanumeric() || blocked.contains(c)));
        let clear_after = after.is_none_or(|c| {
            let decimal = matches!(c, '.' | ',') && after_next.is_some_and(|n| n.is_ascii_digit());
            !(c.is_alphanumeric() || "_/:".contains(c) || decimal)
        });
        let shaped = (prefixed || tel || run.contains(['-', '('])) && run.matches('.').count() != 1;
        if (9..=15).contains(&digits) && clear_before && clear_after && shaped && !is_date(&run) {
            out.push_str("[phone]");
        } else {
            out.extend(&chars[i..stop]);
        }
        if stop == i {
            out.push(chars[i]);
        }
        i = stop.max(i + 1);
    }
    out
}

/// `555.123.4567`: three, three and four digits with dots, not part of a longer
/// dotted number such as an address or a version.
fn redact_dotted_phones(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let shape = [3, 3, 4];
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let mut at = i;
        let mut matched = true;
        for (k, len) in shape.iter().enumerate() {
            if k > 0 {
                if chars.get(at) != Some(&'.') {
                    matched = false;
                    break;
                }
                at += 1;
            }
            if !(0..*len).all(|d| chars.get(at + d).is_some_and(char::is_ascii_digit)) {
                matched = false;
                break;
            }
            at += len;
        }
        let before_ok =
            i == 0 || !(chars[i - 1].is_alphanumeric() || "._,/:#-".contains(chars[i - 1]));
        let after_ok = chars.get(at).is_none_or(|c| {
            let decimal =
                matches!(*c, '.' | ',') && chars.get(at + 1).is_some_and(char::is_ascii_digit);
            !(c.is_alphanumeric() || "_/:-".contains(*c) || decimal)
        });
        if matched && before_ok && after_ok {
            out.push_str("[phone]");
            i = at;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn is_date(run: &str) -> bool {
    let parts: Vec<&str> = run.split('-').collect();
    parts.len() >= 3
        && parts[0].len() == 4
        && parts[1].len() <= 2
        && parts[2].len() <= 2
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.len() <= 4)
        && run.chars().filter(char::is_ascii_digit).count() <= 12
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mac_matches_the_published_vector() {
        // RFC 4231, test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex = mac.iter().fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        });
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pseudonyms_are_stable_short_and_salted() {
        let a = pseudonym("salt-a", "user", "u1");
        assert_eq!(a, pseudonym("salt-a", "user", "u1"));
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, pseudonym("salt-b", "user", "u1"));
        assert_ne!(a, pseudonym("salt-a", "chat", "u1"));
    }

    #[test]
    fn pii_is_replaced() {
        for (raw, want) in [
            (
                "write to ana.k+x@mail.example.com now",
                "write to [email] now",
            ),
            ("(ana@example.org)", "([email])"),
            ("from 203.0.113.7 and 10.0.0.1:8080.", "from [ip] and [ip]."),
            ("peer 2001:db8::ff00:42:8329 up", "peer [ip] up"),
            ("call 0888 123 456 today", "call [phone] today"),
            ("call +359 88 123 4567.", "call [phone]."),
            ("call (555) 123-4567", "call [phone]"),
            (
                "Authorization: Bearer abcdEFGH12345678",
                "Authorization: Bearer [token]",
            ),
            ("key sk-abcdefghijklmnop1234", "key [token]"),
            (
                "?api_key=ghp_abcdefghijklmnopqrstu&x=1",
                "?api_key=[token]&x=1",
            ),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJl",
                "jwt [token]",
            ),
            (
                "sha 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                "sha [token]",
            ),
            (
                "https://bob:hunter2@host.example/x",
                "https://[token]@host.example/x",
            ),
        ] {
            assert_eq!(redact(raw), want, "{raw}");
        }
    }

    #[test]
    fn prose_code_and_numbers_are_left_alone() {
        for text in [
            "The price is $1,234,567.89 or 1500000000 units.",
            "Meet at 12:30:45 on 2024-01-15, or 15.01.2024 at 10:30.",
            "Pi is 3.14159 and e is 2.71828 and 1.41 1.73 2.23 3.31.",
            "Numbers: 100 200 300 400 and 5 - 3 = 2.",
            "Use std::collections::HashMap and Foo::bar, ping @everyone.",
            "version 1.2.3 of the 2.0 release; ratio 3:1; 192.168.1 is not an address",
            "let x = foo(1, 2, 3) + (4 * 5) - 6;",
            "A long_snake_case_identifier_that_is_quite_long_indeed is fine",
            "uuid 123e4567-e89b-12d3-a456-426614174000 stays",
            "Звъни ми утре, моля. Цената е 25 лв.",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn emails_are_found_in_every_surrounding_form() {
        for (raw, want) in [
            (
                "[ana@example.com](mailto:ana@example.com)",
                "[[email]](mailto:[email])",
            ),
            ("**ana@example.com**", "**[email]**"),
            (
                "_ana@example.com_ and ~ana@example.com~",
                "_[email]_ and ~[email]~",
            ),
            ("email=ana@example.com", "email=[email]"),
            ("contact:ana@example.com", "contact:[email]"),
            ("a@b.co;c@d.co", "[email];[email]"),
            ("a@b.co,c@d.co", "[email],[email]"),
            ("a@b.co/c@d.co", "[email]/[email]"),
            (
                "mailto:ana@example.com?subject=hi",
                "mailto:[email]?subject=hi",
            ),
            (
                "<a href=\"mailto:ana@example.com\">ana@example.com</a>",
                "<a href=\"mailto:[email]\">[email]</a>",
            ),
            ("Write to ana@example.com.", "Write to [email]."),
            (
                "(ana@example.com), then bob@mail.example.org!",
                "([email]), then [email]!",
            ),
            (
                "\"ana@example.com\" 'bob@example.com'",
                "\"[email]\" '[email]'",
            ),
            ("ana@example.com\nbob@example.com", "[email]\n[email]"),
            ("Ана.Иванова@example.bg ми писа", "[email] ми писа"),
            ("first.last+tag@sub.domain.example.co.uk|x", "[email]|x"),
            ("{\"email\":\"ana@example.com\"}", "{\"email\":\"[email]\"}"),
        ] {
            assert_eq!(redact(raw), want, "{raw}");
        }
    }

    #[test]
    fn secret_assignments_lose_their_value() {
        for (raw, want) in [
            (
                "token=0123456789abcdefghijklmnopqrstuvwxyz",
                "token=[token]",
            ),
            ("password: hunter2", "password: [token]"),
            ("Password=hunter2&user=x", "Password=[token]&user=x"),
            ("db_password=s3cret!", "db_password=[token]"),
            ("secret:abc123", "secret:[token]"),
            ("{\"api_key\":\"abc\"}", "{\"api_key\":\"[token]\"}"),
            ("api_key=abc123 next", "api_key=[token] next"),
        ] {
            assert_eq!(redact(raw), want, "{raw}");
        }
    }

    #[test]
    fn email_and_secret_rules_leave_prose_alone() {
        for text in [
            "ping @everyone and @here, not a@b or x@.com or @.org",
            "token: a short word, and the password is long enough",
            "Use user@host in ssh, or the passwords= option",
            "price 5@2 each; mail me @ noon",
            "the secret ingredient is love",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn phones_with_punctuation_and_local_prefixes() {
        for (raw, want) in [
            ("call 0888 123 456, please", "call [phone], please"),
            ("+359 88 123 4567,", "[phone],"),
            ("0888-123-456", "[phone]"),
            ("tel:0888123456", "tel:[phone]"),
            ("+359.88.123.4567", "[phone]"),
            ("555.123.4567,", "[phone],"),
            ("0.123456789", "0.123456789"),
        ] {
            assert_eq!(redact(raw), want, "{raw}");
        }
    }

    #[test]
    fn phones_in_common_formats() {
        for raw in [
            "+359888123456",
            "0888123456",
            "+1 (555) 123-4567",
            "555-123-4567",
            "00359 888 123 456",
            "+359-888-123-456",
            "tel:+359888123456",
            "+359 (0) 88 123 4567",
            "555.123.4567",
        ] {
            let got = redact(&format!("call {raw} now"));
            assert!(got.contains("[phone]"), "{raw} -> {got}");
            assert!(!got.chars().any(|c| c.is_ascii_digit()), "{raw} -> {got}");
        }
    }
}

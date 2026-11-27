//! Web Push: telling a person's browser that a research reply has finished,
//! even with the app closed. Messages are encrypted to the browser (RFC 8291)
//! and signed with a key the server makes once and keeps (RFC 8292), so no
//! push service account or configuration is needed.

use aes_gcm::Aes128Gcm;
use aes_gcm::KeyInit;
use aes_gcm::aead::Aead;
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use p256::PublicKey;
use p256::SecretKey;
use p256::ecdsa::Signature;
use p256::ecdsa::SigningKey;
use p256::ecdsa::signature::Signer;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;

type ApiResult<T> = Result<T, ApiError>;

/// Who a push service may contact about these messages.
const SUBJECT: &str = "https://dino-web.online";
const TTL_SECS: u32 = 24 * 60 * 60;

pub fn routes() -> Router<Engine> {
    Router::new().route("/api/push/key", get(public_key)).route(
        "/api/push/subscriptions",
        post(subscribe).delete(unsubscribe),
    )
}

async fn signing_key(pool: &SqlitePool) -> anyhow::Result<SigningKey> {
    let kept: Option<String> = sqlx::query_scalar("SELECT private_key FROM push_key WHERE id = 1")
        .fetch_optional(pool)
        .await?;
    if let Some(kept) = kept {
        return Ok(SigningKey::from_slice(&B64.decode(kept)?)?);
    }
    let mut bytes = [0u8; 32];
    loop {
        getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
        if SigningKey::from_slice(&bytes).is_ok() {
            break;
        }
    }
    // Two first uses at once keep whichever was written first.
    sqlx::query("INSERT OR IGNORE INTO push_key (id, private_key) VALUES (1, ?)")
        .bind(B64.encode(bytes))
        .execute(pool)
        .await?;
    Box::pin(signing_key(pool)).await
}

fn public_of(key: &SigningKey) -> Vec<u8> {
    key.verifying_key()
        .to_encoded_point(false)
        .as_bytes()
        .to_vec()
}

#[derive(Serialize)]
struct Key {
    key: String,
}

async fn public_key(
    State(engine): State<Engine>,
    CurrentUser(_): CurrentUser,
) -> ApiResult<Json<Key>> {
    let key = signing_key(&engine.accounts).await?;
    Ok(Json(Key {
        key: B64.encode(public_of(&key)),
    }))
}

#[derive(Deserialize)]
struct Keys {
    p256dh: String,
    auth: String,
}

#[derive(Deserialize)]
struct Subscription {
    endpoint: String,
    keys: Keys,
}

fn bad(message: &str) -> ApiError {
    ApiError::coded(StatusCode::BAD_REQUEST, "bad_subscription", message)
}

async fn subscribe(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Subscription>,
) -> ApiResult<StatusCode> {
    let endpoint = reqwest::Url::parse(&body.endpoint).map_err(|_| bad("not a link"))?;
    if endpoint.scheme() != "https" {
        return Err(bad("a push endpoint is https"));
    }
    let p256dh = B64
        .decode(body.keys.p256dh.trim_end_matches('='))
        .map_err(|_| bad("p256dh"))?;
    let auth = B64
        .decode(body.keys.auth.trim_end_matches('='))
        .map_err(|_| bad("auth"))?;
    if PublicKey::from_sec1_bytes(&p256dh).is_err() || auth.len() != 16 {
        return Err(bad("the browser's keys are not valid"));
    }
    sqlx::query(
        "INSERT INTO push_subscriptions (endpoint, user_id, p256dh, auth) VALUES (?, ?, ?, ?) \
         ON CONFLICT(endpoint) DO UPDATE SET user_id = excluded.user_id, \
         p256dh = excluded.p256dh, auth = excluded.auth",
    )
    .bind(endpoint.as_str())
    .bind(&user)
    .bind(B64.encode(&p256dh))
    .bind(B64.encode(&auth))
    .execute(&engine.accounts)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Endpoint {
    endpoint: String,
}

async fn unsubscribe(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<Endpoint>,
) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ? AND user_id = ?")
        .bind(&body.endpoint)
        .bind(&user)
        .execute(&engine.accounts)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The message body for one browser, as RFC 8291 lays it out.
fn encrypt(
    payload: &[u8],
    (ua_public, auth): (&[u8], &[u8]),
    (sender, salt): (&SecretKey, [u8; 16]),
) -> anyhow::Result<Vec<u8>> {
    use hkdf::Hkdf;
    use sha2_10::Sha256;

    let ua = PublicKey::from_sec1_bytes(ua_public)?;
    let as_public = sender.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(sender.to_nonzero_scalar(), ua.as_affine());
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(ua_public);
    info.extend_from_slice(as_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
        .expand(&info, &mut ikm)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let prk = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut plain = payload.to_vec();
    // The last and only record.
    plain.push(2);
    let sealed = Aes128Gcm::new_from_slice(&cek)?
        .encrypt(&nonce.into(), plain.as_slice())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut body = salt.to_vec();
    body.extend_from_slice(&4096u32.to_be_bytes());
    body.push(u8::try_from(as_public.as_bytes().len())?);
    body.extend_from_slice(as_public.as_bytes());
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// The VAPID header value for one push service.
fn vapid(key: &SigningKey, endpoint: &reqwest::Url, now: i64) -> String {
    let audience = endpoint.origin().ascii_serialization();
    let header = B64.encode(json!({ "typ": "JWT", "alg": "ES256" }).to_string());
    let claims = B64
        .encode(json!({ "aud": audience, "exp": now + 12 * 60 * 60, "sub": SUBJECT }).to_string());
    let signed = format!("{header}.{claims}");
    let signature: Signature = key.sign(signed.as_bytes());
    format!(
        "vapid t={signed}.{}, k={}",
        B64.encode(signature.to_bytes()),
        B64.encode(public_of(key))
    )
}

/// Sends `title` and `body` to every browser the person turned notices on in,
/// opening `url` when tapped. A browser that has gone is forgotten.
pub async fn notify(pool: &SqlitePool, user: &str, (title, body, url): (&str, &str, &str)) {
    if let Err(error) = notify_inner(pool, user, (title, body, url)).await {
        tracing::warn!(user = %user, "push failed: {error}");
    }
}

async fn notify_inner(
    pool: &SqlitePool,
    user: &str,
    (title, body, url): (&str, &str, &str),
) -> anyhow::Result<()> {
    let subscriptions: Vec<(String, String, String)> =
        sqlx::query_as("SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = ?")
            .bind(user)
            .fetch_all(pool)
            .await?;
    if subscriptions.is_empty() {
        return Ok(());
    }
    let key = signing_key(pool).await?;
    let payload = json!({ "title": title, "body": body, "url": url }).to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    for (endpoint, p256dh, auth) in subscriptions {
        let link = reqwest::Url::parse(&endpoint)?;
        let mut salt = [0u8; 16];
        let mut secret = [0u8; 32];
        getrandom::fill(&mut salt).map_err(|e| anyhow::anyhow!("{e}"))?;
        let sender = loop {
            getrandom::fill(&mut secret).map_err(|e| anyhow::anyhow!("{e}"))?;
            if let Ok(key) = SecretKey::from_slice(&secret) {
                break key;
            }
        };
        let sealed = encrypt(
            payload.as_bytes(),
            (&B64.decode(&p256dh)?, &B64.decode(&auth)?),
            (&sender, salt),
        )?;
        let sent = client
            .post(link.clone())
            .header("TTL", TTL_SECS.to_string())
            .header("Urgency", "normal")
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("Authorization", vapid(&key, &link, now))
            .body(sealed)
            .send()
            .await;
        match sent {
            Ok(res) if matches!(res.status().as_u16(), 404 | 410) => {
                sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ?")
                    .bind(&endpoint)
                    .execute(pool)
                    .await?;
            }
            Ok(res) if !res.status().is_success() => {
                tracing::warn!(status = %res.status(), "a push service refused a notice");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!("a push service could not be reached: {error}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> Vec<u8> {
        B64.decode(s).unwrap()
    }

    /// The worked example in RFC 8291, section 5.
    #[test]
    fn a_message_is_encrypted_as_rfc_8291_shows() {
        let ua_public = b64(
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        );
        let auth = b64("BTBZMqHH6r4Tts7J_aSIgg");
        let sender =
            SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let salt: [u8; 16] = b64("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let body = encrypt(
            b"When I grow up, I want to be a watermelon",
            (&ua_public, &auth),
            (&sender, salt),
        )
        .unwrap();
        assert_eq!(
            B64.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn the_vapid_header_carries_a_verifiable_token_for_the_push_origin() {
        use p256::ecdsa::VerifyingKey;
        use p256::ecdsa::signature::Verifier;

        let key = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let link = reqwest::Url::parse("https://fcm.googleapis.com/fcm/send/abc").unwrap();
        let header = vapid(&key, &link, 1_000);
        let token = header
            .strip_prefix("vapid t=")
            .unwrap()
            .split(", k=")
            .next()
            .unwrap();
        let (signed, signature) = token.rsplit_once('.').unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&b64(signed.split('.').nth(1).unwrap())).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["exp"], 1_000 + 12 * 60 * 60);
        let signature = Signature::from_slice(&b64(signature)).unwrap();
        VerifyingKey::from(&key)
            .verify(signed.as_bytes(), &signature)
            .unwrap();
    }
}

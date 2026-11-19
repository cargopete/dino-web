//! Project sources that are not uploads: a web page or online file, a Google
//! Doc, Sheet, Slides or Drive file shared by link, and a `YouTube` video's
//! captions. Each is fetched into a stored file, read by the same background
//! reader as an upload, and can be fetched again.

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use reqwest::Url;
use serde::Deserialize;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::projects::Role;
use crate::tools::fetch::Fetched;

type ApiResult<T> = Result<T, ApiError>;

/// Fetches a URL for a source. A test puts its own in place of the web.
pub type Fetch = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send>> + Send + Sync,
>;

#[must_use]
pub fn web() -> Fetch {
    Arc::new(|url: String| {
        Box::pin(async move {
            crate::tools::fetch::fetch_with(&url, "bg,en;q=0.8", crate::tools::fetch::Reach::SOURCE)
                .await
        })
    })
}

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects/{id}/sources", post(add))
        .route("/api/projects/{id}/files/{file}/refresh", post(refresh))
}

/// Where a link leads, and what to fetch for it.
#[derive(Debug, PartialEq, Eq)]
enum Origin {
    Page { fetch: String },
    Drive { fetch: String, what: &'static str },
    YouTube { video: String },
}

impl Origin {
    fn kind(&self) -> &'static str {
        match self {
            Self::Page { .. } => "url",
            Self::Drive { .. } => "drive",
            Self::YouTube { .. } => "youtube",
        }
    }
}

fn refused(message: impl Into<String>) -> ApiError {
    ApiError::coded(StatusCode::BAD_REQUEST, "bad_link", message)
}

/// Google's own links are turned into their download or export address; a
/// folder needs a signed-in Drive, which is not here yet.
fn classify(raw: &str) -> ApiResult<Origin> {
    let url = Url::parse(raw.trim()).map_err(|_| refused("that is not a web address"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(refused("only http and https links can be added"));
    }
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.");
    let host = host.strip_prefix("m.").unwrap_or(host);
    let segments: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    let query = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let video = match (host, segments.as_slice()) {
        ("youtu.be", [id, ..]) | ("youtube.com", ["shorts" | "live" | "embed", id, ..]) => {
            Some((*id).to_owned())
        }
        ("youtube.com" | "music.youtube.com", ["watch", ..]) => query("v"),
        _ => None,
    };
    if let Some(video) = video {
        let valid = video.len() == 11
            && video
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return Err(refused("that YouTube link names no video"));
        }
        return Ok(Origin::YouTube { video });
    }
    let drive = |fetch: String, what| Ok(Origin::Drive { fetch, what });
    match (host, segments.as_slice()) {
        ("docs.google.com", ["document", "d", id, ..]) => drive(
            format!("https://docs.google.com/document/d/{id}/export?format=docx"),
            "Google Doc",
        ),
        ("docs.google.com", ["spreadsheets", "d", id, ..]) => drive(
            format!("https://docs.google.com/spreadsheets/d/{id}/export?format=xlsx"),
            "Google Sheet",
        ),
        ("docs.google.com", ["presentation", "d", id, ..]) => drive(
            format!("https://docs.google.com/presentation/d/{id}/export/pptx"),
            "Google Slides",
        ),
        ("drive.google.com", ["drive", .., "folders", _] | ["folders", ..]) => Err(refused(
            "a Drive folder cannot be added yet; add its files one by one, each shared by link",
        )),
        ("drive.google.com", ["file", "d", id, ..]) => drive(
            format!("https://drive.google.com/uc?export=download&id={id}"),
            "Drive file",
        ),
        ("drive.google.com", ["open" | "uc", ..]) => match query("id") {
            Some(id) => drive(
                format!("https://drive.google.com/uc?export=download&id={id}"),
                "Drive file",
            ),
            None => Err(refused("that Drive link names no file")),
        },
        _ => Ok(Origin::Page {
            fetch: url.to_string(),
        }),
    }
}

/// What a source came back as, ready to be stored.
struct Got {
    /// Without its extension, which the type gives.
    name: String,
    media_type: String,
    bytes: Vec<u8>,
}

fn unreachable(message: impl Into<String>) -> ApiError {
    ApiError::coded(StatusCode::UNPROCESSABLE_ENTITY, "unreachable", message)
}

async fn obtain(engine: &Engine, link: &str, origin: &Origin) -> ApiResult<Got> {
    match origin {
        Origin::YouTube { video } => {
            let Some(transcripts) = &engine.transcripts else {
                return Err(ApiError::coded(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "not_supported",
                    "YouTube captions are not available here",
                ));
            };
            let transcript = transcripts.get(video).await.map_err(unreachable)?;
            let title = transcript
                .title
                .clone()
                .unwrap_or_else(|| format!("YouTube {video}"));
            Ok(Got {
                name: title.clone(),
                media_type: crate::projects::MARKDOWN.to_owned(),
                bytes: transcript.markdown(&title, link).into_bytes(),
            })
        }
        Origin::Page { fetch } | Origin::Drive { fetch, .. } => {
            let fetched = (engine.source_fetch)(fetch.clone())
                .await
                .map_err(unreachable)?;
            match (fetched, origin) {
                (Fetched::Page(_), Origin::Drive { .. }) => Err(unreachable(
                    "Google did not hand over the file; share it with anyone who has the link",
                )),
                (Fetched::Page(page), _) => {
                    let title = page
                        .title
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| link_name(link));
                    let mut text = format!("# {title}\n\n{link}\n\n");
                    text.push_str(page.text.trim());
                    Ok(Got {
                        name: title.clone(),
                        media_type: crate::projects::MARKDOWN.to_owned(),
                        bytes: text.into_bytes(),
                    })
                }
                (
                    Fetched::File {
                        bytes,
                        media_type,
                        filename,
                        url,
                    },
                    _,
                ) => {
                    let stem = filename
                        .as_deref()
                        .map(|name| name.rsplit_once('.').map_or(name, |(stem, _)| stem))
                        .map(str::to_owned)
                        .or_else(|| match origin {
                            Origin::Drive { what, .. } => Some((*what).to_owned()),
                            _ => None,
                        })
                        .unwrap_or_else(|| link_name(&url));
                    Ok(Got {
                        name: stem,
                        media_type: media_type.to_owned(),
                        bytes,
                    })
                }
            }
        }
    }
}

/// The last part of a link's path, or its host, as a name.
fn link_name(link: &str) -> String {
    let Ok(url) = Url::parse(link) else {
        return link.to_owned();
    };
    url.path_segments()
        .and_then(|mut segments| segments.rfind(|s| !s.is_empty()).map(str::to_owned))
        .map(|last| {
            last.rsplit_once('.')
                .map_or(last.clone(), |(stem, _)| stem.to_owned())
        })
        .filter(|last| !last.is_empty())
        .unwrap_or_else(|| url.host_str().unwrap_or("page").to_owned())
}

/// Keeps the bytes as this person's file, within their space.
async fn keep(engine: &Engine, user: &str, got: &Got) -> ApiResult<String> {
    let Some(files) = &engine.files else {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "documents are not available",
        ));
    };
    let size = i64::try_from(got.bytes.len()).unwrap_or(i64::MAX);
    if files.used_bytes(user).await?.saturating_add(size) > crate::images::MAX_ACCOUNT_BYTES {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "quota",
            "not enough space left in the account",
        ));
    }
    let saved = files
        .save(user, "upload", &got.media_type, &got.bytes, Some(&got.name))
        .await?;
    Ok(saved.id)
}

#[derive(Deserialize)]
struct NewSource {
    url: String,
}

async fn add(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewSource>,
) -> ApiResult<(StatusCode, Json<crate::projects::ProjectFile>)> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    let link = body.url.trim().to_owned();
    let origin = classify(&link)?;
    if crate::projects::has_origin(&engine.pool, &id, &link).await? {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "duplicate",
            "that link is already in the project",
        ));
    }
    let got = obtain(&engine, &link, &origin).await?;
    let upload = keep(&engine, &user, &got).await?;
    let file =
        crate::projects::add_fetched(&engine, &user, &id, &upload, origin.kind(), &link).await?;
    Ok((StatusCode::ACCEPTED, Json(file)))
}

/// Fetches the link again. Changed content replaces the file, keeping the
/// old one as a version; the same content only notes the time.
async fn refresh(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<crate::projects::ProjectFile>)> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    let Some((link, sha256)) = crate::projects::origin_of(&engine.pool, &id, &file).await? else {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_a_link",
            "only a file added from a link can be fetched again",
        ));
    };
    let origin = classify(&link)?;
    let got = obtain(&engine, &link, &origin).await?;
    let fresh = crate::projects::sha256_bytes(&got.bytes);
    if sha256.as_deref() == Some(fresh.as_str()) {
        let same = crate::projects::fetched_again(&engine, &id, &file).await?;
        return Ok((StatusCode::OK, Json(same)));
    }
    let upload = keep(&engine, &user, &got).await?;
    let replaced = crate::projects::refetched(&engine, &id, &file, &upload, &fresh).await?;
    Ok((StatusCode::ACCEPTED, Json(replaced)))
}

/// Runs the command that fetches a `YouTube` video's captions, given the
/// video id. It prints JSON: `{"title", "language", "lines": [{"start", "text"}]}`.
pub struct Transcripts {
    program: String,
    args: Vec<String>,
}

#[derive(Deserialize)]
pub struct Transcript {
    title: Option<String>,
    language: Option<String>,
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Line {
    start: f64,
    text: String,
}

const TRANSCRIPT_WAIT: Duration = Duration::from_secs(90);

impl Transcripts {
    pub fn parse(command: &str) -> Option<Self> {
        let mut parts = command.split_whitespace().map(str::to_owned);
        Some(Self {
            program: parts.next()?,
            args: parts.collect(),
        })
    }

    async fn get(&self, video: &str) -> Result<Transcript, String> {
        let run = tokio::process::Command::new(&self.program)
            .args(&self.args)
            .arg(video)
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(TRANSCRIPT_WAIT, run)
            .await
            .map_err(|_| "the captions took too long to fetch".to_owned())?
            .map_err(|error| format!("the captions could not be fetched: {error}"))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim().lines().last().unwrap_or("no reason given");
            return Err(format!("the video's captions could not be fetched: {said}"));
        }
        let transcript: Transcript = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("the captions came back garbled: {error}"))?;
        if transcript.lines.iter().all(|l| l.text.trim().is_empty()) {
            return Err("the video has no captions to read".into());
        }
        Ok(transcript)
    }
}

impl Transcript {
    /// The captions with a time at the start of each minute or so, so an
    /// answer can say where in the video it heard something.
    fn markdown(&self, title: &str, link: &str) -> String {
        let mut out = format!("# {title}\n\n{link}\n");
        if let Some(language) = &self.language {
            let _ = writeln!(out, "Captions: {language}");
        }
        let mut stamped = f64::NEG_INFINITY;
        let mut paragraph = String::new();
        for line in &self.lines {
            let text = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            if line.start - stamped >= 60.0 {
                if !paragraph.is_empty() {
                    out.push('\n');
                    out.push_str(paragraph.trim_end());
                    out.push('\n');
                    paragraph.clear();
                }
                stamped = line.start;
                let _ = write!(paragraph, "[{}] ", clock(line.start));
            }
            paragraph.push_str(&text);
            paragraph.push(' ');
        }
        if !paragraph.is_empty() {
            out.push('\n');
            out.push_str(paragraph.trim_end());
            out.push('\n');
        }
        out
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_told_apart() {
        let video = |id: &str| Origin::YouTube { video: id.into() };
        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42",
            "https://youtu.be/dQw4w9WgXcQ?si=x",
            "https://m.youtube.com/shorts/dQw4w9WgXcQ",
        ] {
            assert_eq!(classify(link).unwrap(), video("dQw4w9WgXcQ"), "{link}");
        }
        assert!(classify("https://youtube.com/watch?v=short").is_err());
        assert_eq!(
            classify("https://docs.google.com/document/d/abc_1/edit?usp=sharing").unwrap(),
            Origin::Drive {
                fetch: "https://docs.google.com/document/d/abc_1/export?format=docx".into(),
                what: "Google Doc",
            }
        );
        assert_eq!(
            classify("https://drive.google.com/file/d/XYZ/view?usp=drive_link").unwrap(),
            Origin::Drive {
                fetch: "https://drive.google.com/uc?export=download&id=XYZ".into(),
                what: "Drive file",
            }
        );
        assert!(classify("https://drive.google.com/drive/folders/F00").is_err());
        assert!(classify("ftp://example.com/a.pdf").is_err());
        assert_eq!(
            classify("https://example.com/course/syllabus").unwrap(),
            Origin::Page {
                fetch: "https://example.com/course/syllabus".into()
            }
        );
    }

    #[test]
    fn captions_carry_a_time_each_minute() {
        let transcript = Transcript {
            title: None,
            language: Some("bg".into()),
            lines: [
                (0.0, "Здравейте."),
                (30.0, "Днес: клетката."),
                (61.5, "Митохондрии."),
                (3700.0, "Край."),
            ]
            .into_iter()
            .map(|(start, text)| Line {
                start,
                text: text.into(),
            })
            .collect(),
        };
        let text = transcript.markdown("Урок", "https://youtu.be/x");
        assert!(text.contains("[0:00] Здравейте. Днес: клетката."), "{text}");
        assert!(text.contains("[1:01] Митохондрии."), "{text}");
        assert!(text.contains("[1:01:40] Край."), "{text}");
    }
}

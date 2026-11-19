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
use axum::routing::delete;
use axum::routing::post;
use reqwest::Url;
use serde::Deserialize;
use serde::Serialize;
use std::sync::atomic::Ordering;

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
        .route(
            "/api/projects/{id}/folders/{folder}/sync",
            post(sync_folder),
        )
        .route("/api/projects/{id}/folders/{folder}", delete(disconnect))
}

/// Where a link leads, and what to fetch for it.
#[derive(Debug, PartialEq, Eq)]
enum Origin {
    Page { fetch: String },
    Drive { fetch: String, what: &'static str },
    YouTube { video: String },
    Folder { folder: String },
}

impl Origin {
    fn kind(&self) -> &'static str {
        match self {
            Self::Page { .. } => "url",
            Self::Drive { .. } | Self::Folder { .. } => "drive",
            Self::YouTube { .. } => "youtube",
        }
    }
}

fn refused(message: impl Into<String>) -> ApiError {
    ApiError::coded(StatusCode::BAD_REQUEST, "bad_link", message)
}

/// Google's own links are turned into their download or export address.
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
        ("drive.google.com", ["drive", .., "folders", id] | ["folders", id, ..])
            if !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
        {
            Ok(Origin::Folder {
                folder: (*id).to_owned(),
            })
        }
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
        Origin::Folder { .. } => Err(refused("a folder is synced, not fetched")),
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

fn drive_link(id: &str) -> String {
    format!("https://drive.google.com/file/d/{id}/view")
}

/// A file of `reader`'s own Drive, read through their connected account.
async fn obtain_private(engine: &Engine, reader: &str, link: &str) -> ApiResult<Got> {
    let Some(google) = engine.google.as_deref() else {
        return Err(unreachable("Google Drive is no longer set up here"));
    };
    let id = link
        .strip_prefix("https://drive.google.com/file/d/")
        .and_then(|rest| rest.split('/').next())
        .ok_or_else(|| refused("that is not a Drive file"))?;
    let (name, bytes) = crate::google::download(google, &engine.pool, reader, id).await?;
    let Some(media_type) = crate::images::sniff_document(&bytes, &name) else {
        return Err(ApiError::coded(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_supported",
            "that kind of file cannot be read",
        ));
    };
    let stem = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem);
    Ok(Got {
        name: stem.to_owned(),
        media_type: media_type.to_owned(),
        bytes,
    })
}

async fn add_private(
    engine: &Engine,
    user: &str,
    project: &str,
    id: &str,
) -> ApiResult<crate::projects::ProjectFile> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(refused("that is not a Drive file"));
    }
    let link = drive_link(id);
    if crate::projects::has_origin(&engine.pool, project, &link).await? {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "duplicate",
            "that file is already in the project",
        ));
    }
    let got = obtain_private(engine, user, &link).await?;
    let upload = keep(engine, user, &got).await?;
    let file = crate::projects::add_fetched(engine, user, project, &upload, "drive", &link).await?;
    sqlx::query("UPDATE project_files SET drive_user = ? WHERE project_id = ? AND file_id = ?")
        .bind(user)
        .bind(project)
        .bind(file.id())
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(file)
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
    #[serde(default)]
    url: String,
    /// A file picked from the person's own Drive, by its id.
    drive: Option<String>,
}

async fn add(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewSource>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    if let Some(drive) = body.drive.as_deref() {
        let file = add_private(&engine, &user, &id, drive).await?;
        return Ok((
            StatusCode::ACCEPTED,
            Json(serde_json::to_value(file).unwrap_or_default()),
        ));
    }
    let link = body.url.trim().to_owned();
    let origin = classify(&link)?;
    if let Origin::Folder { folder } = &origin {
        let added = add_folder(&engine, &user, &id, &link, folder).await?;
        return Ok((
            StatusCode::ACCEPTED,
            Json(serde_json::to_value(added).unwrap_or_default()),
        ));
    }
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
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::to_value(file).unwrap_or_default()),
    ))
}

async fn refresh(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<crate::projects::ProjectFile>)> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    let (status, file) = refetch(&engine, &user, &id, &file).await?;
    Ok((status, Json(file)))
}

/// Fetches the link again. Changed content replaces the file, keeping the
/// old one as a version; the same content only notes the time. A failure is
/// kept on the file, which keeps its last good copy.
async fn refetch(
    engine: &Engine,
    user: &str,
    project: &str,
    file: &str,
) -> ApiResult<(StatusCode, crate::projects::ProjectFile)> {
    let Some((link, sha256)) = crate::projects::origin_of(&engine.pool, project, file).await?
    else {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_a_link",
            "only a file added from a link can be fetched again",
        ));
    };
    let reader: Option<String> = sqlx::query_scalar(
        "SELECT drive_user FROM project_files WHERE project_id = ? AND file_id = ?",
    )
    .bind(project)
    .bind(file)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?
    .flatten();
    let fetched = async {
        let got = match &reader {
            Some(reader) => obtain_private(engine, reader, &link).await?,
            None => obtain(engine, &link, &classify(&link)?).await?,
        };
        let fresh = crate::projects::sha256_bytes(&got.bytes);
        if sha256.as_deref() == Some(fresh.as_str()) {
            let same = crate::projects::fetched_again(engine, project, file).await?;
            return Ok((StatusCode::OK, same));
        }
        let upload = keep(engine, user, &got).await?;
        let replaced = crate::projects::refetched(engine, project, file, &upload, &fresh).await?;
        Ok::<_, ApiError>((StatusCode::ACCEPTED, replaced))
    }
    .await;
    if let Err(error) = &fetched {
        note_failure(&engine.pool, project, file, error.message()).await;
    }
    fetched
}

async fn note_failure(pool: &sqlx::SqlitePool, project: &str, file: &str, why: &str) {
    let why: String = why.chars().take(300).collect();
    let _ =
        sqlx::query("UPDATE project_files SET sync_error = ? WHERE project_id = ? AND file_id = ?")
            .bind(why)
            .bind(project)
            .bind(file)
            .execute(pool)
            .await;
}

/// A shared Drive folder of a project, as the page lists it.
#[derive(Serialize, sqlx::FromRow)]
pub struct Folder {
    id: String,
    url: String,
    name: String,
    synced_at: Option<String>,
    sync_error: Option<String>,
    #[sqlx(skip)]
    syncing: bool,
}

const FOLDER_COLUMNS: &str = "folder_id AS id, url, name, synced_at, sync_error";

fn sync_key(project: &str, folder: &str) -> String {
    format!("{project}/{folder}")
}

fn syncing(engine: &Engine, project: &str, folder: &str) -> bool {
    engine
        .folder_syncs
        .lock()
        .expect("folder syncs")
        .contains(&sync_key(project, folder))
}

pub async fn folders(engine: &Engine, project: &str) -> anyhow::Result<Vec<Folder>> {
    let mut found: Vec<Folder> = sqlx::query_as(&format!(
        "SELECT {FOLDER_COLUMNS} FROM project_folders WHERE project_id = ? ORDER BY added_at"
    ))
    .bind(project)
    .fetch_all(&engine.pool)
    .await?;
    for folder in &mut found {
        folder.syncing = syncing(engine, project, &folder.id);
    }
    Ok(found)
}

async fn folder(engine: &Engine, project: &str, id: &str) -> ApiResult<Folder> {
    let found: Option<Folder> = sqlx::query_as(&format!(
        "SELECT {FOLDER_COLUMNS} FROM project_folders WHERE project_id = ? AND folder_id = ?"
    ))
    .bind(project)
    .bind(id)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let mut found = found
        .ok_or_else(|| ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such folder"))?;
    found.syncing = syncing(engine, project, id);
    Ok(found)
}

/// Lists the folder before keeping it, so a private or mistyped one is
/// refused at once; its files are then fetched in the background.
async fn add_folder(
    engine: &Engine,
    user: &str,
    project: &str,
    link: &str,
    id: &str,
) -> ApiResult<Folder> {
    let listing = list_folder(engine, id).await.map_err(unreachable)?;
    let added = sqlx::query(
        "INSERT INTO project_folders (project_id, folder_id, url, name, user_id) \
         VALUES (?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(project)
    .bind(id)
    .bind(link)
    .bind(&listing.name)
    .bind(user)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if added.rows_affected() == 0 {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "duplicate",
            "that folder is already in the project",
        ));
    }
    claim(engine, project, id);
    let shown = folder(engine, project, id).await?;
    let (engine, project, id) = (engine.clone(), project.to_owned(), id.to_owned());
    tokio::spawn(async move { sync_claimed(&engine, &project, &id, Some(listing)).await });
    Ok(shown)
}

async fn sync_folder(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, folder_id)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<Folder>)> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    folder(&engine, &id, &folder_id).await?;
    if claim(&engine, &id, &folder_id) {
        let (engine, id, folder_id) = (engine.clone(), id.clone(), folder_id.clone());
        tokio::spawn(async move { sync_claimed(&engine, &id, &folder_id, None).await });
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(folder(&engine, &id, &folder_id).await?),
    ))
}

#[derive(Deserialize)]
struct Disconnect {
    /// Keep the synced copies as ordinary files, or remove them with it.
    #[serde(default)]
    keep: bool,
}

async fn disconnect(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, folder_id)): Path<(String, String)>,
    axum::extract::Query(how): axum::extract::Query<Disconnect>,
) -> ApiResult<StatusCode> {
    crate::projects::allowed(&engine, &user, &id, Role::Editor).await?;
    let gone = sqlx::query("DELETE FROM project_folders WHERE project_id = ? AND folder_id = ?")
        .bind(&id)
        .bind(&folder_id)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    if gone.rows_affected() == 0 {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such folder",
        ));
    }
    if how.keep {
        sqlx::query(
            "UPDATE project_files SET folder_id = NULL, remote_modified = NULL, origin = NULL, \
             origin_url = NULL, fetched_at = NULL, sync_error = NULL \
             WHERE project_id = ? AND folder_id = ?",
        )
        .bind(&id)
        .bind(&folder_id)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    } else {
        let synced: Vec<String> = sqlx::query_scalar(
            "SELECT file_id FROM project_files WHERE project_id = ? AND folder_id = ?",
        )
        .bind(&id)
        .bind(&folder_id)
        .fetch_all(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
        crate::projects::remove_files(&engine, &id, &synced).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Marks the folder as syncing unless it already is, so two syncs never
/// fetch the same files at once. Held in memory, so a restart leaves none stuck.
fn claim(engine: &Engine, project: &str, folder: &str) -> bool {
    engine
        .folder_syncs
        .lock()
        .expect("folder syncs")
        .insert(sync_key(project, folder))
}

async fn sync_claimed(engine: &Engine, project: &str, folder: &str, listing: Option<Listing>) {
    let outcome = sync(engine, project, folder, listing).await;
    let error = match outcome {
        Ok(failures) if failures.is_empty() => None,
        Ok(failures) => Some(format!(
            "{} could not be fetched: {}",
            if failures.len() == 1 {
                "1 file"
            } else {
                "some files"
            },
            failures.join("; ")
        )),
        Err(error) => Some(error),
    };
    let error = error.map(|e| e.chars().take(500).collect::<String>());
    let _ = sqlx::query(
        "UPDATE project_folders SET sync_error = ?, \
         synced_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE project_id = ? AND folder_id = ?",
    )
    .bind(error)
    .bind(project)
    .bind(folder)
    .execute(&engine.pool)
    .await;
    engine
        .folder_syncs
        .lock()
        .expect("folder syncs")
        .remove(&sync_key(project, folder));
}

/// Adds the folder's new files, fetches those whose modified time changed,
/// and marks the ones no longer in it. Returns what could not be fetched.
async fn sync(
    engine: &Engine,
    project: &str,
    folder: &str,
    listing: Option<Listing>,
) -> Result<Vec<String>, String> {
    let listing = match listing {
        Some(listing) => listing,
        None => list_folder(engine, folder).await?,
    };
    let user: Option<String> = sqlx::query_scalar(
        "SELECT user_id FROM project_folders WHERE project_id = ? AND folder_id = ?",
    )
    .bind(project)
    .bind(folder)
    .fetch_optional(&engine.pool)
    .await
    .map_err(|e| e.to_string())?;
    let Some(user) = user else {
        return Ok(Vec::new());
    };
    let held: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT file_id, origin_url, remote_modified FROM project_files \
         WHERE project_id = ? AND folder_id = ?",
    )
    .bind(project)
    .bind(folder)
    .fetch_all(&engine.pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut failures = Vec::new();
    for entry in &listing.files {
        let known = held.iter().find(|(_, link, _)| *link == entry.link);
        let outcome = match known {
            Some((_, _, modified)) if modified.as_deref() == Some(entry.modified.as_str()) => {
                continue;
            }
            Some((file, _, _)) => refetch(engine, &user, project, file)
                .await
                .map(|(_, file)| file),
            None => add_entry(engine, &user, project, entry).await,
        };
        match outcome {
            Ok(file) => {
                let _ = sqlx::query(
                    "UPDATE project_files SET folder_id = ?, remote_modified = ? \
                     WHERE project_id = ? AND file_id = ?",
                )
                .bind(folder)
                .bind(&entry.modified)
                .bind(project)
                .bind(file.id())
                .execute(&engine.pool)
                .await;
            }
            Err(error) => failures.push(format!("{}: {}", entry.name, error.message())),
        }
    }
    for (file, link, _) in &held {
        if !listing.files.iter().any(|e| e.link == *link) {
            note_failure(&engine.pool, project, file, "no longer in the Drive folder").await;
        }
    }
    Ok(failures)
}

async fn add_entry(
    engine: &Engine,
    user: &str,
    project: &str,
    entry: &Entry,
) -> ApiResult<crate::projects::ProjectFile> {
    // Added by its own link before; the folder takes it over.
    let alone: Option<String> = sqlx::query_scalar(
        "SELECT file_id FROM project_files WHERE project_id = ? AND origin_url = ?",
    )
    .bind(project)
    .bind(&entry.link)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if let Some(file) = alone {
        return refetch(engine, user, project, &file).await.map(|(_, f)| f);
    }
    let origin = classify(&entry.link)?;
    let mut got = obtain(engine, &entry.link, &origin).await?;
    if !entry.name.is_empty() {
        got.name = match entry.name.rsplit_once('.') {
            Some((stem, ext))
                if ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
            {
                stem.to_owned()
            }
            _ => entry.name.clone(),
        };
    }
    let upload = keep(engine, user, &got).await?;
    crate::projects::add_fetched(engine, user, project, &upload, "drive", &entry.link).await
}

/// Lists a folder shared by link, as the page Google embeds in sites shows it.
pub type FolderView = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>> + Send + Sync,
>;

#[must_use]
pub fn drive_folders() -> FolderView {
    Arc::new(|folder: String| {
        Box::pin(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .user_agent("Mozilla/5.0 (compatible; dancho-web)")
                .build()
                .map_err(|e| e.to_string())?;
            let response = client
                .get(format!(
                    "https://drive.google.com/embeddedfolderview?id={folder}"
                ))
                .send()
                .await
                .map_err(|_| "Google Drive could not be reached".to_owned())?;
            if !response.status().is_success() {
                return Err(
                    "Google did not show the folder; share it with anyone who has the link".into(),
                );
            }
            response.text().await.map_err(|e| e.to_string())
        })
    })
}

/// A folder's files, subfolders' included, up to this many.
const MAX_FOLDER_FILES: usize = 100;
const MAX_FOLDER_DEPTH: usize = 3;

struct Listing {
    name: String,
    files: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    link: String,
    name: String,
    modified: String,
}

async fn list_folder(engine: &Engine, folder: &str) -> Result<Listing, String> {
    let mut name = None;
    let mut files = Vec::new();
    let mut seen = vec![folder.to_owned()];
    let mut waiting = vec![(folder.to_owned(), 0)];
    while let Some((id, depth)) = waiting.pop() {
        let page = (engine.folder_view)(id.clone()).await?;
        let (title, entries) = parse_folder(&page);
        if name.is_none() {
            if !page.contains("flip-entries") {
                return Err(
                    "Google did not show the folder; share it with anyone who has the link".into(),
                );
            }
            name = Some(title.unwrap_or_else(|| "Drive folder".to_owned()));
        }
        for entry in entries {
            match entry {
                Listed::Folder(sub) if depth + 1 < MAX_FOLDER_DEPTH && !seen.contains(&sub) => {
                    seen.push(sub.clone());
                    waiting.push((sub, depth + 1));
                }
                Listed::File(entry) if files.len() < MAX_FOLDER_FILES => files.push(entry),
                Listed::Folder(_) | Listed::File(_) => {}
            }
        }
    }
    Ok(Listing {
        name: name.unwrap_or_default(),
        files,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Listed {
    File(Entry),
    Folder(String),
}

/// The entries of an embedded folder view: each is a `flip-entry` holding a
/// link, a title and the date or time it was last modified.
fn parse_folder(page: &str) -> (Option<String>, Vec<Listed>) {
    let between = |text: &str, start: &str, end: &str| -> Option<String> {
        let from = text.find(start)? + start.len();
        let to = text[from..].find(end)? + from;
        Some(unescape(&text[from..to]))
    };
    let title = between(page, "<title>", "</title>").filter(|t| !t.trim().is_empty());
    let mut entries = Vec::new();
    for chunk in page.split("class=\"flip-entry\"").skip(1) {
        let Some(href) = between(chunk, "<a href=\"", "\"") else {
            continue;
        };
        let name = between(chunk, "class=\"flip-entry-title\">", "<").unwrap_or_default();
        let modified =
            between(chunk, "class=\"flip-entry-last-modified\"><div>", "<").unwrap_or_default();
        let Ok(url) = Url::parse(&href) else {
            continue;
        };
        let segments: Vec<&str> = url
            .path_segments()
            .map(Iterator::collect)
            .unwrap_or_default();
        if let Some(i) = segments.iter().position(|s| *s == "folders")
            && let Some(id) = segments.get(i + 1)
        {
            entries.push(Listed::Folder((*id).to_owned()));
            continue;
        }
        // The link without its tracking query, so the same file is always the same link.
        let mut link = url.clone();
        link.set_query(None);
        entries.push(Listed::File(Entry {
            link: link.to_string(),
            name: name.trim().to_owned(),
            modified: modified.trim().to_owned(),
        }));
    }
    (title, entries)
}

fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// How long a link source goes before it is fetched again by itself.
const REFRESH_AFTER_DAYS: i64 = 7;
/// Sources looked at in one pass; the rest wait for the next.
const SWEEP_BATCH: i64 = 20;

/// Starts the weekly refresh of link sources and Drive folders, once per engine.
pub fn start(engine: &Engine) {
    if engine.files.is_none() || engine.refresh_started.swap(true, Ordering::AcqRel) {
        return;
    }
    let engine = engine.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            if let Err(error) = sweep(&engine, REFRESH_AFTER_DAYS).await {
                tracing::warn!("refreshing project sources failed: {error:#}");
            }
        }
    });
}

/// Fetches again the link sources and folders last fetched at least `days` ago.
pub async fn sweep(engine: &Engine, days: i64) -> anyhow::Result<()> {
    let since = format!("-{days} days");
    let due: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, folder_id FROM project_folders \
         WHERE (synced_at IS NULL OR synced_at <= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?)) \
         ORDER BY synced_at LIMIT ?",
    )
    .bind(&since)
    .bind(SWEEP_BATCH)
    .fetch_all(&engine.pool)
    .await?;
    for (project, folder) in due {
        if claim(engine, &project, &folder) {
            sync_claimed(engine, &project, &folder, None).await;
        }
    }
    let due: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT pf.project_id, pf.file_id, f.user_id FROM project_files pf \
         JOIN files f ON f.id = pf.file_id \
         WHERE pf.origin IS NOT NULL AND pf.folder_id IS NULL \
         AND pf.status IN ('ready', 'failed') \
         AND (pf.fetched_at IS NULL OR pf.fetched_at <= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?)) \
         ORDER BY pf.fetched_at LIMIT ?",
    )
    .bind(&since)
    .bind(SWEEP_BATCH)
    .fetch_all(&engine.pool)
    .await?;
    for (project, file, user) in due {
        if let Err(error) = refetch(engine, &user, &project, &file).await {
            tracing::info!(
                project,
                file,
                "a link source could not be fetched again: {}",
                error.message()
            );
            // Not tried again for another week, so a dead link is not fetched every hour.
            let _ = sqlx::query(
                "UPDATE project_files SET fetched_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
                 WHERE project_id = ? AND file_id = ?",
            )
            .bind(&project)
            .bind(&file)
            .execute(&engine.pool)
            .await;
        }
    }
    Ok(())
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
        out.push_str(&crate::recording::stamped(
            self.lines.iter().map(|l| (l.start, l.text.as_str())),
        ));
        out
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
        assert_eq!(
            classify("https://drive.google.com/drive/u/0/folders/F00?usp=sharing").unwrap(),
            Origin::Folder {
                folder: "F00".into()
            }
        );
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

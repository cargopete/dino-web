//! Projects: chats that share instructions and files. See RFC-0005.

use std::collections::HashMap;
use std::fmt::Write as _;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::patch;
use axum::routing::post;
use axum::routing::put;
use serde::Deserialize;
use serde::Serialize;
use sqlx::FromRow;
use sqlx::SqlitePool;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::db;

pub const SEARCH: &str = "search_project";
pub const READ: &str = "read_project_file";
/// Notes on every section of one file, for a summary or any task that has to
/// see more than a few parts.
pub const COVER: &str = "cover_project_file";
/// What one read of a file returns: enough to write from, short of the whole book.
pub const PART_CHARS: usize = 12_000;
/// Up to this much text in all, the files go into the system prompt whole.
pub const WHOLE_CHARS: i64 = 80_000;
/// Enough files for a course.
pub const MAX_FILES: i64 = 200;
/// About five textbooks. A 900-page book is under 2M characters.
pub const MAX_PROJECT_CHARS: i64 = 10_000_000;
const MAX_INSTRUCTIONS_CHARS: usize = 4_000;
const MAX_NAME_CHARS: usize = 80;
const PASSAGE_CHARS: usize = 1_500;
const MAX_DESCRIPTION_CHARS: usize = 300;
/// Earlier versions kept per file. Older ones are deleted with their bytes.
const MAX_VERSIONS: i64 = 5;

type ApiResult<T> = Result<T, ApiError>;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects", get(list).post(create))
        .route("/api/projects/{id}", get(show).patch(update).delete(remove))
        .route("/api/projects/{id}/files", post(add_file))
        .route("/api/projects/{id}/answers", post(save_answer))
        .route(
            "/api/projects/{id}/files/{file}",
            put(replace_file).patch(change_file).delete(remove_file),
        )
        .route("/api/projects/{id}/files/{file}/preview", get(preview))
        .route(
            "/api/projects/{id}/files/{file}/restore",
            post(restore_file),
        )
        .route("/api/projects/{id}/files/{file}/retry", post(retry_file))
        .route("/api/projects/{id}/files/{file}/text", get(cited_text))
        .route("/api/projects/{id}/members", post(add_member))
        .route(
            "/api/projects/{id}/members/{member}",
            patch(change_member).delete(remove_member),
        )
}

/// What a person may do in a project. The order is the order of rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Reads the files and instructions and starts their own chats.
    Viewer,
    /// Also changes the instructions and the files.
    Editor,
    /// Also renames, deletes and shares the project.
    Owner,
}

impl Role {
    fn parse(role: &str) -> Option<Self> {
        match role {
            "owner" => Some(Self::Owner),
            "editor" => Some(Self::Editor),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Serialize, FromRow)]
struct Summary {
    id: String,
    name: String,
    updated_at: String,
    role: String,
    /// The owner's name, on a project shared with this person.
    shared_by: Option<String>,
}

#[derive(Serialize)]
struct Project {
    id: String,
    name: String,
    updated_at: String,
    instructions: String,
    files: Vec<ProjectFile>,
    mode: &'static str,
    limits: Limits,
    used: Used,
    role: Role,
    owner: Member,
    members: Vec<Member>,
}

#[derive(Serialize, FromRow)]
struct Member {
    id: String,
    name: String,
    role: String,
}

#[derive(Serialize)]
struct Limits {
    files: i64,
    chars: i64,
}

#[derive(Serialize)]
struct Used {
    files: i64,
    chars: i64,
}

#[derive(Serialize)]
struct ProjectFile {
    id: String,
    url: String,
    name: String,
    media_type: String,
    chars: i64,
    status: String,
    progress: i64,
    /// Pages, slides or sheets, once the reader knows how many there are.
    pages: Option<i64>,
    read_pages: i64,
    empty_pages: i64,
    ocr_pages: i64,
    error: Option<String>,
    error_code: Option<String>,
    description: String,
    /// Off, the file is kept but never given to the model or searched.
    enabled: bool,
    /// Earlier uploads this one replaced, newest first.
    versions: Vec<Version>,
}

#[derive(Serialize, FromRow)]
struct Version {
    #[sqlx(rename = "file_id")]
    id: String,
    name: String,
    replaced_at: String,
}

fn limits() -> Limits {
    Limits {
        files: MAX_FILES,
        chars: MAX_PROJECT_CHARS,
    }
}

fn not_found() -> ApiError {
    ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such project")
}

fn too_long(message: impl Into<String>) -> ApiError {
    ApiError::coded(StatusCode::BAD_REQUEST, "too_long", message)
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("a name is 1 to {MAX_NAME_CHARS} characters"),
        ));
    }
    Ok(name)
}

/// This person's role in the project, `None` if they have none or there is
/// no such project. Every project route goes through it.
pub async fn role(pool: &SqlitePool, user: &str, project: &str) -> anyhow::Result<Option<Role>> {
    let found: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN p.user_id = ? THEN 'owner' ELSE m.role END FROM projects p \
         LEFT JOIN project_members m ON m.project_id = p.id AND m.user_id = ? \
         WHERE p.id = ? AND (p.user_id = ? OR m.user_id IS NOT NULL)",
    )
    .bind(user)
    .bind(user)
    .bind(project)
    .bind(user)
    .fetch_optional(pool)
    .await?;
    Ok(found.as_deref().and_then(Role::parse))
}

/// The person's role if it is at least `needed`. A project they cannot see
/// at all is not found, so its id says nothing.
async fn allowed(engine: &Engine, user: &str, project: &str, needed: Role) -> ApiResult<Role> {
    match role(&engine.pool, user, project).await? {
        None => Err(not_found()),
        Some(role) if role < needed => Err(ApiError::coded(
            StatusCode::FORBIDDEN,
            "forbidden",
            match needed {
                Role::Owner => "only the project's owner can do that",
                _ => "this project is shared with you to read only",
            },
        )),
        Some(role) => Ok(role),
    }
}

/// Whether this person may download a file through a project they are in.
pub async fn shares_file(pool: &SqlitePool, user: &str, file: &str) -> anyhow::Result<bool> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM projects p \
         LEFT JOIN project_members m ON m.project_id = p.id AND m.user_id = ? \
         WHERE (p.user_id = ? OR m.user_id IS NOT NULL) AND ( \
           EXISTS (SELECT 1 FROM project_files pf WHERE pf.project_id = p.id AND pf.file_id = ?) \
           OR EXISTS (SELECT 1 FROM project_file_versions v WHERE v.project_id = p.id AND v.file_id = ?)) \
         LIMIT 1",
    )
    .bind(user)
    .bind(user)
    .bind(file)
    .bind(file)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

async fn list(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<Summary>>> {
    let projects = sqlx::query_as(
        "SELECT p.id, p.name, p.updated_at, \
         CASE WHEN p.user_id = ? THEN 'owner' ELSE m.role END AS role, \
         CASE WHEN p.user_id = ? THEN NULL ELSE coalesce(u.username, u.name) END AS shared_by \
         FROM projects p JOIN users u ON u.id = p.user_id \
         LEFT JOIN project_members m ON m.project_id = p.id AND m.user_id = ? \
         WHERE p.user_id = ? OR m.user_id IS NOT NULL ORDER BY p.updated_at DESC",
    )
    .bind(&user)
    .bind(&user)
    .bind(&user)
    .bind(&user)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(projects))
}

#[derive(Deserialize)]
struct NewProject {
    name: String,
}

async fn create(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewProject>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let name = clean_name(&body.name)?;
    let id = db::new_id();
    sqlx::query("INSERT INTO projects (id, user_id, name) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(&user)
        .bind(&name)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let project = load(&engine, &user, &id).await?.ok_or_else(not_found)?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn load(engine: &Engine, user: &str, id: &str) -> anyhow::Result<Option<Project>> {
    let Some(role) = role(&engine.pool, user, id).await? else {
        return Ok(None);
    };
    let row: Option<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT p.name, p.instructions, p.updated_at, p.user_id, coalesce(u.username, u.name) \
         FROM projects p JOIN users u ON u.id = p.user_id WHERE p.id = ?",
    )
    .bind(id)
    .fetch_optional(&engine.pool)
    .await?;
    let Some((name, instructions, updated_at, owner_id, owner_name)) = row else {
        return Ok(None);
    };
    let members: Vec<Member> = sqlx::query_as(
        "SELECT u.id, coalesce(u.username, u.name) AS name, m.role FROM project_members m \
         JOIN users u ON u.id = m.user_id WHERE m.project_id = ? ORDER BY m.added_at",
    )
    .bind(id)
    .fetch_all(&engine.pool)
    .await?;
    let rows: Vec<FileRow> = sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? ORDER BY pf.added_at, pf.name"
    ))
    .bind(id)
    .fetch_all(&engine.pool)
    .await?;
    let listed: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT current, file_id, name, replaced_at FROM project_file_versions \
         WHERE project_id = ? ORDER BY replaced_at DESC",
    )
    .bind(id)
    .fetch_all(&engine.pool)
    .await?;
    let mut versions: HashMap<String, Vec<Version>> = HashMap::new();
    for (current, id, name, replaced_at) in listed {
        versions.entry(current).or_default().push(Version {
            id,
            name,
            replaced_at,
        });
    }
    let ready: i64 = rows
        .iter()
        .filter(|row| row.status == "ready" && row.enabled != 0)
        .map(|row| row.chars)
        .sum();
    let usage = Used {
        files: i64::try_from(rows.len()).unwrap_or(i64::MAX),
        chars: ready,
    };
    let files = rows
        .into_iter()
        .map(|row| {
            let mine = versions.remove(&row.file_id).unwrap_or_default();
            shown(engine, row, mine)
        })
        .collect();
    Ok(Some(Project {
        id: id.to_owned(),
        name,
        updated_at,
        instructions,
        files,
        mode: if ready > WHOLE_CHARS {
            "search"
        } else {
            "whole"
        },
        limits: limits(),
        used: usage,
        role,
        owner: Member {
            id: owner_id,
            name: owner_name,
            role: "owner".into(),
        },
        members,
    }))
}

const FILE_COLUMNS: &str = "pf.file_id, pf.name, f.media_type, length(pf.text) AS chars, pf.status, \
     pf.progress, pf.pages, pf.read_pages, pf.empty_pages, pf.ocr_pages, pf.error, pf.error_code, \
     pf.description, pf.enabled";

#[derive(FromRow)]
struct FileRow {
    file_id: String,
    name: String,
    media_type: String,
    chars: i64,
    status: String,
    progress: i64,
    pages: Option<i64>,
    read_pages: i64,
    empty_pages: i64,
    ocr_pages: i64,
    error: Option<String>,
    error_code: Option<String>,
    description: String,
    enabled: i64,
}

fn shown(engine: &Engine, row: FileRow, versions: Vec<Version>) -> ProjectFile {
    ProjectFile {
        url: format!("{}/api/files/{}", engine.files_base(), row.file_id),
        id: row.file_id,
        name: row.name,
        media_type: row.media_type,
        chars: row.chars,
        status: row.status,
        progress: row.progress,
        pages: row.pages,
        read_pages: row.read_pages,
        empty_pages: row.empty_pages,
        ocr_pages: row.ocr_pages,
        error: row.error,
        error_code: row.error_code,
        description: row.description,
        enabled: row.enabled != 0,
        versions,
    }
}

async fn show(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Project>> {
    Ok(Json(
        load(&engine, &user, &id).await?.ok_or_else(not_found)?,
    ))
}

#[derive(Deserialize)]
struct Change {
    name: Option<String>,
    instructions: Option<String>,
}

async fn update(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Change>,
) -> ApiResult<Json<Project>> {
    let name = body.name.as_deref().map(clean_name).transpose()?;
    let instructions = body.instructions.map(|i| i.trim().to_owned());
    if instructions
        .as_ref()
        .is_some_and(|i| i.chars().count() > MAX_INSTRUCTIONS_CHARS)
    {
        return Err(too_long(format!(
            "instructions are at most {MAX_INSTRUCTIONS_CHARS} characters"
        )));
    }
    let needed = if name.is_some() {
        Role::Owner
    } else {
        Role::Editor
    };
    allowed(&engine, &user, &id, needed).await?;
    let done = sqlx::query(
        "UPDATE projects SET name = coalesce(?, name), instructions = coalesce(?, instructions), \
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(name)
    .bind(instructions)
    .bind(&id)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(Json(
        load(&engine, &user, &id).await?.ok_or_else(not_found)?,
    ))
}

#[derive(Deserialize)]
struct Removal {
    #[serde(default)]
    keep_chats: bool,
}

async fn remove(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Query(removal): Query<Removal>,
) -> ApiResult<StatusCode> {
    allowed(&engine, &user, &id, Role::Owner).await?;
    let held = held_files(&engine.pool, &id, None).await?;
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    let members: Vec<String> =
        sqlx::query_scalar("SELECT user_id FROM project_members WHERE project_id = ?")
            .bind(&id)
            .fetch_all(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
    // Members' chats are theirs; they leave the project rather than go with it.
    for member in &members {
        crate::filing::release(&mut tx, member, &id).await?;
    }
    if removal.keep_chats {
        crate::filing::release(&mut tx, &user, &id).await?;
    }
    let done = sqlx::query("DELETE FROM projects WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(&user)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(not_found());
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    collect(&engine, &held).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewMember {
    username: String,
    role: Role,
}

fn member_role(role: Role) -> ApiResult<&'static str> {
    match role {
        Role::Editor => Ok("editor"),
        Role::Viewer => Ok("viewer"),
        Role::Owner => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a member is an editor or a viewer",
        )),
    }
}

/// Shares the project with another account, by its username.
async fn add_member(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewMember>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    allowed(&engine, &user, &id, Role::Owner).await?;
    let role = member_role(body.role)?;
    let username = body.username.trim().trim_start_matches('@').to_lowercase();
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(&username)
        .fetch_optional(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let Some(member) = found else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "no_such_user",
            "there is no account with that username",
        ));
    };
    if member == user {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "is_owner",
            "the project is already yours",
        ));
    }
    sqlx::query(
        "INSERT INTO project_members (project_id, user_id, role) VALUES (?, ?, ?) \
         ON CONFLICT (project_id, user_id) DO UPDATE SET role = excluded.role",
    )
    .bind(&id)
    .bind(&member)
    .bind(role)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok((
        StatusCode::CREATED,
        Json(load(&engine, &user, &id).await?.ok_or_else(not_found)?),
    ))
}

#[derive(Deserialize)]
struct MemberChange {
    role: Role,
}

async fn change_member(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, member)): Path<(String, String)>,
    Json(body): Json<MemberChange>,
) -> ApiResult<Json<Project>> {
    allowed(&engine, &user, &id, Role::Owner).await?;
    let role = member_role(body.role)?;
    let done =
        sqlx::query("UPDATE project_members SET role = ? WHERE project_id = ? AND user_id = ?")
            .bind(role)
            .bind(&id)
            .bind(&member)
            .execute(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(no_member());
    }
    Ok(Json(
        load(&engine, &user, &id).await?.ok_or_else(not_found)?,
    ))
}

fn no_member() -> ApiError {
    ApiError::coded(
        StatusCode::NOT_FOUND,
        "not_found",
        "no such member of the project",
    )
}

/// The owner removes a member, or a member leaves. Their chats in the project
/// stay theirs, outside it, so they no longer read its files.
async fn remove_member(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, member)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    // A member leaving need not know their own id.
    let member = if member == "me" { user.clone() } else { member };
    let needed = if member == user {
        Role::Viewer
    } else {
        Role::Owner
    };
    allowed(&engine, &user, &id, needed).await?;
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    let done = sqlx::query("DELETE FROM project_members WHERE project_id = ? AND user_id = ?")
        .bind(&id)
        .bind(&member)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(no_member());
    }
    crate::filing::release(&mut tx, &member, &id).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The uploads a project, or one of its files, keeps: the files and their
/// earlier versions.
async fn held_files(
    pool: &SqlitePool,
    project: &str,
    file: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT file_id FROM project_files WHERE project_id = ? AND (? IS NULL OR file_id = ?) \
         UNION SELECT file_id FROM project_file_versions WHERE project_id = ? \
           AND (? IS NULL OR current = ?)",
    )
    .bind(project)
    .bind(file)
    .bind(file)
    .bind(project)
    .bind(file)
    .bind(file)
    .fetch_all(pool)
    .await?)
}

/// Deletes the uploads nothing refers to any more, row and bytes.
async fn collect(engine: &Engine, ids: &[String]) {
    let Some(files) = &engine.files else {
        return;
    };
    for id in ids {
        let gone = sqlx::query(
            "DELETE FROM files WHERE id = ? \
             AND NOT EXISTS (SELECT 1 FROM project_files WHERE file_id = ?) \
             AND NOT EXISTS (SELECT 1 FROM project_file_versions WHERE file_id = ?) \
             AND NOT EXISTS (SELECT 1 FROM message_images WHERE file_id = ?)",
        )
        .bind(id)
        .bind(id)
        .bind(id)
        .bind(id)
        .execute(&engine.pool)
        .await;
        match gone {
            Ok(done) if done.rows_affected() > 0 => {
                if let Err(error) = files.remove(id).await {
                    tracing::warn!(file = %id, "a removed project file stayed on disk: {error:#}");
                }
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(file = %id, "could not drop a project file: {error:#}"),
        }
    }
}

#[derive(Deserialize)]
struct NewFile {
    file: String,
    /// Add it although a file of the same name or content is already there.
    #[serde(default)]
    duplicate: bool,
}

fn unavailable() -> ApiError {
    ApiError::coded(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "not_supported",
        "documents are not available",
    )
}

fn no_file() -> ApiError {
    ApiError::coded(
        StatusCode::NOT_FOUND,
        "not_found",
        "no such file in the project",
    )
}

/// An upload of this person's, or a document a reply made for them, that a
/// project can read, with its name and the hash of its bytes.
async fn readable_upload(engine: &Engine, user: &str, file: &str) -> ApiResult<(String, String)> {
    let Some(files) = &engine.files else {
        return Err(unavailable());
    };
    if engine.extractor.is_none() {
        return Err(unavailable());
    }
    let stored = files
        .meta(file)
        .await?
        .filter(|f| {
            f.user_id == user
                && (f.kind == "upload" || f.kind == "generated")
                && !f.media_type.starts_with("image/")
        })
        .ok_or_else(|| ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file"))?;
    if stored.bytes > i64::try_from(crate::images::MAX_PROJECT_FILE_BYTES).unwrap_or(i64::MAX) {
        return Err(ApiError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "a project file is at most 512 MB",
        ));
    }
    let name = crate::docs::filename(
        stored.prompt.as_deref().unwrap_or_default(),
        &stored.media_type,
    );
    let path = files.path(file);
    let sha256 = tokio::task::spawn_blocking(move || sha256_of(&path))
        .await
        .map_err(anyhow::Error::from)??;
    Ok((name, sha256))
}

fn sha256_of(path: &std::path::Path) -> anyhow::Result<String> {
    use sha2::Digest as _;
    use std::io::Read as _;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        }))
}

/// `work` inside `BEGIN IMMEDIATE`, so a count and the write after it agree.
async fn immediate<T>(
    engine: &Engine,
    work: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> ApiResult<T>,
) -> ApiResult<T> {
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
    match work(&mut conn).await {
        Ok(value) => {
            sqlx::query("COMMIT")
                .execute(&mut *conn)
                .await
                .map_err(anyhow::Error::from)?;
            Ok(value)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
            Err(error)
        }
    }
}

async fn add_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewFile>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let (name, sha256) = readable_upload(&engine, &user, &body.file).await?;
    let queued = immediate(&engine, async |conn| {
        // The same upload added twice is one file.
        if let Some(existing) = file_in(conn, &engine, &id, &body.file).await? {
            return Ok(existing);
        }
        if !body.duplicate {
            let same: Option<String> = sqlx::query_scalar(
                "SELECT name FROM project_files WHERE project_id = ? \
                 AND (lower(name) = lower(?) OR sha256 = ?) LIMIT 1",
            )
            .bind(&id)
            .bind(&name)
            .bind(&sha256)
            .fetch_optional(&mut *conn)
            .await
            .map_err(anyhow::Error::from)?;
            if let Some(same) = same {
                return Err(ApiError::coded(
                    StatusCode::CONFLICT,
                    "duplicate",
                    format!("the project already holds {same}"),
                ));
            }
        }
        insert_file(conn, &id, &body.file, &name, &sha256).await?;
        file_in(conn, &engine, &id, &body.file)
            .await?
            .ok_or_else(not_found)
    })
    .await?;
    let status = if queued.status == "queued" {
        crate::ingest::poke();
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(queued)))
}

/// Queues a new file for reading, within the project's file limit. Reading
/// happens after the request returns.
async fn insert_file(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    file: &str,
    name: &str,
    sha256: &str,
) -> ApiResult<()> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM project_files WHERE project_id = ?")
        .bind(project)
        .fetch_one(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
    if count >= MAX_FILES {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "too_many",
            format!("a project holds at most {MAX_FILES} files"),
        ));
    }
    sqlx::query(
        "INSERT INTO project_files (project_id, file_id, name, text, status, progress, sha256) \
         VALUES (?, ?, ?, '', 'queued', 0, ?)",
    )
    .bind(project)
    .bind(file)
    .bind(name)
    .bind(sha256)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    touch(conn, project).await?;
    Ok(())
}

/// Puts `upload` where `current` was, keeping its name, description and
/// switch, and keeps `current` as a version to go back to. The new upload is
/// read from the start and the old one's passages go at once. Returns the
/// versions dropped past [`MAX_VERSIONS`].
async fn swap(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    current: &str,
    upload: &str,
    sha256: Option<&str>,
) -> ApiResult<Vec<String>> {
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(current)
            .fetch_optional(&mut *conn)
            .await
            .map_err(anyhow::Error::from)?;
    let Some(name) = name else {
        return Err(no_file());
    };
    clear_passages(conn, project, current).await?;
    sqlx::query("DELETE FROM project_file_versions WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(upload)
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query(
        "UPDATE project_files SET file_id = ?, sha256 = ?, status = 'queued', progress = 0, \
         text = '', pages = NULL, read_pages = 0, empty_pages = 0, ocr_pages = 0, \
         error = NULL, error_code = NULL WHERE project_id = ? AND file_id = ?",
    )
    .bind(upload)
    .bind(sha256)
    .bind(project)
    .bind(current)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    sqlx::query(
        "UPDATE project_file_versions SET current = ? WHERE project_id = ? AND current = ?",
    )
    .bind(upload)
    .bind(project)
    .bind(current)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    sqlx::query(
        "INSERT INTO project_file_versions (project_id, file_id, current, name) VALUES (?, ?, ?, ?)",
    )
    .bind(project)
    .bind(current)
    .bind(upload)
    .bind(&name)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    let dropped: Vec<String> = sqlx::query_scalar(
        "DELETE FROM project_file_versions WHERE project_id = ? AND current = ? AND file_id IN ( \
           SELECT file_id FROM project_file_versions WHERE project_id = ? AND current = ? \
           ORDER BY replaced_at DESC LIMIT -1 OFFSET ?) RETURNING file_id",
    )
    .bind(project)
    .bind(upload)
    .bind(project)
    .bind(upload)
    .bind(MAX_VERSIONS)
    .fetch_all(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    touch(conn, project).await?;
    Ok(dropped)
}

async fn replace_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Json(body): Json<NewFile>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let (_, sha256) = readable_upload(&engine, &user, &body.file).await?;
    let (dropped, replaced) = immediate(&engine, async |conn| {
        let taken: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM project_files WHERE project_id = ? AND file_id = ?")
                .bind(&id)
                .bind(&body.file)
                .fetch_optional(&mut *conn)
                .await
                .map_err(anyhow::Error::from)?;
        if taken.is_some() {
            return Err(ApiError::coded(
                StatusCode::CONFLICT,
                "duplicate",
                "that upload is already a file in the project",
            ));
        }
        let dropped = swap(conn, &id, &file, &body.file, Some(&sha256)).await?;
        let replaced = file_in(conn, &engine, &id, &body.file)
            .await?
            .ok_or_else(no_file)?;
        Ok((dropped, replaced))
    })
    .await?;
    collect(&engine, &dropped).await;
    crate::ingest::poke();
    Ok((StatusCode::ACCEPTED, Json(replaced)))
}

#[derive(Deserialize)]
struct Restore {
    version: String,
}

async fn restore_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Json(body): Json<Restore>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let (dropped, restored) = immediate(&engine, async |conn| {
        let known: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM project_file_versions WHERE project_id = ? AND current = ? AND file_id = ?",
        )
        .bind(&id)
        .bind(&file)
        .bind(&body.version)
        .fetch_optional(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        if known.is_none() {
            return Err(ApiError::coded(
                StatusCode::NOT_FOUND,
                "not_found",
                "no such version of the file",
            ));
        }
        let dropped = swap(conn, &id, &file, &body.version, None).await?;
        let restored = file_in(conn, &engine, &id, &body.version)
            .await?
            .ok_or_else(no_file)?;
        Ok((dropped, restored))
    })
    .await?;
    collect(&engine, &dropped).await;
    crate::ingest::poke();
    Ok((StatusCode::ACCEPTED, Json(restored)))
}

#[derive(Deserialize)]
struct FileChange {
    name: Option<String>,
    description: Option<String>,
    enabled: Option<bool>,
}

async fn change_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Json(body): Json<FileChange>,
) -> ApiResult<Json<ProjectFile>> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let name = body.name.as_deref().map(clean_file_name).transpose()?;
    let description = body
        .description
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "));
    if description
        .as_ref()
        .is_some_and(|d| d.chars().count() > MAX_DESCRIPTION_CHARS)
    {
        return Err(too_long(format!(
            "a description is at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    let done = sqlx::query(
        "UPDATE project_files SET name = coalesce(?, name), \
         description = coalesce(?, description), enabled = coalesce(?, enabled) \
         WHERE project_id = ? AND file_id = ?",
    )
    .bind(name)
    .bind(description)
    .bind(body.enabled.map(i64::from))
    .bind(&id)
    .bind(&file)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(no_file());
    }
    touch(&mut conn, &id).await?;
    Ok(Json(
        file_in(&mut conn, &engine, &id, &file)
            .await?
            .ok_or_else(no_file)?,
    ))
}

fn clean_file_name(name: &str) -> ApiResult<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.contains(['/', '\\']) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("a file name is 1 to {MAX_NAME_CHARS} characters, without slashes"),
        ));
    }
    Ok(name)
}

#[derive(Deserialize)]
struct At {
    part: Option<usize>,
    page: Option<i64>,
}

#[derive(Serialize)]
struct Preview {
    name: String,
    /// From 1.
    part: usize,
    parts: usize,
    text: String,
}

/// The text the model reads, a part at a time, so a person can see what was
/// lost on the way from the file.
async fn preview(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Query(at): Query<At>,
) -> ApiResult<Json<Preview>> {
    allowed(&engine, &user, &id, Role::Viewer).await?;
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT name, text, status FROM project_files WHERE project_id = ? AND file_id = ?",
    )
    .bind(&id)
    .bind(&file)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let Some((name, text, status)) = row else {
        return Err(no_file());
    };
    if status != "ready" {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "not_ready",
            "the file has not been read yet",
        ));
    }
    let mut parts = parts(&text);
    let index = match (at.page, at.part) {
        (Some(page), _) => parts
            .iter()
            .position(|p| p.lines().any(|l| page_marker(l) == Some(page)))
            .ok_or_else(|| ApiError::coded(StatusCode::NOT_FOUND, "not_found", "no such page"))?,
        (None, Some(part)) => part.saturating_sub(1).min(parts.len() - 1),
        (None, None) => 0,
    };
    Ok(Json(Preview {
        name,
        part: index + 1,
        parts: parts.len(),
        text: parts.swap_remove(index),
    }))
}

#[derive(Deserialize)]
struct Answer {
    message: String,
}

pub const MARKDOWN: &str = "text/markdown";

/// A reply kept as a source: the documents it made, or else its text.
async fn save_answer(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Answer>,
) -> ApiResult<(StatusCode, Json<Vec<ProjectFile>>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let Some(files) = &engine.files else {
        return Err(unavailable());
    };
    let found: Option<(String, String)> = sqlx::query_as(
        "SELECT m.content, c.title FROM messages m JOIN chats c ON c.id = m.chat_id \
         WHERE m.id = ? AND m.role = 'assistant' AND c.user_id = ?",
    )
    .bind(&body.message)
    .bind(&user)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let Some((content, title)) = found else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such reply",
        ));
    };
    let made: Vec<String> = sqlx::query_scalar(
        "SELECT f.id FROM message_images mi JOIN files f ON f.id = mi.file_id \
         WHERE mi.message_id = ? AND f.kind = 'generated' AND f.media_type NOT LIKE 'image/%' \
         ORDER BY mi.position",
    )
    .bind(&body.message)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let mut uploads = Vec::new();
    for file in made {
        let (name, sha256) = readable_upload(&engine, &user, &file).await?;
        uploads.push((file, name, sha256));
    }
    if uploads.is_empty() {
        let text = content.trim();
        if text.is_empty() {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "empty",
                "the reply has no text to keep",
            ));
        }
        let saved = files
            .save(&user, "upload", MARKDOWN, text.as_bytes(), Some(&title))
            .await?;
        let (name, sha256) = readable_upload(&engine, &user, &saved.id).await?;
        uploads.push((saved.id, name, sha256));
    }
    let added = immediate(&engine, async |conn| {
        let mut added = Vec::new();
        for (file, name, sha256) in &uploads {
            if file_in(conn, &engine, &id, file).await?.is_none() {
                let name = free_name(conn, &id, name).await?;
                insert_file(conn, &id, file, &name, sha256).await?;
            }
            added.extend(file_in(conn, &engine, &id, file).await?);
        }
        Ok(added)
    })
    .await?;
    crate::ingest::poke();
    Ok((StatusCode::ACCEPTED, Json(added)))
}

/// `name`, or `name (2)` and on, so a saved answer never shadows a file.
async fn free_name(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    name: &str,
) -> ApiResult<String> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut candidate = name.to_owned();
    for n in 2..100 {
        let taken: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM project_files WHERE project_id = ? AND lower(name) = lower(?)",
        )
        .bind(project)
        .bind(&candidate)
        .fetch_optional(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        if taken.is_none() {
            break;
        }
        candidate = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
    }
    Ok(candidate)
}

async fn retry_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let done = sqlx::query(
        "UPDATE project_files SET status = 'queued', progress = 0, read_pages = 0, pages = NULL, \
         empty_pages = 0, ocr_pages = 0, text = '', error = NULL, error_code = NULL \
         WHERE project_id = ? AND file_id = ? AND status = 'failed'",
    )
    .bind(&id)
    .bind(&file)
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM project_files WHERE project_id = ? AND file_id = ?")
                .bind(&id)
                .bind(&file)
                .fetch_optional(&engine.pool)
                .await
                .map_err(anyhow::Error::from)?;
        return Err(if exists.is_some() {
            ApiError::coded(
                StatusCode::CONFLICT,
                "not_failed",
                "only a file that failed can be read again",
            )
        } else {
            ApiError::coded(
                StatusCode::NOT_FOUND,
                "not_found",
                "no such file in the project",
            )
        });
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    clear_passages(&mut conn, &id, &file).await?;
    crate::ingest::poke();
    let file = file_in(&mut conn, &engine, &id, &file)
        .await?
        .ok_or_else(not_found)?;
    Ok((StatusCode::ACCEPTED, Json(file)))
}

async fn file_in(
    conn: &mut sqlx::SqliteConnection,
    engine: &Engine,
    project: &str,
    file: &str,
) -> ApiResult<Option<ProjectFile>> {
    let row: Option<FileRow> = sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? AND pf.file_id = ?"
    ))
    .bind(project)
    .bind(file)
    .fetch_optional(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let versions: Vec<Version> = sqlx::query_as(
        "SELECT file_id, name, replaced_at FROM project_file_versions \
         WHERE project_id = ? AND current = ? ORDER BY replaced_at DESC",
    )
    .bind(project)
    .bind(file)
    .fetch_all(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Some(shown(engine, row, versions)))
}

async fn touch(conn: &mut sqlx::SqliteConnection, project: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE projects SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(project)
    .execute(conn)
    .await?;
    Ok(())
}

async fn remove_file(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let held = held_files(&engine.pool, &id, Some(&file)).await?;
    let done = sqlx::query("DELETE FROM project_files WHERE project_id = ? AND file_id = ?")
        .bind(&id)
        .bind(&file)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    if done.rows_affected() == 0 {
        return Err(no_file());
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    touch(&mut conn, &id).await?;
    collect(&engine, &held).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Cited {
    page: Option<i64>,
    passage: Option<i64>,
}

/// The text a citation points to in a file a browser cannot open at a page:
/// a slide, a sheet, or one passage of a Word file. Plain text, so a phone
/// shows it without downloading the original.
async fn cited_text(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Query(cited): Query<Cited>,
) -> ApiResult<axum::response::Response> {
    allowed(&engine, &user, &id, Role::Viewer).await?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(&id)
            .bind(&file)
            .fetch_optional(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    let Some(name) = name else {
        return Err(not_found());
    };
    let texts: Vec<String> = match (cited.page, cited.passage) {
        (Some(page), _) => sqlx::query_scalar(
            "SELECT text FROM project_passages WHERE project_id = ? AND file_id = ? AND page = ? \
             ORDER BY rowid",
        )
        .bind(&id)
        .bind(&file)
        .bind(page)
        .fetch_all(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?,
        (None, Some(passage)) => sqlx::query_scalar(
            "SELECT text FROM project_passages WHERE project_id = ? AND file_id = ? AND rowid = ?",
        )
        .bind(&id)
        .bind(&file)
        .bind(passage)
        .fetch_all(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?,
        (None, None) => Vec::new(),
    };
    if texts.is_empty() {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "that part of the file is not there",
        ));
    }
    let mut body = name;
    if let Some(page) = cited.page {
        let _ = write!(body, " [{page}]");
    }
    body.push_str("\n\n");
    for text in texts {
        body.push_str(&strip_ocr(text).1);
        body.push_str("\n\n");
    }
    axum::response::Response::builder()
        .header(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )
        .header(axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(axum::http::header::CACHE_CONTROL, "private, no-cache")
        .body(axum::body::Body::from(body))
        .map_err(|e| ApiError::from(anyhow::Error::from(e)))
}

/// What a chat in a project is told about it.
pub struct Context {
    pub name: String,
    pub instructions: String,
    /// Each ready file's name and length in characters.
    pub files: Vec<(String, i64)>,
    /// Each ready file's name and text, when they are small enough to give whole.
    pub whole: Option<Vec<(String, String)>>,
    /// Files still being read, or that failed, as `(name, status, error)`.
    pub pending: Vec<(String, String, Option<String>)>,
    /// Ready files that were partly OCR'd or had pages with nothing to read.
    pub gaps: Vec<String>,
    /// What the person said about a file, as `(name, description)`.
    pub notes: Vec<(String, String)>,
    /// Other accounts are in the project, so nothing personal goes into its chats.
    pub shared: bool,
}

impl Context {
    pub fn searchable(&self) -> bool {
        self.whole.is_none() && !self.files.is_empty()
    }
}

pub async fn context(pool: &SqlitePool, project: &str) -> anyhow::Result<Option<Context>> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name, instructions FROM projects WHERE id = ?")
            .bind(project)
            .fetch_optional(pool)
            .await?;
    let Some((name, instructions)) = row else {
        return Ok(None);
    };
    let files: Vec<(String, i64)> = sqlx::query_as(
        "SELECT name, length(text) FROM project_files \
         WHERE project_id = ? AND status = 'ready' AND enabled = 1 ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let gaps: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT name, ocr_pages, empty_pages FROM project_files \
         WHERE project_id = ? AND status = 'ready' AND enabled = 1 AND (ocr_pages > 0 OR empty_pages > 0) \
         ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let gaps = gaps
        .into_iter()
        .map(|(name, ocr, empty)| format!("{name}: {ocr} read by OCR, {empty} with no text"))
        .collect();
    let pending: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT name, status, error FROM project_files \
         WHERE project_id = ? AND status != 'ready' AND enabled = 1 ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let shared: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM project_members WHERE project_id = ?)")
            .bind(project)
            .fetch_one(pool)
            .await?;
    let notes: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, description FROM project_files \
         WHERE project_id = ? AND status = 'ready' AND enabled = 1 AND description != '' \
         ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let total: i64 = files.iter().map(|f| f.1).sum();
    let whole = if total > WHOLE_CHARS {
        None
    } else {
        Some(
            sqlx::query_as(
                "SELECT name, text FROM project_files \
                 WHERE project_id = ? AND status = 'ready' AND enabled = 1 ORDER BY added_at, name",
            )
            .bind(project)
            .fetch_all(pool)
            .await?,
        )
    };
    Ok(Some(Context {
        name,
        instructions,
        files,
        whole,
        pending,
        gaps,
        notes,
        shared,
    }))
}

/// One part of a file, by number or by the page it holds, as `(label, text)`.
pub async fn read(
    pool: &SqlitePool,
    project: &str,
    name: &str,
    part: Option<usize>,
    page: Option<i64>,
) -> Result<(String, String), String> {
    let (name, text) = file_text(pool, project, name).await?;
    let page = match page {
        Some(printed) => {
            let file: Option<String> = sqlx::query_scalar(
                "SELECT file_id FROM project_files WHERE project_id = ? AND name = ? \
                 AND status = 'ready' ORDER BY added_at LIMIT 1",
            )
            .bind(project)
            .bind(&name)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
            match file {
                Some(file) => Some(
                    page_at(pool, project, &file, printed)
                        .await
                        .map_err(|e| e.to_string())?,
                ),
                None => Some(printed),
            }
        }
        None => None,
    };
    let parts = parts(&text);
    let index = match (page, part) {
        (Some(page), _) => parts
            .iter()
            .position(|p| p.lines().any(|l| page_marker(l) == Some(page)))
            .ok_or_else(|| format!("{name} has no page {page}"))?,
        (None, Some(part)) => part.saturating_sub(1),
        (None, None) => 0,
    };
    let total = parts.len();
    let Some(body) = parts.get(index) else {
        return Err(format!("{name} has {total} parts"));
    };
    let n = index + 1;
    let rest = if n < total {
        format!(" Parts {} to {total} follow.", n + 1)
    } else {
        " This is the end of the file.".to_owned()
    };
    Ok((
        format!("{name} {n}/{total}"),
        format!("[{name}, part {n} of {total}.]\n{body}\n[End of part {n}.{rest}]"),
    ))
}

/// The named file's text, and only that file's. Names are resolved first, so
/// a project of other long files does not have to be loaded to read one.
pub async fn file_text(
    pool: &SqlitePool,
    project: &str,
    name: &str,
) -> Result<(String, String), String> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM project_files WHERE project_id = ? AND status = 'ready' AND enabled = 1 \
         ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let wanted = name.trim().to_lowercase();
    let found = names
        .iter()
        .find(|n| n.to_lowercase() == wanted)
        .or_else(|| {
            names
                .iter()
                .find(|n| n.to_lowercase().contains(&wanted) && !wanted.is_empty())
        })
        .or_else(|| (names.len() == 1).then(|| &names[0]));
    let Some(found) = found else {
        return Err(format!(
            "there is no file \"{name}\"; the project holds: {}",
            names.join(", ")
        ));
    };
    let text: Option<String> = sqlx::query_scalar(
        "SELECT text FROM project_files WHERE project_id = ? AND name = ? AND status = 'ready' AND enabled = 1 \
         ORDER BY added_at LIMIT 1",
    )
    .bind(project)
    .bind(found)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    text.map(|text| (found.clone(), text))
        .ok_or_else(|| format!("there is no file \"{name}\""))
}

/// The text cut at line ends into parts of about [`PART_CHARS`].
fn parts(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for line in text.lines() {
        for piece in line.chars().collect::<Vec<_>>().chunks(PART_CHARS) {
            let piece: String = piece.iter().collect();
            let last = out.last_mut().expect("never empty");
            if !last.is_empty() && last.chars().count() + piece.chars().count() > PART_CHARS {
                out.push(String::new());
            }
            let last = out.last_mut().expect("never empty");
            if !last.is_empty() {
                last.push('\n');
            }
            last.push_str(&piece);
        }
    }
    out
}

/// A passage found in a project's files.
pub struct Found {
    pub file_id: String,
    pub name: String,
    pub media_type: String,
    pub page: Option<i64>,
    /// The number printed on that page, when it is not `page`.
    pub label: Option<String>,
    /// Which passage of the project it is, for a file with no pages to cite.
    pub number: i64,
    /// The page was read by OCR, so a citation can say so.
    pub ocr: bool,
    /// The passage, and the start of the next one in its file.
    pub text: String,
    /// From 0 to 1, after keyword and embedding fusion and the rerank.
    pub score: f32,
}

/// How much of the following passage comes with a hit, as an article often
/// runs on past the cut.
const CONTINUATION_CHARS: usize = 600;

pub async fn search(
    pool: &SqlitePool,
    embeddings: Option<&crate::retrieve::Embeddings>,
    project: &str,
    ask: &crate::retrieve::Ask,
) -> anyhow::Result<Vec<Found>> {
    let hits = crate::retrieve::rank(pool, embeddings, project, ask).await?;
    let mut found = Vec::with_capacity(hits.len());
    for hit in hits {
        let row: Option<PassageRow> = sqlx::query_as(
            "SELECT project_passages.file_id, pf.name, f.media_type, project_passages.page, \
               l.label, project_passages.text \
             FROM project_passages JOIN project_files pf \
               ON pf.project_id = project_passages.project_id AND pf.file_id = project_passages.file_id \
             JOIN files f ON f.id = pf.file_id \
             LEFT JOIN project_page_labels l ON l.project_id = project_passages.project_id \
               AND l.file_id = project_passages.file_id AND l.page = project_passages.page \
             WHERE project_passages.rowid = ? AND project_passages.project_id = ? \
               AND pf.status = 'ready' AND pf.enabled = 1",
        )
        .bind(hit.rowid)
        .bind(project)
        .fetch_optional(pool)
        .await?;
        let Some(PassageRow {
            file_id,
            name,
            media_type,
            page,
            label,
            text,
        }) = row
        else {
            continue;
        };
        let (ocr, mut text) = strip_ocr(text);
        let number = hit.rowid;
        // Passages are written in order, so the next one has the next rowid.
        let next: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT text, page FROM project_passages WHERE rowid = ? AND project_id = ? AND file_id = ?",
        )
        .bind(number + 1)
        .bind(project)
        .bind(&file_id)
        .fetch_optional(pool)
        .await?;
        if let Some((next, next_page)) = next {
            let (_ocr, next) = strip_ocr(next);
            text.push_str("\n[continues]\n");
            if next_page != page
                && let Some(n) = next_page
            {
                let _ = writeln!(text, "[page {n}]");
            }
            text.push_str(&head(&next, CONTINUATION_CHARS));
        }
        found.push(Found {
            file_id,
            name,
            media_type,
            page,
            label,
            number,
            ocr,
            text,
            score: hit.score,
        });
    }
    Ok(found)
}

#[derive(FromRow)]
struct PassageRow {
    file_id: String,
    name: String,
    media_type: String,
    page: Option<i64>,
    label: Option<String>,
    text: String,
}

fn strip_ocr(text: String) -> (bool, String) {
    match text.strip_prefix("(OCR)\n") {
        Some(rest) => (true, rest.to_owned()),
        None => (false, text),
    }
}

/// The first lines of `text`, up to about `limit` characters.
fn head(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if !out.is_empty() && out.chars().count() + line.chars().count() > limit {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.extend(line.chars().take(limit));
    }
    out
}

/// Drops a file's passages and their vectors while the file row stays. FTS5
/// can hand a deleted rowid to the next passage, so a kept vector would score
/// the wrong text.
pub(crate) async fn clear_passages(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    file: &str,
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM project_vectors WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM project_passages WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM project_page_labels WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The text cut into passages of about [`PASSAGE_CHARS`] at line ends, each
/// within one page, slide or sheet where the text marks them, as `extract.py` does.
pub(crate) fn passages(text: &str) -> Vec<(String, Option<i64>)> {
    let mut out = Vec::new();
    let mut page = None;
    let mut ocr = false;
    let mut current = String::new();
    let mut flush = |current: &mut String, page: Option<i64>| {
        let passage = current.trim();
        // A page marker alone, or the OCR tag with nothing under it, is not a passage.
        if !passage.is_empty() && passage != "(OCR)" {
            out.push((passage.to_owned(), page));
        }
        current.clear();
    };
    for line in text.lines() {
        if let Some(mark) = page_mark(line) {
            flush(&mut current, page);
            page = Some(mark.number);
            ocr = mark.ocr;
            continue;
        }
        for piece in pieces(line) {
            if !current.is_empty()
                && current.chars().count() + piece.chars().count() + 1 > PASSAGE_CHARS
            {
                flush(&mut current, page);
            }
            if current.is_empty() && ocr {
                current.push_str("(OCR)");
            }
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(piece);
        }
    }
    flush(&mut current, page);
    out
}

/// Runs of spaces made one and blank lines at most one, as PDF text is often
/// padded to its columns, which would count against every limit here.
pub(crate) fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

pub(crate) fn page_marker(line: &str) -> Option<i64> {
    page_mark(line).map(|mark| mark.number)
}

struct PageMark {
    number: i64,
    ocr: bool,
    /// The number printed on the page, as in `[page 55: p. 35]`.
    label: Option<String>,
}

/// `[page 4]`, `[page 4: ocr]`, `[page 4: no text]`, `[page 55: ocr, p. 35]`,
/// and the same for slides and sheets. The notes after the colon do not
/// change the number.
fn page_mark(line: &str) -> Option<PageMark> {
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    if let Some(sheet) = inner.strip_prefix("sheet ") {
        let number = sheet.split_once(':')?.0.trim().parse().ok()?;
        return Some(PageMark {
            number,
            ocr: false,
            label: None,
        });
    }
    let rest = inner
        .strip_prefix("page ")
        .or_else(|| inner.strip_prefix("slide "))?;
    let (number, note) = match rest.split_once(':') {
        Some((number, note)) => (number.trim(), note.trim()),
        None => (rest.trim(), ""),
    };
    let notes = note.split(',').map(str::trim);
    Some(PageMark {
        number: number.parse().ok()?,
        ocr: notes.clone().any(|n| n == "ocr"),
        label: notes
            .filter_map(|n| n.strip_prefix("p. "))
            .find(|l| !l.is_empty())
            .map(str::to_owned),
    })
}

/// Each page's printed number, where the reader found one.
pub(crate) fn page_labels(text: &str) -> Vec<(i64, String)> {
    text.lines()
        .filter_map(page_mark)
        .filter_map(|mark| Some((mark.number, mark.label?)))
        .collect()
}

/// The page of the file that prints `printed`, or `printed` itself when the
/// file prints no numbers of its own. People and the model both go by the
/// number on the page.
pub(crate) async fn page_at(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    printed: i64,
) -> anyhow::Result<i64> {
    let page: Option<i64> = sqlx::query_scalar(
        "SELECT page FROM project_page_labels WHERE project_id = ? AND file_id = ? AND label = ? \
         ORDER BY page LIMIT 1",
    )
    .bind(project)
    .bind(file)
    .bind(printed.to_string())
    .fetch_optional(pool)
    .await?;
    Ok(page.unwrap_or(printed))
}

/// A line no longer than a passage, cut at spaces where it is.
fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while rest.chars().count() > PASSAGE_CHARS {
        let limit = rest
            .char_indices()
            .nth(PASSAGE_CHARS)
            .map_or(rest.len(), |(i, _)| i);
        let cut = rest[..limit].rfind(' ').filter(|&i| i > 0).unwrap_or(limit);
        out.push(&rest[..cut]);
        rest = rest[cut..].trim_start();
    }
    if !rest.trim().is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_cut_at_line_ends() {
        let text = (0..3000)
            .map(|i| format!("ред {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let cut = parts(&text);
        assert!(cut.len() > 1);
        assert!(cut.iter().all(|p| p.chars().count() <= PART_CHARS));
        assert_eq!(cut.join("\n"), text);
        assert_eq!(parts(&"я".repeat(PART_CHARS * 2 + 5)).len(), 3);
    }

    #[test]
    fn padding_is_tidied_away() {
        assert_eq!(
            tidy("[page 1]   \nЧл. 1.    Текст   \n\n\n\n  Още.  \n   \n"),
            "[page 1]\nЧл. 1. Текст\n\nОще."
        );
    }

    #[test]
    fn sheets_count_as_pages() {
        let text = "[sheet 1: Бюджет: 2027]\n1 | a\n\n[sheet 2: Други]\n1 | b";
        assert_eq!(
            passages(text),
            [("1 | a".to_owned(), Some(1)), ("1 | b".to_owned(), Some(2))]
        );
        assert_eq!(page_marker("[sheet x]"), None);
        assert_eq!(page_marker("[page 4: ocr]"), Some(4));
        assert_eq!(page_marker("[page 5: no text]"), Some(5));
        let ocr = "[page 2: ocr]\nСканиран договор.";
        assert_eq!(
            passages(ocr),
            [("(OCR)\nСканиран договор.".to_owned(), Some(2))]
        );
        assert!(passages("[page 3: no text]").is_empty());
    }

    #[test]
    fn passages_keep_to_a_page_and_a_size() {
        let text = "[page 1]\nFirst page.\n\n[page 2]\nSecond page.";
        assert_eq!(
            passages(text),
            [
                ("First page.".to_owned(), Some(1)),
                ("Second page.".to_owned(), Some(2))
            ]
        );
        let long = "word ".repeat(1000);
        let cut = passages(&long);
        assert!(cut.len() >= 3, "{}", cut.len());
        assert!(
            cut.iter()
                .all(|(p, page)| p.chars().count() <= PASSAGE_CHARS && page.is_none())
        );
        let lines = (0..200)
            .map(|i| format!("Line {i} of a Word file"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(passages(&lines).len() > 1);
    }
}

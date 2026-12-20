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
use crate::lang::Lang;

pub const SEARCH: &str = "search_project";
pub const READ: &str = "read_project_file";
/// The chapters and sections of one file, with their pages.
pub const OUTLINE: &str = "project_outline";
/// Notes on every section of one file, for a summary or any task that has to
/// see more than a few parts.
pub const COVER: &str = "cover_project_file";
/// One page shown to a vision model.
pub const VIEW: &str = "view_project_page";
pub const MEMORY: &str = "update_project_memory";
/// Every file with its folder, size, date and chapters, for a question about the collection.
pub const FILES: &str = "list_project_files";
pub const CHATS: &str = "search_project_chats";
/// Twice the person's own note: a project gathers decisions and progress.
pub const MAX_MEMORY_CHARS: usize = 4_000;
/// The project's own note only, not the person's or the family's.
pub const PROJECT_ONLY: &str = "project_only";
const MAX_CHAT_HITS: i64 = 6;
const CHAT_HIT_CHARS: usize = 700;
const MAX_RECENT_CHATS: i64 = 5;
/// The end of one other chat read whole, enough for a long report.
const CHAT_READ_CHARS: usize = 30_000;
/// What one read of a file returns: enough to write from, short of the whole book.
pub const PART_CHARS: usize = 12_000;
/// What files may take of the system prompt when a model's window is unknown.
const WHOLE_CHARS: i64 = 80_000;
/// A ceiling on that for any model: every character is billed on every message.
const MAX_WHOLE_CHARS: i64 = 200_000;
/// Enough files for a course.
pub const MAX_FILES: i64 = 200;
/// About five textbooks. A 900-page book is under 2M characters.
pub const MAX_PROJECT_CHARS: i64 = 10_000_000;
/// Room for a style guide, a rubric and a glossary.
const MAX_INSTRUCTIONS_CHARS: usize = 12_000;
const MAX_NAME_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_STARTERS: usize = 6;
const MAX_STARTER_CHARS: usize = 160;
const PASSAGE_CHARS: usize = 1_500;
const MAX_FILE_NOTE_CHARS: usize = 300;
const MAX_TAG_CHARS: usize = 120;
/// Earlier versions kept per file. Older ones are deleted with their bytes.
const MAX_VERSIONS: i64 = 5;

type ApiResult<T> = Result<T, ApiError>;

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects", get(list).post(create))
        .route("/api/projects/{id}", get(show).patch(update).delete(remove))
        .route("/api/projects/{id}/files", post(add_file))
        .route("/api/projects/{id}/unzip", post(unzip))
        .route("/api/projects/{id}/answers", post(save_answer))
        .route("/api/projects/{id}/notes", post(add_note))
        .route("/api/projects/{id}/notes/{file}", put(edit_note))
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

#[derive(Serialize)]
struct Summary {
    id: String,
    name: String,
    updated_at: String,
    role: String,
    /// The owner's name, on a project shared with this person.
    shared_by: Option<String>,
    #[serde(flatten)]
    settings: Settings,
}

/// What the person sets for every chat in the project.
#[derive(Serialize)]
pub struct Settings {
    pub description: String,
    /// The model a new chat in it starts on; none leaves the person's own pick.
    pub default_model: Option<String>,
    pub web_search: bool,
    /// Answers come from the files alone, and say so when they do not cover it.
    pub strict_grounding: bool,
    /// Questions offered in an empty chat of the project.
    pub starters: Vec<String>,
}

type SettingsRow = (String, Option<String>, bool, bool, String);

const SETTINGS_COLUMNS: &str = "description, default_model, web_search, strict_grounding, starters";

impl From<SettingsRow> for Settings {
    fn from(
        (description, default_model, web_search, strict_grounding, starters): SettingsRow,
    ) -> Self {
        Self {
            description,
            default_model,
            web_search,
            strict_grounding,
            starters: serde_json::from_str(&starters).unwrap_or_default(),
        }
    }
}

pub async fn settings(pool: &SqlitePool, project: &str) -> anyhow::Result<Option<Settings>> {
    let row: Option<SettingsRow> = sqlx::query_as(&format!(
        "SELECT {SETTINGS_COLUMNS} FROM projects WHERE id = ?"
    ))
    .bind(project)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(Settings::from))
}

#[derive(Serialize)]
struct Project {
    id: String,
    name: String,
    updated_at: String,
    instructions: String,
    #[serde(flatten)]
    settings: Settings,
    memory: String,
    /// `default` or [`PROJECT_ONLY`].
    memory_mode: String,
    files: Vec<ProjectFile>,
    mode: &'static str,
    limits: Limits,
    used: Used,
    /// Ready text given whole in every chat, and ready text searched instead.
    in_context: Used,
    searched: Used,
    role: Role,
    owner: Member,
    members: Vec<Member>,
    folders: Vec<crate::sources::Folder>,
    /// The files in brief, made from their summaries.
    overview: String,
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
pub(crate) struct ProjectFile {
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
    /// Given whole ahead of the other files, when it fits the budget.
    pinned: bool,
    /// Earlier uploads this one replaced, newest first.
    versions: Vec<Version>,
    /// `url`, `drive` or `youtube` for a file added from a link.
    origin: Option<String>,
    origin_url: Option<String>,
    fetched_at: Option<String>,
    /// Why the last fetch of a link source failed; the copy before it is kept.
    sync_error: Option<String>,
    /// The shared Drive folder it is synced from.
    folder_id: Option<String>,
    /// The folder it was dropped or unzipped from, such as "Week 3".
    tag: String,
    /// A few sentences on a read file, once the small model has written them.
    summary: Option<String>,
    topics: Vec<String>,
    /// Read, and its summary still to come, so the page keeps asking.
    summarising: bool,
    /// For a ready file: it is given whole in every chat, not searched.
    #[serde(skip_serializing_if = "Option::is_none")]
    in_context: Option<bool>,
}

impl ProjectFile {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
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
pub(crate) async fn allowed(
    engine: &Engine,
    user: &str,
    project: &str,
    needed: Role,
) -> ApiResult<Role> {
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
    let rows: Vec<SummaryRow> = sqlx::query_as(&format!(
        "SELECT p.id, p.name, p.updated_at, \
         CASE WHEN p.user_id = ? THEN 'owner' ELSE m.role END AS role, \
         CASE WHEN p.user_id = ? THEN NULL ELSE coalesce(u.username, u.name) END AS shared_by, \
         {SETTINGS_COLUMNS} FROM projects p JOIN users u ON u.id = p.user_id \
         LEFT JOIN project_members m ON m.project_id = p.id AND m.user_id = ? \
         WHERE p.user_id = ? OR m.user_id IS NOT NULL ORDER BY p.updated_at DESC"
    ))
    .bind(&user)
    .bind(&user)
    .bind(&user)
    .bind(&user)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(
        rows.into_iter()
            .map(|row| Summary {
                id: row.id,
                name: row.name,
                updated_at: row.updated_at,
                role: row.role,
                shared_by: row.shared_by,
                settings: Settings::from((
                    row.description,
                    row.default_model,
                    row.web_search,
                    row.strict_grounding,
                    row.starters,
                )),
            })
            .collect(),
    ))
}

#[derive(FromRow)]
struct SummaryRow {
    id: String,
    name: String,
    updated_at: String,
    role: String,
    shared_by: Option<String>,
    description: String,
    default_model: Option<String>,
    web_search: bool,
    strict_grounding: bool,
    starters: String,
}

#[derive(Deserialize)]
struct NewProject {
    name: String,
    #[serde(default)]
    lang: Option<Lang>,
}

async fn create(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewProject>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let name = clean_name(&body.name)?;
    let id = db::new_id();
    sqlx::query("INSERT INTO projects (id, user_id, name, lang) VALUES (?, ?, ?, ?)")
        .bind(&id)
        .bind(&user)
        .bind(&name)
        .bind(body.lang.map_or("", Lang::code))
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let project = load(&engine, &user, &id).await?.ok_or_else(not_found)?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn members(pool: &SqlitePool, project: &str) -> anyhow::Result<Vec<Member>> {
    Ok(sqlx::query_as(
        "SELECT u.id, coalesce(u.username, u.name) AS name, m.role FROM project_members m \
         JOIN users u ON u.id = m.user_id WHERE m.project_id = ? ORDER BY m.added_at",
    )
    .bind(project)
    .fetch_all(pool)
    .await?)
}

#[allow(clippy::too_many_lines)]
async fn load(engine: &Engine, user: &str, id: &str) -> anyhow::Result<Option<Project>> {
    let Some(role) = role(&engine.pool, user, id).await? else {
        return Ok(None);
    };
    let row: Option<(String, String, String, String, String, String, String)> = sqlx::query_as(
        "SELECT p.name, p.instructions, p.updated_at, p.memory, p.memory_mode, p.user_id, \
         coalesce(u.username, u.name) FROM projects p JOIN users u ON u.id = p.user_id \
         WHERE p.id = ?",
    )
    .bind(id)
    .fetch_optional(&engine.pool)
    .await?;
    let Some((name, instructions, updated_at, memory, memory_mode, owner_id, owner_name)) = row
    else {
        return Ok(None);
    };
    let overview = crate::summary::overview_of(&engine.pool, id).await?;
    // Before the files: a sync that ends between the two reads would otherwise show as
    // finished over files listed before it had marked them as the folder's.
    let folders = crate::sources::folders(engine, id).await?;
    let members = members(&engine.pool, id).await?;
    let settings = settings(&engine.pool, id)
        .await?
        .unwrap_or_else(|| Settings::from((String::new(), None, true, false, String::new())));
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
    let ready: Vec<(i64, bool)> = rows
        .iter()
        .filter(|row| row.status == "ready" && row.enabled != 0)
        .map(|row| (row.chars, row.pinned != 0))
        .collect();
    let mut plan = in_context(&ready, whole_budget(&engine.default_model)).into_iter();
    let mut given = Used { files: 0, chars: 0 };
    let mut searched = Used { files: 0, chars: 0 };
    let usage = Used {
        files: i64::try_from(rows.len()).unwrap_or(i64::MAX),
        chars: ready.iter().map(|(chars, _)| chars).sum(),
    };
    let files = rows
        .into_iter()
        .map(|row| {
            let mine = versions.remove(&row.file_id).unwrap_or_default();
            let whole =
                (row.status == "ready" && row.enabled != 0).then(|| plan.next().unwrap_or(false));
            if let Some(whole) = whole {
                let count = if whole { &mut given } else { &mut searched };
                count.files += 1;
                count.chars += row.chars;
            }
            shown(engine, row, mine, whole)
        })
        .collect();
    let mode = match (given.files, searched.files) {
        (_, 0) => "whole",
        (0, _) => "search",
        _ => "mixed",
    };
    Ok(Some(Project {
        id: id.to_owned(),
        name,
        updated_at,
        instructions,
        settings,
        memory,
        memory_mode,
        files,
        mode,
        limits: limits(),
        used: usage,
        in_context: given,
        searched,
        role,
        owner: Member {
            id: owner_id,
            name: owner_name,
            role: "owner".into(),
        },
        members,
        folders,
        overview,
    }))
}

const FILE_COLUMNS: &str = "pf.file_id, pf.name, f.media_type, length(pf.text) AS chars, pf.status, \
     pf.progress, pf.pages, pf.read_pages, pf.empty_pages, pf.ocr_pages, pf.error, pf.error_code, \
     pf.description, pf.enabled, pf.pinned, pf.origin, pf.origin_url, pf.fetched_at, pf.sync_error, pf.folder_id, pf.tag, pf.summary, pf.topics, pf.summary_tries";

/// How many characters of files `model` is given whole: a quarter of its
/// window at about three characters a token, within the two limits above.
pub fn whole_budget(model: &str) -> i64 {
    crate::models::profile(model)
        .and_then(|profile| profile.context_window_tokens)
        .map_or(WHOLE_CHARS, |tokens| {
            (i64::from(tokens) * 3 / 4).clamp(WHOLE_CHARS, MAX_WHOLE_CHARS)
        })
}

/// Which ready files, as length and pinned in the order they were added, are
/// given whole. All of them when they fit; otherwise the pinned ones that fit,
/// then each short one that still fits, so a book added later never pushes out
/// a contract added before it.
pub fn in_context(files: &[(i64, bool)], budget: i64) -> Vec<bool> {
    if files.iter().map(|(chars, _)| chars).sum::<i64>() <= budget {
        return vec![true; files.len()];
    }
    let mut left = budget;
    let mut plan = vec![false; files.len()];
    for pinned in [true, false] {
        for (i, &(chars, _)) in files.iter().enumerate().filter(|(_, f)| f.1 == pinned) {
            if chars <= left && (pinned || chars <= budget / 3) {
                plan[i] = true;
                left -= chars;
            }
        }
    }
    plan
}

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
    pinned: i64,
    origin: Option<String>,
    origin_url: Option<String>,
    fetched_at: Option<String>,
    sync_error: Option<String>,
    folder_id: Option<String>,
    tag: String,
    summary: Option<String>,
    topics: String,
    summary_tries: i64,
}

fn shown(
    engine: &Engine,
    row: FileRow,
    versions: Vec<Version>,
    in_context: Option<bool>,
) -> ProjectFile {
    let ready = row.status == "ready";
    let summarising = ready
        && row.summary.is_none()
        && row.summary_tries < crate::summary::MAX_TRIES
        && engine.summaries.is_some();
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
        pinned: row.pinned != 0,
        versions,
        origin: row.origin,
        origin_url: row.origin_url,
        fetched_at: row.fetched_at,
        sync_error: row.sync_error,
        folder_id: row.folder_id,
        tag: row.tag,
        summary: row.summary.filter(|_| ready),
        topics: if ready {
            crate::summary::topics(&row.topics)
        } else {
            Vec::new()
        },
        summarising,
        in_context,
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
    description: Option<String>,
    /// An empty string clears it.
    default_model: Option<String>,
    web_search: Option<bool>,
    strict_grounding: Option<bool>,
    starters: Option<Vec<String>>,
    memory: Option<String>,
    memory_mode: Option<String>,
}

fn clean_starters(starters: &[String]) -> ApiResult<String> {
    let starters: Vec<String> = starters
        .iter()
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect();
    if starters.len() > MAX_STARTERS
        || starters
            .iter()
            .any(|s| s.chars().count() > MAX_STARTER_CHARS)
    {
        return Err(too_long(format!(
            "at most {MAX_STARTERS} starters of {MAX_STARTER_CHARS} characters"
        )));
    }
    Ok(serde_json::to_string(&starters).map_err(anyhow::Error::from)?)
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
    let description = body.description.map(|d| d.trim().to_owned());
    if description
        .as_ref()
        .is_some_and(|d| d.chars().count() > MAX_DESCRIPTION_CHARS)
    {
        return Err(too_long(format!(
            "a description is at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    let model = body.default_model.map(|m| m.trim().to_owned());
    if let Some(model) = model.as_deref().filter(|m| !m.is_empty())
        && !crate::models::is_offered(model, &engine.default_model, engine.offer)
    {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "unknown_model",
            format!("{model} is not offered"),
        ));
    }
    let starters = body.starters.as_deref().map(clean_starters).transpose()?;
    let memory = body.memory.map(|m| m.trim().to_owned());
    if memory
        .as_ref()
        .is_some_and(|m| m.chars().count() > MAX_MEMORY_CHARS)
    {
        return Err(too_long(format!(
            "the project's note is at most {MAX_MEMORY_CHARS} characters"
        )));
    }
    if body
        .memory_mode
        .as_deref()
        .is_some_and(|mode| mode != "default" && mode != PROJECT_ONLY)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("memory_mode is default or {PROJECT_ONLY}"),
        ));
    }
    let done = sqlx::query(
        "UPDATE projects SET name = coalesce(?, name), instructions = coalesce(?, instructions), \
         description = coalesce(?, description), \
         default_model = CASE WHEN ? IS NULL THEN default_model ELSE nullif(?, '') END, \
         web_search = coalesce(?, web_search), strict_grounding = coalesce(?, strict_grounding), \
         starters = coalesce(?, starters), memory = coalesce(?, memory), \
         memory_mode = coalesce(?, memory_mode), \
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(name)
    .bind(instructions)
    .bind(description)
    .bind(model.as_deref())
    .bind(model.as_deref())
    .bind(body.web_search)
    .bind(body.strict_grounding)
    .bind(starters)
    .bind(memory)
    .bind(body.memory_mode)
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
    /// The folder it came from in a dropped folder, kept as its tag.
    #[serde(default)]
    tag: String,
    #[serde(default)]
    lang: Option<Lang>,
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
        // A photo the person took is read by OCR; a picture a reply drew is not a source.
        .filter(|f| {
            f.user_id == user
                && (f.kind == "upload"
                    || (f.kind == "generated" && !f.media_type.starts_with("image/")))
        })
        .ok_or_else(|| ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such file"))?;
    if stored.media_type == crate::docs::ZIP {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "zip",
            "a .zip is unpacked, not added whole",
        ));
    }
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
    added_in(&engine.pool, &id, body.lang).await?;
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
        set_tag(conn, &id, &body.file, &clean_tag(&body.tag)).await?;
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

async fn set_tag(
    conn: &mut sqlx::SqliteConnection,
    project: &str,
    file: &str,
    tag: &str,
) -> ApiResult<()> {
    if !tag.is_empty() {
        sqlx::query("UPDATE project_files SET tag = ? WHERE project_id = ? AND file_id = ?")
            .bind(tag)
            .bind(project)
            .bind(file)
            .execute(&mut *conn)
            .await
            .map_err(anyhow::Error::from)?;
    }
    Ok(())
}

/// A folder path from the browser or a zip, as a tag: `/`-separated, with no empty, dot or
/// hidden parts, and short.
pub(crate) fn clean_tag(path: &str) -> String {
    let parts: Vec<String> = path
        .split(['/', '\\'])
        .map(|part| part.chars().filter(|c| !c.is_control()).collect::<String>())
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|part| !part.is_empty() && !part.starts_with('.') && part != "__MACOSX")
        .collect();
    let tag = parts.join("/");
    if tag.chars().count() <= MAX_TAG_CHARS {
        return tag;
    }
    tag.chars()
        .take(MAX_TAG_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

#[derive(Deserialize)]
struct Zipped {
    file: String,
    #[serde(default)]
    lang: Option<Lang>,
}

#[derive(Serialize)]
struct Unzipped {
    added: Vec<ProjectFile>,
    skipped: Vec<SkippedFile>,
}

#[derive(Serialize)]
struct SkippedFile {
    name: String,
    code: &'static str,
}

/// Unpacks an uploaded .zip into the project, one file per document in it, each tagged with
/// the folder it was in. The archive itself is not kept.
async fn unzip(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Zipped>,
) -> ApiResult<Json<Unzipped>> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    added_in(&engine.pool, &id, body.lang).await?;
    let (Some(files), Some(_)) = (&engine.files, &engine.extractor) else {
        return Err(unavailable());
    };
    files
        .meta(&body.file)
        .await?
        .filter(|f| f.user_id == user && f.kind == "upload" && f.media_type == crate::docs::ZIP)
        .ok_or_else(|| ApiError::coded(StatusCode::BAD_REQUEST, "bad_upload", "no such .zip"))?;
    let held: i64 = sqlx::query_scalar("SELECT count(*) FROM project_files WHERE project_id = ?")
        .bind(&id)
        .fetch_one(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let stored = files.used_bytes(&user).await?;
    let limits = crate::unzip::Limits {
        files: usize::try_from(MAX_FILES.saturating_sub(held)).unwrap_or(0),
        entry: crate::images::MAX_PROJECT_FILE_BYTES as u64,
        total: u64::try_from(crate::images::MAX_ACCOUNT_BYTES.saturating_sub(stored)).unwrap_or(0),
    };
    let zip = files.path(&body.file);
    let temps = files.path(".part-");
    let unpacked = tokio::task::spawn_blocking(move || {
        crate::unzip::unpack(&zip, &limits, || {
            let mut path = temps.clone().into_os_string();
            path.push(db::new_id());
            path.into()
        })
    })
    .await
    .map_err(anyhow::Error::from)?;
    collect(&engine, std::slice::from_ref(&body.file)).await;
    let (entries, skipped) = unpacked.map_err(|error| {
        ApiError::coded(StatusCode::BAD_REQUEST, "bad_zip", format!("{error:#}"))
    })?;
    let mut skipped: Vec<SkippedFile> = skipped
        .into_iter()
        .map(|s| SkippedFile {
            name: s.name,
            code: s.code,
        })
        .collect();
    let mut added = Vec::new();
    for entry in entries {
        let shown = if entry.tag.is_empty() {
            entry.name.clone()
        } else {
            format!("{}/{}", entry.tag, entry.name)
        };
        match unzipped_file(&engine, &user, &id, entry).await {
            Ok(file) => added.push(file),
            Err(code) => skipped.push(SkippedFile { name: shown, code }),
        }
    }
    if !added.is_empty() {
        crate::ingest::poke();
    }
    Ok(Json(Unzipped { added, skipped }))
}

/// One file out of a .zip, stored and queued for reading. A file of the same name from another
/// folder is named after its folder too; the same content again is skipped.
async fn unzipped_file(
    engine: &Engine,
    user: &str,
    project: &str,
    entry: crate::unzip::Entry,
) -> Result<ProjectFile, &'static str> {
    let Some(files) = &engine.files else {
        return Err("unavailable");
    };
    let media = crate::images::sniff_file(&entry.temp, &entry.name)
        .await
        .ok()
        .flatten();
    let Some(media) = media.filter(|m| {
        !m.starts_with("image/") && !m.starts_with("audio/") && !m.starts_with("video/")
    }) else {
        let _ = tokio::fs::remove_file(&entry.temp).await;
        return Err("not_supported");
    };
    let stem = entry
        .name
        .rsplit_once('.')
        .map_or(entry.name.as_str(), |(stem, _)| stem)
        .to_owned();
    let file = db::new_id();
    let bytes = i64::try_from(entry.bytes).unwrap_or(i64::MAX);
    if files
        .adopt(
            &file,
            user,
            "upload",
            media,
            &entry.temp,
            bytes,
            Some(&stem),
        )
        .await
        .is_err()
    {
        let _ = tokio::fs::remove_file(&entry.temp).await;
        return Err("unreadable");
    }
    let Ok((name, sha256)) = readable_upload(engine, user, &file).await else {
        collect(engine, std::slice::from_ref(&file)).await;
        return Err("unreadable");
    };
    let tag = entry.tag;
    let added = immediate(engine, async |conn| {
        let same: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT name, sha256 FROM project_files WHERE project_id = ? \
             AND (lower(name) = lower(?) OR sha256 = ?)",
        )
        .bind(project)
        .bind(&name)
        .bind(&sha256)
        .fetch_all(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        if same
            .iter()
            .any(|(_, sha)| sha.as_deref() == Some(sha256.as_str()))
        {
            return Err(ApiError::coded(
                StatusCode::CONFLICT,
                "duplicate",
                "already there",
            ));
        }
        let name = if same.is_empty() {
            name.clone()
        } else if tag.is_empty() {
            return Err(ApiError::coded(
                StatusCode::CONFLICT,
                "duplicate",
                "name taken",
            ));
        } else {
            let leaf = tag.rsplit('/').next().unwrap_or(&tag);
            crate::docs::filename(&format!("{stem} ({leaf})"), media)
        };
        insert_file(conn, project, &file, &name, &sha256).await?;
        set_tag(conn, project, &file, &tag).await?;
        file_in(conn, engine, project, &file)
            .await?
            .ok_or_else(not_found)
    })
    .await;
    match added {
        Ok(added) => Ok(added),
        Err(error) => {
            collect(engine, std::slice::from_ref(&file)).await;
            Err(match error.code() {
                Some("duplicate") => "duplicate",
                Some("too_many") => "too_many",
                _ => "unreadable",
            })
        }
    }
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
    pinned: Option<bool>,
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
        .is_some_and(|d| d.chars().count() > MAX_FILE_NOTE_CHARS)
    {
        return Err(too_long(format!(
            "a description is at most {MAX_FILE_NOTE_CHARS} characters"
        )));
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    if body.pinned == Some(true) {
        let budget = whole_budget(&engine.default_model);
        let pinned: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(length(text)), 0) FROM project_files \
             WHERE project_id = ? AND (file_id = ? OR pinned = 1 AND enabled = 1)",
        )
        .bind(&id)
        .bind(&file)
        .fetch_one(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        if pinned > budget {
            return Err(ApiError::coded(
                StatusCode::BAD_REQUEST,
                "pin_too_long",
                format!(
                    "pinned files are read in full, so together they fit in {budget} characters"
                ),
            ));
        }
    }
    let done = sqlx::query(
        "UPDATE project_files SET name = coalesce(?, name), \
         description = coalesce(?, description), enabled = coalesce(?, enabled), \
         pinned = coalesce(?, pinned) WHERE project_id = ? AND file_id = ?",
    )
    .bind(name)
    .bind(description)
    .bind(body.enabled.map(i64::from))
    .bind(body.pinned.map(i64::from))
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
/// A pasted note: a chapter of notes, an email, an article without its page.
const MAX_NOTE_CHARS: usize = 1_000_000;

#[derive(Deserialize)]
struct Note {
    #[serde(default)]
    title: String,
    text: String,
    #[serde(default)]
    lang: Option<Lang>,
}

/// The note's text stored as a Markdown file of the person's, read like any other.
async fn store_note(engine: &Engine, user: &str, note: &Note) -> ApiResult<String> {
    let Some(files) = &engine.files else {
        return Err(unavailable());
    };
    let text = note.text.trim();
    if text.is_empty() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "empty",
            "a note needs some text",
        ));
    }
    if text.chars().count() > MAX_NOTE_CHARS {
        return Err(too_long(format!(
            "a note is at most {MAX_NOTE_CHARS} characters"
        )));
    }
    let title = note.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = if title.is_empty() {
        text.split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        title
    }
    .chars()
    .take(MAX_NAME_CHARS)
    .collect();
    let saved = files
        .save(user, "upload", MARKDOWN, text.as_bytes(), Some(&title))
        .await?;
    Ok(saved.id)
}

async fn add_note(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(note): Json<Note>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let file = store_note(&engine, &user, &note).await?;
    add_file(
        State(engine),
        CurrentUser(user),
        Path(id),
        Json(NewFile {
            file,
            duplicate: true,
            tag: String::new(),
            lang: note.lang,
        }),
    )
    .await
}

/// Notes the interface language files are being added in, for their summaries.
async fn added_in(pool: &SqlitePool, project: &str, lang: Option<Lang>) -> anyhow::Result<()> {
    if let Some(lang) = lang {
        sqlx::query("UPDATE projects SET lang = ? WHERE id = ? AND lang != ?")
            .bind(lang.code())
            .bind(project)
            .bind(lang.code())
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// A note changed in place: its new text replaces the old as the file's next version.
async fn edit_note(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, file)): Path<(String, String)>,
    Json(note): Json<Note>,
) -> ApiResult<(StatusCode, Json<ProjectFile>)> {
    allowed(&engine, &user, &id, Role::Editor).await?;
    let held: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT coalesce(f.prompt, ''), f.media_type, pf.origin IS NOT NULL \
         FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? AND pf.file_id = ?",
    )
    .bind(&id)
    .bind(&file)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let Some((name, media_type, fetched)) = held else {
        return Err(no_file());
    };
    // A page fetched from a link is fetched again, not edited.
    if media_type != MARKDOWN || fetched {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "not_a_note",
            "only pasted text and Markdown files can be edited",
        ));
    }
    added_in(&engine.pool, &id, note.lang).await?;
    let mut note = note;
    // Text sent alone keeps the note's name rather than taking its first words.
    if note.title.trim().is_empty() {
        note.title = name;
    }
    let new = store_note(&engine, &user, &note).await?;
    replace_file(
        State(engine),
        CurrentUser(user),
        Path((id, file)),
        Json(NewFile {
            file: new,
            duplicate: true,
            tag: String::new(),
            lang: None,
        }),
    )
    .await
}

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
    let added = add_uploads(&engine, &id, &uploads).await?;
    Ok((StatusCode::ACCEPTED, Json(added)))
}

/// Markdown kept as a project source under `title`, such as a document from
/// the panel beside a chat.
pub(crate) async fn keep_markdown(
    engine: &Engine,
    user: &str,
    project: &str,
    title: &str,
    text: &str,
) -> ApiResult<Vec<ProjectFile>> {
    allowed(engine, user, project, Role::Editor).await?;
    let Some(files) = &engine.files else {
        return Err(unavailable());
    };
    if text.trim().is_empty() {
        return Err(ApiError::coded(
            StatusCode::BAD_REQUEST,
            "empty",
            "there is no text to keep",
        ));
    }
    let saved = files
        .save(
            user,
            "upload",
            MARKDOWN,
            text.trim().as_bytes(),
            Some(title),
        )
        .await?;
    let (name, sha256) = readable_upload(engine, user, &saved.id).await?;
    add_uploads(engine, project, &[(saved.id, name, sha256)]).await
}

async fn add_uploads(
    engine: &Engine,
    project: &str,
    uploads: &[(String, String, String)],
) -> ApiResult<Vec<ProjectFile>> {
    let added = immediate(engine, async |conn| {
        let mut added = Vec::new();
        for (file, name, sha256) in uploads {
            if file_in(conn, engine, project, file).await?.is_none() {
                let name = free_name(conn, project, name).await?;
                insert_file(conn, project, file, &name, sha256).await?;
            }
            added.extend(file_in(conn, engine, project, file).await?);
        }
        Ok(added)
    })
    .await?;
    crate::ingest::poke();
    Ok(added)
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

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

pub(crate) async fn has_origin(
    pool: &SqlitePool,
    project: &str,
    link: &str,
) -> anyhow::Result<bool> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM project_files WHERE project_id = ? AND origin_url = ?")
            .bind(project)
            .bind(link)
            .fetch_optional(pool)
            .await?;
    Ok(found.is_some())
}

/// The link a file was fetched from, and the hash of what came back.
pub(crate) async fn origin_of(
    pool: &SqlitePool,
    project: &str,
    file: &str,
) -> ApiResult<Option<(String, Option<String>)>> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT origin_url, sha256 FROM project_files WHERE project_id = ? AND file_id = ?",
    )
    .bind(project)
    .bind(file)
    .fetch_optional(pool)
    .await
    .map_err(anyhow::Error::from)?;
    let Some((link, sha256)) = row else {
        return Err(no_file());
    };
    Ok(link.map(|link| (link, sha256)))
}

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Queues an upload fetched from `link` as a new file of the project.
pub(crate) async fn add_fetched(
    engine: &Engine,
    user: &str,
    project: &str,
    upload: &str,
    origin: &str,
    link: &str,
) -> ApiResult<ProjectFile> {
    let (name, sha256) = readable_upload(engine, user, upload).await?;
    let added = immediate(engine, async |conn| {
        let name = free_name(conn, project, &name).await?;
        insert_file(conn, project, upload, &name, &sha256).await?;
        sqlx::query(&format!(
            "UPDATE project_files SET origin = ?, origin_url = ?, fetched_at = {NOW} \
             WHERE project_id = ? AND file_id = ?"
        ))
        .bind(origin)
        .bind(link)
        .bind(project)
        .bind(upload)
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        file_in(conn, engine, project, upload)
            .await?
            .ok_or_else(no_file)
    })
    .await?;
    crate::ingest::poke();
    Ok(added)
}

/// A fetch that brought back what the file already holds.
pub(crate) async fn fetched_again(
    engine: &Engine,
    project: &str,
    file: &str,
) -> ApiResult<ProjectFile> {
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    sqlx::query(&format!(
        "UPDATE project_files SET fetched_at = {NOW}, sync_error = NULL WHERE project_id = ? AND file_id = ?"
    ))
    .bind(project)
    .bind(file)
    .execute(&mut *conn)
    .await
    .map_err(anyhow::Error::from)?;
    file_in(&mut conn, engine, project, file)
        .await?
        .ok_or_else(no_file)
}

/// A fetch that changed: the new upload takes the file's place, as a
/// replacement would.
pub(crate) async fn refetched(
    engine: &Engine,
    project: &str,
    current: &str,
    upload: &str,
    sha256: &str,
) -> ApiResult<ProjectFile> {
    let (dropped, replaced) = immediate(engine, async |conn| {
        let dropped = swap(conn, project, current, upload, Some(sha256)).await?;
        sqlx::query(&format!(
            "UPDATE project_files SET fetched_at = {NOW}, sync_error = NULL WHERE project_id = ? AND file_id = ?"
        ))
        .bind(project)
        .bind(upload)
        .execute(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        let replaced = file_in(conn, engine, project, upload)
            .await?
            .ok_or_else(no_file)?;
        Ok((dropped, replaced))
    })
    .await?;
    collect(engine, &dropped).await;
    crate::ingest::poke();
    Ok(replaced)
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
    let whole = if row.status == "ready" && row.enabled != 0 {
        let ready: Vec<(String, i64, bool)> = sqlx::query_as(
            "SELECT file_id, length(text), pinned FROM project_files \
             WHERE project_id = ? AND status = 'ready' AND enabled = 1 ORDER BY added_at, name",
        )
        .bind(project)
        .fetch_all(&mut *conn)
        .await
        .map_err(anyhow::Error::from)?;
        let lengths: Vec<(i64, bool)> = ready.iter().map(|f| (f.1, f.2)).collect();
        let plan = in_context(&lengths, whole_budget(&engine.default_model));
        ready
            .iter()
            .position(|(id, _, _)| *id == row.file_id)
            .and_then(|i| plan.get(i).copied())
    } else {
        None
    };
    Ok(Some(shown(engine, row, versions, whole)))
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

/// Takes files out of the project with their versions, as removing each would.
pub(crate) async fn remove_files(
    engine: &Engine,
    project: &str,
    files: &[String],
) -> ApiResult<()> {
    let mut held = Vec::new();
    for file in files {
        held.extend(held_files(&engine.pool, project, Some(file)).await?);
        sqlx::query("DELETE FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(file)
            .execute(&engine.pool)
            .await
            .map_err(anyhow::Error::from)?;
    }
    let mut conn = engine.pool.acquire().await.map_err(anyhow::Error::from)?;
    touch(&mut conn, project).await?;
    collect(engine, &held).await;
    Ok(())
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
#[allow(clippy::struct_excessive_bools)]
pub struct Context {
    pub name: String,
    pub instructions: String,
    /// Ready files given whole, as name and text.
    pub whole: Vec<(String, String)>,
    /// Ready files too long to give whole, as name and length in characters.
    pub searched: Vec<(String, i64)>,
    /// Files still being read, or that failed, as `(name, status, error)`.
    pub pending: Vec<(String, String, Option<String>)>,
    /// Files the person switched off, which the model is not given, by name.
    pub off: Vec<String>,
    /// Ready files that were partly OCR'd or had pages with nothing to read.
    pub gaps: Vec<String>,
    /// What the person said about a file, as `(name, description)`.
    pub notes: Vec<(String, String)>,
    pub web_search: bool,
    pub strict: bool,
    /// The project's own note.
    pub memory: String,
    /// Its chats leave out the person's own note and the family's.
    pub project_only: bool,
    /// A page can be shown to the vision model with `view_project_page`.
    pub viewable: bool,
    /// The files in brief, from their summaries.
    pub overview: String,
    /// The person's latest other chats here, told to a new chat only.
    pub recent: Vec<Recent>,
}

/// One of the project's other chats, and the files made in it.
pub struct Recent {
    pub id: String,
    pub title: String,
    pub day: String,
    pub made: Vec<String>,
}

impl Context {
    /// The web is not looked at in this project's chats.
    pub fn offline(&self) -> bool {
        self.strict || !self.web_search
    }

    pub fn searchable(&self) -> bool {
        !self.searched.is_empty()
    }

    pub fn has_ready(&self) -> bool {
        !self.whole.is_empty() || !self.searched.is_empty()
    }
}

/// What a chat in the project on `model` is told, its files split by
/// [`in_context`] at that model's budget.
pub async fn context(
    pool: &SqlitePool,
    project: &str,
    model: &str,
) -> anyhow::Result<Option<Context>> {
    let row: Option<(String, String, bool, bool, String, String, String)> = sqlx::query_as(
        "SELECT name, instructions, web_search, strict_grounding, memory, memory_mode, overview \
         FROM projects WHERE id = ?",
    )
    .bind(project)
    .fetch_optional(pool)
    .await?;
    let Some((name, instructions, web_search, strict, memory, memory_mode, overview)) = row else {
        return Ok(None);
    };
    let files: Vec<(String, String, i64, bool)> = sqlx::query_as(
        "SELECT file_id, name, length(text), pinned FROM project_files \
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
    let off: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM project_files WHERE project_id = ? AND enabled = 0 \
         ORDER BY added_at, name",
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
    let lengths: Vec<(i64, bool)> = files.iter().map(|f| (f.2, f.3)).collect();
    let plan = in_context(&lengths, whole_budget(model));
    let mut whole = Vec::new();
    let mut searched = Vec::new();
    for ((file, name, chars, _), given) in files.into_iter().zip(plan) {
        if !given {
            searched.push((name, chars));
            continue;
        }
        let text: String = sqlx::query_scalar(
            "SELECT text FROM project_files WHERE project_id = ? AND file_id = ?",
        )
        .bind(project)
        .bind(&file)
        .fetch_one(pool)
        .await?;
        whole.push((name, text));
    }
    Ok(Some(Context {
        name,
        instructions,
        whole,
        searched,
        pending,
        off,
        gaps,
        notes,
        web_search,
        strict,
        memory,
        // Members share the project's note, so their own notes stay out of it.
        project_only: memory_mode == PROJECT_ONLY || shared,
        viewable: false,
        overview,
        recent: Vec::new(),
    }))
}

pub async fn memory(pool: &SqlitePool, project: &str) -> anyhow::Result<String> {
    Ok(
        sqlx::query_scalar("SELECT memory FROM projects WHERE id = ?")
            .bind(project)
            .fetch_optional(pool)
            .await?
            .unwrap_or_default(),
    )
}

pub async fn set_memory(pool: &SqlitePool, project: &str, note: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE projects SET memory = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ?",
    )
    .bind(note)
    .bind(project)
    .execute(pool)
    .await?;
    Ok(())
}

/// What was said in the project's other chats that holds the words of
/// `query`, best match first, each with its chat's title, date and link.
pub async fn earlier_chats(
    pool: &SqlitePool,
    (user, project, chat): (&str, &str, &str),
    query: &str,
) -> anyhow::Result<String> {
    use std::fmt::Write as _;

    let Some((every, any)) = crate::search::match_queries(query) else {
        return Ok("Say what to look for.".into());
    };
    let mut rows: Vec<(String, String, String, String, String)> = Vec::new();
    // Every word first; a question in other words than the chat used falls back to any.
    for matching in [every, any] {
        rows = sqlx::query_as(
            "SELECT c.id, c.title, m.role, m.content, m.created_at \
             FROM message_search JOIN messages m ON m.seq = message_search.rowid \
             JOIN chats c ON c.id = m.chat_id \
             WHERE message_search MATCH ? AND c.user_id = ? AND c.project_id = ? AND c.id <> ? \
             ORDER BY message_search.rank LIMIT ?",
        )
        .bind(&matching)
        .bind(user)
        .bind(project)
        .bind(chat)
        .bind(MAX_CHAT_HITS)
        .fetch_all(pool)
        .await?;
        if !rows.is_empty() {
            break;
        }
    }
    if rows.is_empty() {
        return Ok("Nothing in the project's other chats matched. Try other words.".into());
    }
    let mut out = String::new();
    for (id, title, role, content, at) in rows {
        let who = if role == "user" { "The person" } else { "You" };
        let day = at.get(..10).unwrap_or(&at);
        let _ = write!(
            out,
            "{}[{title}, {day}](/#{id})\n{who}: {}",
            if out.is_empty() { "" } else { "\n\n" },
            head(&content, CHAT_HIT_CHARS)
        );
    }
    out.push_str("\n\n[Link a chat you use as [its title](/#id), as above.]");
    Ok(out)
}

/// The person's latest other chats in the project with anything said, newest first.
pub async fn recent_chats(
    pool: &SqlitePool,
    (user, project, chat): (&str, &str, &str),
) -> anyhow::Result<Vec<Recent>> {
    let chats: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT c.id, c.title, c.updated_at FROM chats c \
         WHERE c.user_id = ? AND c.project_id = ? AND c.id <> ? \
         AND EXISTS (SELECT 1 FROM messages m WHERE m.chat_id = c.id AND m.role = 'assistant') \
         ORDER BY c.updated_at DESC LIMIT ?",
    )
    .bind(user)
    .bind(project)
    .bind(chat)
    .bind(MAX_RECENT_CHATS)
    .fetch_all(pool)
    .await?;
    let mut recent = Vec::with_capacity(chats.len());
    for (id, title, at) in chats {
        let made: Vec<(Option<String>, String)> = sqlx::query_as(
            "SELECT f.prompt, f.media_type FROM message_images mi \
             JOIN messages m ON m.id = mi.message_id JOIN files f ON f.id = mi.file_id \
             JOIN made_documents d ON d.file_id = f.id \
             WHERE m.chat_id = ? ORDER BY m.seq DESC, mi.position",
        )
        .bind(&id)
        .fetch_all(pool)
        .await?;
        recent.push(Recent {
            day: at.get(..10).unwrap_or(&at).to_owned(),
            made: made
                .into_iter()
                .map(|(title, media_type)| {
                    crate::docs::filename(title.as_deref().unwrap_or_default(), &media_type)
                })
                .collect(),
            id,
            title,
        });
    }
    Ok(recent)
}

/// The title and end of one of the person's other chats in the project, as written.
pub async fn chat_text(
    pool: &SqlitePool,
    (user, project, chat): (&str, &str, &str),
    wanted: &str,
) -> anyhow::Result<Option<(String, String)>> {
    let title: Option<String> = sqlx::query_scalar(
        "SELECT title FROM chats WHERE id = ? AND user_id = ? AND project_id = ? AND id <> ?",
    )
    .bind(wanted)
    .bind(user)
    .bind(project)
    .bind(chat)
    .fetch_optional(pool)
    .await?;
    let Some(title) = title else {
        return Ok(None);
    };
    let said: Vec<(String, String)> =
        sqlx::query_as("SELECT role, content FROM messages WHERE chat_id = ? ORDER BY seq DESC")
            .bind(wanted)
            .fetch_all(pool)
            .await?;
    let mut kept = Vec::new();
    let mut room = CHAT_READ_CHARS;
    for (role, content) in said {
        let who = if role == "user" { "The person" } else { "You" };
        let chars = content.chars().count();
        if chars > room {
            if kept.is_empty() {
                kept.push(format!("{who}: …{}", tail(&content, room)));
            }
            break;
        }
        room -= chars;
        kept.push(format!("{who}: {content}"));
    }
    kept.reverse();
    let text = format!("[{title}](/#{wanted})\n\n{}", kept.join("\n\n"));
    Ok(Some((title, text)))
}

fn tail(text: &str, chars: usize) -> &str {
    let skip = text.chars().count().saturating_sub(chars);
    text.char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..])
}

/// About two pages of passages, enough to carry a follow-up on what was cited.
const CITED_CHARS: usize = 8_000;

/// The text behind each of `urls` that links a passage or a page of a ready
/// file in this project, in order, up to [`CITED_CHARS`] in all. A page link
/// brings every passage on that page.
pub async fn cited(
    pool: &SqlitePool,
    project: &str,
    files_base: &str,
    urls: &[&str],
) -> anyhow::Result<Vec<(usize, String)>> {
    let mut out = Vec::new();
    let mut total = 0;
    for (i, url) in urls.iter().enumerate() {
        let Some(text) = passage_text(pool, project, files_base, url).await? else {
            continue;
        };
        let text = head(&text, CITED_CHARS.saturating_sub(total));
        total += text.chars().count();
        if text.is_empty() {
            break;
        }
        out.push((i, text));
    }
    Ok(out)
}

/// Where a citation of a project file points: the file, and a page or a passage.
fn cited_at<'a>(files_base: &str, project: &str, url: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = url.strip_prefix(files_base)?;
    if let Some(rest) = rest.strip_prefix("/api/files/") {
        return rest.split_once('#');
    }
    let rest = rest
        .strip_prefix("/api/projects/")?
        .strip_prefix(project)?
        .strip_prefix("/files/")?;
    rest.split_once("/text?")
}

/// The file and page a page citation of a project file links.
pub fn cited_page<'a>(files_base: &str, project: &str, url: &'a str) -> Option<(&'a str, i64)> {
    let (file, anchor) = cited_at(files_base, project, url)?;
    Some((file, anchor.strip_prefix("page=")?.parse().ok()?))
}

pub async fn file_name(
    pool: &SqlitePool,
    project: &str,
    file: &str,
) -> anyhow::Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT name FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(file)
            .fetch_optional(pool)
            .await?,
    )
}

/// The text a citation of a project file points at: its passage, or every
/// passage of its page. `None` for any other link.
pub async fn passage_text(
    pool: &SqlitePool,
    project: &str,
    files_base: &str,
    url: &str,
) -> anyhow::Result<Option<String>> {
    let Some((file, anchor)) = cited_at(files_base, project, url) else {
        return Ok(None);
    };
    let rows: Vec<(i64, Option<i64>, String)> = if let Some(n) = anchor.strip_prefix("passage=") {
        sqlx::query_as(
                "SELECT p.rowid, p.page, p.text FROM project_passages p JOIN project_files pf \
                   ON pf.project_id = p.project_id AND pf.file_id = p.file_id \
                 WHERE p.rowid = ? AND p.project_id = ? AND p.file_id = ? AND pf.status = 'ready' AND pf.enabled = 1",
            )
            .bind(n.parse::<i64>().unwrap_or(-1))
            .bind(project)
            .bind(file)
            .fetch_all(pool)
            .await?
    } else if let Some(n) = anchor.strip_prefix("page=") {
        sqlx::query_as(
                "SELECT p.rowid, p.page, p.text FROM project_passages p JOIN project_files pf \
                   ON pf.project_id = p.project_id AND pf.file_id = p.file_id \
                 WHERE p.page = ? AND p.project_id = ? AND p.file_id = ? AND pf.status = 'ready' AND pf.enabled = 1 \
                 ORDER BY p.rowid",
            )
            .bind(n.parse::<i64>().unwrap_or(-1))
            .bind(project)
            .bind(file)
            .fetch_all(pool)
            .await?
    } else {
        return Ok(None);
    };
    let mut texts = Vec::with_capacity(rows.len());
    for (n, page, text) in rows {
        let before: Option<(Option<i64>, Option<String>, String)> = sqlx::query_as(
            "SELECT p.page, l.label, p.text FROM project_passages p \
             LEFT JOIN project_page_labels l ON l.project_id = p.project_id \
               AND l.file_id = p.file_id AND l.page = p.page \
             WHERE p.project_id = ? AND p.file_id = ? AND p.rowid < ? ORDER BY p.rowid DESC LIMIT 1",
        )
        .bind(project)
        .bind(file)
        .bind(n)
        .fetch_optional(pool)
        .await?;
        let before = before
            .as_ref()
            .map(|(at, label, text)| (*at, label.as_deref(), text.as_str()));
        texts.push(mark_repeat(strip_ocr(text).1, page, before));
    }
    let text = texts.join("\n");
    Ok((!text.is_empty()).then_some(text))
}

/// A ready file of the project, for a reply over files given whole to cite.
#[derive(FromRow)]
pub struct CitedFile {
    pub file_id: String,
    pub name: String,
    pub media_type: String,
    pub origin_url: Option<String>,
}

pub async fn ready_files(pool: &SqlitePool, project: &str) -> anyhow::Result<Vec<CitedFile>> {
    Ok(sqlx::query_as(
        "SELECT pf.file_id, pf.name, f.media_type, pf.origin_url FROM project_files pf \
         JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? AND pf.status = 'ready' AND pf.enabled = 1 ORDER BY pf.added_at",
    )
    .bind(project)
    .fetch_all(pool)
    .await?)
}

/// The page of a file that prints `label`.
pub async fn page_labelled(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    label: &str,
) -> anyhow::Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT page FROM project_page_labels WHERE project_id = ? AND file_id = ? AND label = ? \
         ORDER BY page LIMIT 1",
    )
    .bind(project)
    .bind(file)
    .bind(label)
    .fetch_optional(pool)
    .await?)
}

/// The number printed on a page of a file, where it has one of its own.
pub async fn label_of(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    page: i64,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT label FROM project_page_labels WHERE project_id = ? AND file_id = ? AND page = ?",
    )
    .bind(project)
    .bind(file)
    .bind(page)
    .fetch_optional(pool)
    .await?)
}

/// A file's passages as `(number, page, label, text)`, in order.
pub async fn file_passages(
    pool: &SqlitePool,
    project: &str,
    file: &str,
) -> anyhow::Result<Vec<(i64, Option<i64>, Option<String>, String)>> {
    let rows: Vec<(i64, Option<i64>, Option<String>, String)> = sqlx::query_as(
        "SELECT p.rowid, p.page, l.label, p.text FROM project_passages p \
         LEFT JOIN project_page_labels l ON l.project_id = p.project_id \
           AND l.file_id = p.file_id AND l.page = p.page \
         WHERE p.project_id = ? AND p.file_id = ? ORDER BY p.rowid",
    )
    .bind(project)
    .bind(file)
    .fetch_all(pool)
    .await?;
    let mut out: Vec<(i64, Option<i64>, Option<String>, String)> = Vec::with_capacity(rows.len());
    for (n, page, label, text) in rows {
        let before = out
            .last()
            .map(|(_, at, label, text)| (*at, label.as_deref(), text.as_str()));
        let text = mark_repeat(strip_ocr(text).1, page, before);
        out.push((n, page, label, text));
    }
    Ok(out)
}

/// Every ready file's text: what a figure said to come from the project must be in.
pub async fn texts(pool: &SqlitePool, project: &str) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT text FROM project_files WHERE project_id = ? AND status = 'ready' AND enabled = 1",
    )
    .bind(project)
    .fetch_all(pool)
    .await?)
}

/// One part of a file, by number or by the page it holds, as `(label, text)`.
pub async fn read(
    pool: &SqlitePool,
    project: &str,
    name: &str,
    part: Option<usize>,
    page: Option<i64>,
    section: Option<&str>,
) -> Result<(String, String), String> {
    let (name, text) = file_text(pool, project, name).await?;
    if let Some(section) = section.map(str::trim).filter(|s| !s.is_empty()) {
        return read_section(&name, &text, section);
    }
    let page = match page {
        Some(printed) => {
            let file: Option<String> = sqlx::query_scalar(
                "SELECT file_id FROM project_files WHERE project_id = ? AND name = ? \
                 AND status = 'ready' AND enabled = 1 ORDER BY added_at LIMIT 1",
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

/// One section of a file by its heading, from the heading to the next one of
/// the same or a higher level, cut at [`PART_CHARS`].
fn read_section(name: &str, text: &str, wanted: &str) -> Result<(String, String), String> {
    let wanted_lower = wanted.to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    let found = lines.iter().enumerate().find_map(|(i, line)| {
        heading(line)
            .filter(|(_, title)| title.to_lowercase().contains(&wanted_lower))
            .map(|(level, title)| (i, level, title.to_owned()))
    });
    let Some((start, level, title)) = found else {
        return Err(format!(
            "{name} has no heading \"{wanted}\"; call project_outline for its sections"
        ));
    };
    // The page the section starts on, so the reader can cite it.
    let mut body: String = lines[..start]
        .iter()
        .rev()
        .find(|line| page_mark(line).is_some())
        .map(|line| format!("{}\n", line.trim()))
        .unwrap_or_default();
    let mut more = None;
    for (k, line) in lines[start..].iter().enumerate() {
        if k > 0 && heading(line).is_some_and(|(l, _)| l <= level) {
            break;
        }
        if body.chars().count() + line.chars().count() + 1 > PART_CHARS {
            more = Some(lines[start + k..].iter().find_map(|l| page_mark(l)));
            break;
        }
        body.push_str(line);
        body.push('\n');
    }
    let end = match more {
        Some(Some(mark)) => format!(
            "[The section goes on; read page {} of {name} for the rest.]",
            mark.label.unwrap_or_else(|| mark.number.to_string())
        ),
        Some(None) => "[The section goes on past this part.]".to_owned(),
        None => format!("[End of {title}.]"),
    };
    Ok((
        format!("{name}: {title}"),
        format!("[{name}, section {title}.]\n{}\n{end}", body.trim_end()),
    ))
}

/// The chapters and sections of a file, with the page each starts on.
pub async fn outline_of(
    pool: &SqlitePool,
    project: &str,
    name: &str,
) -> Result<(String, String), String> {
    let (name, text) = file_text(pool, project, name).await?;
    let headings = outline(&text);
    if headings.is_empty() {
        return Err(format!(
            "{name} marks no chapters or sections; search it or read it by page or part"
        ));
    }
    let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
    let mut out = format!("[Outline of {name}: {} headings.]\n", headings.len());
    for h in headings.iter().take(MAX_OUTLINE) {
        let indent = "  ".repeat(h.level.saturating_sub(top));
        let at = match (&h.label, h.page, h.slide) {
            (Some(label), Some(page), _) => format!(" (p. {label}, PDF page {page})"),
            (None, Some(page), true) => format!(" (slide or sheet {page})"),
            (None, Some(page), false) => format!(" (page {page})"),
            _ => String::new(),
        };
        let _ = writeln!(out, "{indent}- {}{at}", h.title);
    }
    if headings.len() > MAX_OUTLINE {
        let _ = writeln!(
            out,
            "[{} more headings not shown.]",
            headings.len() - MAX_OUTLINE
        );
    }
    Ok((format!("{name}: outline"), out.trim_end().to_owned()))
}

/// Enough lines for every section of a long textbook.
const MAX_OUTLINE: usize = 400;
/// Chapters shown for each file in a listing of the whole project.
const LISTED_HEADINGS: usize = 12;
/// A listing of two hundred files with their chapters is still one read.
const LISTING_CHARS: usize = 2 * PART_CHARS;

#[derive(FromRow)]
struct Listed {
    file_id: String,
    name: String,
    tag: String,
    status: String,
    pages: Option<i64>,
    added_at: String,
    description: String,
    enabled: bool,
    summary: Option<String>,
    topics: String,
}

/// The project's overview, then its files grouped by the folder each came from, with pages,
/// dates, notes, summaries, topics and top-level chapters. With `about`, the files whose
/// passages mention it come first, most mentions first, then those whose summary names it;
/// with `tag`, only that folder.
pub async fn collection(
    pool: &SqlitePool,
    project: &str,
    tag: Option<&str>,
    about: Option<&str>,
) -> Result<(String, String), String> {
    let rows: Vec<Listed> = sqlx::query_as(
        "SELECT file_id, name, tag, status, pages, added_at, description, enabled, summary, topics \
         FROM project_files WHERE project_id = ? ORDER BY tag, added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let wanted = tag
        .map(|t| clean_tag(t).to_lowercase())
        .filter(|t| !t.is_empty());
    let rows: Vec<Listed> = rows
        .into_iter()
        .filter(|row| {
            // "Week 3" finds "Linear Algebra/Week 3" and what is under it.
            wanted
                .as_ref()
                .is_none_or(|w| format!("/{}/", row.tag.to_lowercase()).contains(&format!("/{w}/")))
        })
        .collect();
    if rows.is_empty() {
        return Err(match tag {
            Some(tag) => format!("no file in this project is in a folder \"{tag}\""),
            None => "the project holds no files yet".to_owned(),
        });
    }
    let mut out = String::new();
    if wanted.is_none() {
        let overview = crate::summary::overview_of(pool, project)
            .await
            .map_err(|e| e.to_string())?;
        if !overview.is_empty() {
            let _ = writeln!(out, "[The project in brief:]\n{overview}\n");
        }
    }
    if let Some(about) = about.map(str::trim).filter(|a| !a.is_empty()) {
        out.push_str(&ranked(pool, project, about, &rows).await?);
    }
    let folders: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.tag.as_str()).collect();
    let foldered = folders.len() > 1 || folders.first().is_some_and(|f| !f.is_empty());
    let _ = writeln!(
        out,
        "[{} files{}. Name the files you draw on; to quote one, search it or read it.]",
        rows.len(),
        match folders.len() {
            _ if !foldered => String::new(),
            1 => " in 1 folder".to_owned(),
            n => format!(" in {n} folders"),
        }
    );
    let mut folder = None;
    for row in &rows {
        if folder != Some(row.tag.as_str()) {
            folder = Some(row.tag.as_str());
            let heading = if row.tag.is_empty() {
                "(no folder)".to_owned()
            } else {
                format!("{}/", row.tag)
            };
            let _ = writeln!(out, "\n{heading}");
        }
        let used = out.chars().count();
        let room = Room {
            summary: used < LISTING_CHARS,
            // A summary already says much of what the chapters do.
            chapters: used
                < if row.summary.is_some() {
                    LISTING_CHARS / 2
                } else {
                    LISTING_CHARS
                },
        };
        let line = listed_line(pool, project, row, room).await?;
        let _ = writeln!(out, "{line}");
    }
    let tagged = tag.map_or_else(String::new, |t| format!(" in {t}"));
    Ok((
        format!("project files{tagged}"),
        head(out.trim_end(), LISTING_CHARS),
    ))
}

/// The files whose passages mention `about`, most first, as the head of a listing.
async fn ranked(
    pool: &SqlitePool,
    project: &str,
    about: &str,
    rows: &[Listed],
) -> Result<String, String> {
    let hits = mentions(pool, project, about)
        .await
        .map_err(|e| e.to_string())?;
    let names: HashMap<&str, &str> = rows
        .iter()
        .map(|r| (r.file_id.as_str(), r.name.as_str()))
        .collect();
    let hits: Vec<String> = hits
        .into_iter()
        .filter_map(|(file, count, first, last)| {
            let name = names.get(file.as_str())?;
            let pages = match (first, last) {
                (Some(a), Some(b)) if a != b => format!(", pages {a}-{b}"),
                (Some(a), _) => format!(", page {a}"),
                _ => String::new(),
            };
            let noun = if count == 1 { "passage" } else { "passages" };
            Some(format!("- {name}: {count} {noun}{pages}"))
        })
        .collect();
    let by_summary: Vec<String> = rows
        .iter()
        .filter(|r| {
            r.summary
                .as_deref()
                .is_some_and(|s| crate::summary::names(s, &r.topics, about))
                && !hits
                    .iter()
                    .any(|h| h.starts_with(&format!("- {}:", r.name)))
        })
        .map(|r| format!("- {}: its summary names it", r.name))
        .collect();
    let hits: Vec<String> = hits.into_iter().chain(by_summary).collect();
    Ok(if hits.is_empty() {
        format!(
            "[No file's text mentions \"{about}\". Their summaries and chapters below may still cover it under other words.]\n\n"
        )
    } else {
        format!(
            "[Files whose text or summary mentions \"{about}\", most first:]\n{}\n\n",
            hits.join("\n")
        )
    })
}

#[derive(Clone, Copy)]
struct Room {
    summary: bool,
    chapters: bool,
}

/// One file of a listing: pages, date, state, note, topics, and its summary and top-level
/// chapters when there is room for them.
async fn listed_line(
    pool: &SqlitePool,
    project: &str,
    row: &Listed,
    room: Room,
) -> Result<String, String> {
    let mut line = format!("- {}", row.name);
    if let Some(pages) = row.pages {
        let _ = write!(line, ", {pages} page{}", if pages == 1 { "" } else { "s" });
    }
    let added = &row.added_at;
    let _ = write!(line, ", added {}", added.get(..10).unwrap_or(added));
    let ready = row.status == "ready" && row.enabled;
    if !row.enabled {
        line.push_str(", switched off");
    } else if row.status == "failed" {
        line.push_str(", could not be read");
    } else if !ready {
        line.push_str(", still being read");
    }
    if !row.description.is_empty() {
        let _ = write!(line, ". Note: {}", row.description);
    }
    if !ready {
        return Ok(line);
    }
    let topics = crate::summary::topics(&row.topics);
    if let Some(summary) = row.summary.as_deref().filter(|_| room.summary) {
        let _ = write!(line, ". Summary: {}", summary.trim_end_matches('.'));
    }
    if !topics.is_empty() {
        let _ = write!(line, ". Topics: {}", topics.join("; "));
    }
    if !room.chapters {
        return Ok(line);
    }
    let text: String =
        sqlx::query_scalar("SELECT text FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(&row.file_id)
            .fetch_one(pool)
            .await
            .map_err(|e| e.to_string())?;
    let headings = outline(&text);
    let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
    let titles: Vec<&str> = headings
        .iter()
        .filter(|h| h.level == top)
        .map(|h| h.title.as_str())
        .collect();
    if !titles.is_empty() {
        let shown = titles.len().min(LISTED_HEADINGS);
        let _ = write!(line, ". Chapters: {}", titles[..shown].join("; "));
        if titles.len() > shown {
            let _ = write!(line, "; and {} more", titles.len() - shown);
        }
    }
    Ok(line)
}

/// Per file, how many of its passages hold the words of `about`, and the first and last page.
async fn mentions(
    pool: &SqlitePool,
    project: &str,
    about: &str,
) -> anyhow::Result<Vec<(String, i64, Option<i64>, Option<i64>)>> {
    let Some((every, any)) = crate::search::match_queries(about) else {
        return Ok(Vec::new());
    };
    // Every word first; a topic of several words that no passage holds whole falls back to any.
    for matching in [every, any] {
        let rows: Vec<(String, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT file_id, count(*), min(CAST(page AS INTEGER)), max(CAST(page AS INTEGER)) \
             FROM project_passages WHERE project_passages MATCH ? AND project_id = ? \
             GROUP BY file_id ORDER BY count(*) DESC LIMIT 30",
        )
        .bind(&matching)
        .bind(project)
        .fetch_all(pool)
        .await?;
        if !rows.is_empty() {
            return Ok(rows);
        }
    }
    Ok(Vec::new())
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
    /// The heading the passage falls under, which names it when there is no page.
    pub section: Option<String>,
    /// The page was read by OCR, so a citation can say so.
    pub ocr: bool,
    /// The passage, and the start of the next one in its file.
    pub text: String,
    /// From 0 to 1, after keyword and embedding fusion and the rerank.
    pub score: f32,
    /// The page it was fetched from, for a file added from a link.
    pub origin_url: Option<String>,
}

/// How much of the following passage comes with a hit, as an article often
/// runs on past the cut.
const CONTINUATION_CHARS: usize = 600;

pub async fn search(
    pool: &SqlitePool,
    search: crate::retrieve::Search<'_>,
    project: &str,
    ask: &crate::retrieve::Ask,
) -> anyhow::Result<Vec<Found>> {
    let hits = crate::retrieve::rank(pool, search, project, ask).await?;
    let mut found = Vec::with_capacity(hits.len());
    for hit in hits {
        let row: Option<PassageRow> = sqlx::query_as(
            "SELECT project_passages.file_id, pf.name, f.media_type, project_passages.page, \
               l.label, project_passages.text, pf.origin_url \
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
            origin_url,
        }) = row
        else {
            continue;
        };
        let (ocr, mut text) = strip_ocr(text);
        let section = section_of(&text);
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
            section,
            ocr,
            text,
            score: hit.score,
            origin_url,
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
    origin_url: Option<String>,
}

/// The innermost heading of a passage's `§ A › B` line.
fn section_of(text: &str) -> Option<String> {
    let path = text.lines().next()?.strip_prefix("§ ")?;
    let last = path.rsplit(" › ").next()?.trim();
    (!last.is_empty()).then(|| last.to_owned())
}

fn strip_ocr(text: String) -> (bool, String) {
    match text.strip_prefix("(OCR)\n") {
        Some(rest) => (true, rest.to_owned()),
        None => (false, text),
    }
}

/// A passage cut before repeats were marked, with its repeat marked: lines
/// ahead of the mark of its own `page` are from the page the passage before it
/// ended on, `before` as `(its page, its label, its text)`.
fn mark_repeat(
    text: String,
    page: Option<i64>,
    before: Option<(Option<i64>, Option<&str>, &str)>,
) -> String {
    let Some(page) = page else {
        return text;
    };
    let body = if text.starts_with("§ ") {
        text.find('\n').map_or(text.len(), |i| i + 1)
    } else {
        0
    };
    let first = text[body..].lines().position(|l| page_mark(l).is_some());
    let own = first
        .and_then(|i| text[body..].lines().nth(i))
        .and_then(page_marker);
    if first.is_none_or(|i| i == 0) || own != Some(page) {
        return text;
    }
    let Some((at, label, before)) = before else {
        return text;
    };
    let mark = before
        .lines()
        .rev()
        .find(|l| page_mark(l).is_some())
        .map(str::to_owned)
        .or_else(|| {
            at.map(|n| match label {
                Some(label) => format!("[page {n}: p. {label}]"),
                None => format!("[page {n}]"),
            })
        });
    match mark {
        Some(mark) if page_marker(&mark) != Some(page) => {
            format!("{}{mark}\n{}", &text[..body], &text[body..])
        }
        _ => text,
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

/// How much of a passage's end the next one repeats, so a sentence cut
/// between them is whole in one of the two.
const OVERLAP_CHARS: usize = 250;
/// A page boundary ends a passage once it holds this much; a short page runs on.
const PAGE_BREAK_CHARS: usize = PASSAGE_CHARS / 2;

/// The text cut into passages of about [`PASSAGE_CHARS`] at line ends, by
/// section and then by size, each repeating the end of the one before. A
/// passage starts at a heading, and runs past a page break unless it is
/// already half full; slides and sheets are never mixed. Each begins with its
/// section path, `§ Chapter 3 › 3.2 Supply`, which is searched and embedded
/// with it. The page is where its own text, not the repeat, begins; a repeat
/// from the page before is marked with that page.
pub(crate) fn passages(text: &str) -> Vec<(String, Option<i64>)> {
    let mut cut = Cutter::default();
    for line in text.lines() {
        if let Some(mark) = page_mark(line) {
            if !mark.page || cut.chars() >= PAGE_BREAK_CHARS {
                cut.flush(mark.page);
            }
            cut.page = Some(mark.number);
            cut.ocr = mark.ocr;
            cut.marks.insert(mark.number, line.trim().to_owned());
            if !cut.lines.is_empty() {
                cut.lines.push((line.trim().to_owned(), cut.page, true));
            }
            continue;
        }
        if let Some((level, title)) = heading(line) {
            // A chapter heading straight above a section's stays with it.
            if !cut.only_headings() {
                cut.flush(false);
            }
            cut.path.retain(|(l, _)| *l < level);
            cut.path.push((level, title.to_owned()));
        }
        for piece in pieces(line) {
            if cut.chars() + piece.chars().count() + 1 > PASSAGE_CHARS {
                if cut.has_text() {
                    cut.flush(true);
                }
                // The repeat gives way to a line too long for both.
                if cut.chars() + piece.chars().count() + 1 > PASSAGE_CHARS {
                    cut.lines.clear();
                }
            }
            cut.push(piece);
        }
    }
    cut.flush(false);
    cut.out
}

#[derive(Default)]
struct Cutter {
    out: Vec<(String, Option<i64>)>,
    /// Lines as (text, page, carried over from the passage before or a marker).
    lines: Vec<(String, Option<i64>, bool)>,
    path: Vec<(usize, String)>,
    page: Option<i64>,
    /// Each page's marker as the file has it.
    marks: HashMap<i64, String>,
    ocr: bool,
    /// Whether the first new line of the passage was on an OCR'd page.
    started_ocr: bool,
}

impl Cutter {
    fn chars(&self) -> usize {
        self.lines
            .iter()
            .map(|(l, _, _)| l.chars().count() + 1)
            .sum()
    }

    fn only_headings(&self) -> bool {
        self.lines
            .iter()
            .filter(|(_, _, carried)| !carried)
            .all(|(line, _, _)| heading(line).is_some())
    }

    fn has_text(&self) -> bool {
        self.lines.iter().any(|(_, _, carried)| !carried)
    }

    fn push(&mut self, piece: &str) {
        if !self.has_text() {
            self.started_ocr = self.ocr;
        }
        self.lines.push((piece.to_owned(), self.page, false));
    }

    /// Ends the passage. With `overlap`, its last lines start the next one.
    fn flush(&mut self, overlap: bool) {
        if !self.has_text() {
            if !overlap {
                self.lines.clear();
            }
            return;
        }
        let page = self
            .lines
            .iter()
            .find(|(_, _, carried)| !carried)
            .and_then(|(_, page, _)| *page);
        let mut text = String::new();
        if self.started_ocr {
            text.push_str("(OCR)\n");
        }
        if !self.path.is_empty() {
            let path: Vec<&str> = self.path.iter().map(|(_, t)| t.as_str()).collect();
            let _ = writeln!(text, "§ {}", path.join(" › "));
        }
        if let Some((line, Some(from), true)) = self.lines.first()
            && Some(*from) != page
            && page_mark(line).is_none()
            && let Some(mark) = self.marks.get(from)
        {
            text.push_str(mark);
            text.push('\n');
        }
        for (line, _, _) in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        self.out.push((text.trim_end().to_owned(), page));
        let lines = std::mem::take(&mut self.lines);
        if overlap {
            let mut kept = 0;
            let mut tail = Vec::new();
            for (line, page, _) in lines.into_iter().rev() {
                let n = line.chars().count();
                if kept + n > OVERLAP_CHARS {
                    if tail.is_empty() {
                        let start = n.saturating_sub(OVERLAP_CHARS);
                        let rest: String = line.chars().skip(start).collect();
                        let rest = rest.split_once(' ').map_or(rest.as_str(), |(_, r)| r);
                        tail.push((rest.to_owned(), page, true));
                    }
                    break;
                }
                kept += n + 1;
                tail.push((line, page, true));
            }
            tail.reverse();
            self.lines = tail;
        }
    }
}

/// A Markdown heading, as the reader writes chapters, sections and slide titles.
pub(crate) fn heading(line: &str) -> Option<(usize, &str)> {
    let line = line.trim();
    let level = line.chars().take_while(|c| *c == '#').count();
    let title = line[level..].strip_prefix(' ')?.trim();
    ((1..=6).contains(&level) && !title.is_empty() && title.chars().count() <= 200)
        .then_some((level, title))
}

/// A file's headings with the page each starts on, as the reader marked them.
pub(crate) fn outline(text: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut at: Option<(i64, Option<String>, bool)> = None;
    for line in text.lines() {
        if let Some(mark) = page_mark(line) {
            at = Some((mark.number, mark.label, mark.page));
            continue;
        }
        if let Some((level, title)) = heading(line) {
            out.push(Heading {
                level,
                title: title.to_owned(),
                page: at.as_ref().map(|a| a.0),
                label: at.as_ref().and_then(|a| a.1.clone()),
                slide: at.as_ref().is_some_and(|a| !a.2),
            });
        }
    }
    out
}

pub(crate) struct Heading {
    pub level: usize,
    pub title: String,
    pub page: Option<i64>,
    pub label: Option<String>,
    /// On a slide or sheet rather than a page.
    pub slide: bool,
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
    /// A page of a PDF, which a passage may run past, not a slide or sheet.
    page: bool,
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
            page: false,
            label: None,
        });
    }
    let page = inner.starts_with("page ");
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
        page,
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

/// A page of a project file to be looked at.
pub struct PageToView {
    pub file_id: String,
    pub name: String,
    pub media_type: String,
    /// Its place in the file, as the renderer counts.
    pub number: i64,
    pub label: Option<String>,
    /// The text already read from it.
    pub text: String,
}

/// The page that prints `printed` (or the slide numbered so) of the file
/// called `name`. Only PDFs, decks and photos have pages to draw.
pub(crate) async fn page_to_view(
    pool: &SqlitePool,
    project: &str,
    name: &str,
    printed: i64,
) -> Result<PageToView, String> {
    let (name, text) = file_text(pool, project, name).await?;
    let (file_id, media_type): (String, String) = sqlx::query_as(
        "SELECT pf.file_id, f.media_type FROM project_files pf JOIN files f ON f.id = pf.file_id \
         WHERE pf.project_id = ? AND pf.name = ? AND pf.status = 'ready' AND pf.enabled = 1 \
         ORDER BY pf.added_at LIMIT 1",
    )
    .bind(project)
    .bind(&name)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    let number = match media_type.as_str() {
        "application/pdf" => page_at(pool, project, &file_id, printed)
            .await
            .map_err(|e| e.to_string())?,
        crate::docs::PPTX | crate::docs::PPT => printed,
        "image/jpeg" | "image/png" | "image/webp" => 1,
        _ => {
            return Err(format!(
                "{name} has no pages to look at; read its text instead"
            ));
        }
    };
    let mut lines = text
        .lines()
        .skip_while(|line| page_marker(line) != Some(number));
    let Some(marker) = lines.next() else {
        return Err(format!("{name} has no page {printed}"));
    };
    let label = page_mark(marker).and_then(|mark| mark.label);
    let text = lines
        .take_while(|line| page_marker(line).is_none())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(PageToView {
        file_id,
        name,
        media_type,
        number,
        label,
        text,
    })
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
    fn a_passage_is_named_by_its_innermost_heading() {
        assert_eq!(
            section_of("§ Фотосинтеза › Цикъл на Калвин\nТекст.").as_deref(),
            Some("Цикъл на Калвин")
        );
        assert_eq!(section_of("§ Limits\nA limit.").as_deref(), Some("Limits"));
        assert_eq!(section_of("No heading.\n§ Later"), None);
    }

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
    fn a_book_added_later_does_not_push_out_a_contract() {
        let unpinned = |lengths: &[i64]| lengths.iter().map(|&c| (c, false)).collect::<Vec<_>>();
        assert_eq!(
            in_context(&unpinned(&[30_000, 40_000]), 80_000),
            [true, true]
        );
        assert_eq!(
            in_context(&unpinned(&[30_000, 1_500_000, 20_000, 50_000]), 120_000),
            [true, false, true, false]
        );
        assert_eq!(
            in_context(&unpinned(&[90_000, 90_000]), 120_000),
            [false, false]
        );
        assert_eq!(whole_budget("no such model"), 80_000);
        assert_eq!(whole_budget(crate::models::CLAUDE), 200_000);
        assert!(whole_budget(crate::models::DEFAULT) > 80_000);
    }

    #[test]
    fn a_pinned_file_is_given_whole_before_the_rest() {
        // Too long for the share an unpinned file gets, and added last.
        assert_eq!(
            in_context(&[(30_000, false), (90_000, false), (90_000, true)], 120_000),
            [true, false, true]
        );
        // Pins take the budget first, so a short file can lose its place.
        assert_eq!(
            in_context(&[(30_000, false), (100_000, true)], 120_000),
            [false, true]
        );
        assert_eq!(in_context(&[(200_000, true)], 120_000), [false]);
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
    fn passages_follow_sections_and_overlap() {
        let filler = |page: i64| {
            (0..30)
                .map(|i| format!("Line {i} of page {page}, about supply and demand."))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = format!(
            "[page 1]\n# Chapter 3 Markets\n## 3.1 Demand\n{}\nA definition that starts here\n\
             [page 2: p. 12]\nand ends on the next page.\n{}\n## 3.2 Supply\nSupply text.",
            filler(1),
            filler(2)
        );
        let cut = passages(&text);
        assert!(
            cut[0].0.starts_with(
                "§ Chapter 3 Markets › 3.1 Demand\n# Chapter 3 Markets\n## 3.1 Demand"
            ),
            "{cut:?}"
        );
        let whole = cut
            .iter()
            .find(|(p, _)| p.contains("A definition that starts here\n[page 2: p. 12]\nand ends"))
            .expect("the definition is whole in one passage");
        assert!(whole.0.starts_with("§ Chapter 3 Markets › 3.1 Demand\n"));
        let last = cut.last().unwrap();
        assert_eq!(
            last,
            &(
                "§ Chapter 3 Markets › 3.2 Supply\n## 3.2 Supply\nSupply text.".to_owned(),
                Some(2)
            )
        );
        // Each cut by size repeats the end of the passage before it.
        for pair in cut.windows(2).filter(|w| w[1].0.contains("Line ")) {
            let tail = pair[0].0.lines().last().unwrap();
            assert!(
                pair[1].0.contains(tail) || pair[1].0.contains("## "),
                "{pair:?}"
            );
        }
        assert!(
            cut.iter()
                .all(|(p, _)| p.chars().count() <= PASSAGE_CHARS + 60)
        );

        let headings = outline(&text);
        let found: Vec<(usize, &str, Option<i64>)> = headings
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.page))
            .collect();
        assert_eq!(
            found,
            [
                (1, "Chapter 3 Markets", Some(1)),
                (2, "3.1 Demand", Some(1)),
                (2, "3.2 Supply", Some(2))
            ]
        );
        assert_eq!(headings[2].label.as_deref(), Some("12"));

        let (_, read) = read_section("book.pdf", &text, "3.2").unwrap();
        assert!(
            read.contains("[page 2: p. 12]\n## 3.2 Supply\nSupply text."),
            "{read}"
        );
        let (_, read) = read_section("book.pdf", &text, "3.1 demand").unwrap();
        assert!(read.contains("and ends on the next page.") && !read.contains("Supply text"));
        assert!(read_section("book.pdf", &text, "9.9").is_err());
    }

    #[test]
    fn a_repeat_from_the_page_before_is_marked_with_its_page() {
        let lines = |what: &str| {
            (0..40)
                .map(|i| format!("{what}, line {i}."))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = format!(
            "[page 1: p. 9]\n{}\nEquation 3.30 is d/dx ln x = 1/x.\n[page 2: p. 10]\n{}",
            lines("Logarithms"),
            lines("The proof")
        );
        let cut = passages(&text);
        assert_eq!(cut.len(), 2, "{cut:?}");
        let (second, page) = &cut[1];
        assert_eq!(*page, Some(2));
        assert!(
            second.starts_with("[page 1: p. 9]\nLogarithms, line "),
            "{second}"
        );
        assert!(second.contains("1/x.\n[page 2: p. 10]\nThe proof, line 0."));
        let quote = "Equation 3.30 is d/dx ln x = 1/x.";
        assert_eq!(crate::quotes::page_of(second, Some(2), quote), Some(1));

        // One cut before repeats were marked gets its mark from the passage before.
        let old = second.strip_prefix("[page 1: p. 9]\n").unwrap().to_owned();
        let before = Some((Some(1), Some("9"), cut[0].0.as_str()));
        assert_eq!(mark_repeat(old.clone(), Some(2), before), *second);
        assert_eq!(mark_repeat(second.clone(), Some(2), before), *second);
        assert_eq!(mark_repeat(old.clone(), Some(2), None), old);
        let alone = "Own text.\n[page 3]\nMore.".to_owned();
        assert_eq!(mark_repeat(alone.clone(), Some(2), before), alone);
    }

    #[test]
    fn a_citation_of_either_kind_names_its_file_and_place() {
        let base = "https://api.example";
        assert_eq!(
            cited_at(base, "p1", "https://api.example/api/files/f1#page=4"),
            Some(("f1", "page=4"))
        );
        assert_eq!(
            cited_at(
                base,
                "p1",
                "https://api.example/api/projects/p1/files/f2/text?passage=9"
            ),
            Some(("f2", "passage=9"))
        );
        assert_eq!(
            cited_at(
                base,
                "p1",
                "https://api.example/api/projects/p2/files/f2/text?page=1"
            ),
            None
        );
        assert_eq!(cited_at(base, "p1", "https://elsewhere.example/a"), None);
    }

    #[test]
    fn passages_keep_to_a_page_and_a_size() {
        // A short page runs on into the next.
        let text = "[page 1]\nFirst page.\n\n[page 2]\nSecond page.";
        assert_eq!(
            passages(text),
            [("First page.\n[page 2]\nSecond page.".to_owned(), Some(1))]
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

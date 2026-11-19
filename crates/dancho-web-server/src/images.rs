//! Photos people send, files and pictures dancho makes, and the API that draws them.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;

use crate::db;

pub const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
/// A document attached to a chat message. Project files are larger: see
/// [`MAX_PROJECT_FILE_BYTES`].
pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;
/// Enough for a textbook or a picture-heavy deck.
pub const MAX_PROJECT_FILE_BYTES: usize = 512 * 1024 * 1024;
/// Disk for one account. A few textbooks, not an unbounded dump.
pub const MAX_ACCOUNT_BYTES: i64 = 4 * 1024 * 1024 * 1024;
/// A made document, deck, spreadsheet or picture stays available to download
/// for this long. A project that took the file in keeps its own copy.
pub const GENERATED_TTL_DAYS: i64 = 14;
/// Generated downloads for one account, past which the oldest go.
pub const GENERATED_CAP_BYTES: i64 = 1024 * 1024 * 1024;
pub const PDF: &str = "application/pdf";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageRef {
    pub id: String,
    pub url: String,
}

/// A document a reply made, offered as a download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileRef {
    pub id: String,
    pub url: String,
    pub name: String,
    pub media_type: String,
    /// The same document as a PDF, for a phone that cannot open the original.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf: Option<String>,
}

pub struct StoredFile {
    pub user_id: String,
    /// Kept with the row. Callers that only need the bytes use [`FileMeta`].
    #[allow(dead_code)]
    pub kind: String,
    pub media_type: String,
    #[allow(dead_code)]
    pub prompt: Option<String>,
    pub bytes: Vec<u8>,
}

/// A file's row, without its bytes.
#[derive(Debug, Clone)]
pub struct FileMeta {
    pub user_id: String,
    pub kind: String,
    pub media_type: String,
    pub prompt: Option<String>,
    pub bytes: i64,
    pub complete: bool,
}

/// Files on disk under one directory, named by id, with a row each.
pub struct Store {
    dir: PathBuf,
    pool: SqlitePool,
    public_url: Option<String>,
}

impl Store {
    pub fn new(dir: PathBuf, pool: SqlitePool, public_url: Option<String>) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Self {
            dir,
            pool,
            public_url,
        })
    }

    pub fn base(&self) -> &str {
        self.public_url.as_deref().unwrap_or("")
    }

    /// Where a file sits on disk, for the document generator to read.
    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    /// The directory the files share, for the disk check on `/api/health`.
    pub fn root(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn url(&self, id: &str) -> String {
        format!(
            "{}/api/files/{id}",
            self.public_url.as_deref().unwrap_or("")
        )
    }

    pub async fn save(
        &self,
        user: &str,
        kind: &str,
        media_type: &str,
        bytes: &[u8],
        prompt: Option<&str>,
    ) -> anyhow::Result<ImageRef> {
        let id = db::new_id();
        tokio::fs::write(self.dir.join(&id), bytes).await?;
        sqlx::query(
            "INSERT INTO files (id, user_id, kind, media_type, bytes, prompt) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(user)
        .bind(kind)
        .bind(media_type)
        .bind(i64::try_from(bytes.len()).unwrap_or(i64::MAX))
        .bind(prompt)
        .execute(&self.pool)
        .await?;
        Ok(ImageRef {
            url: self.url(&id),
            id,
        })
    }

    /// Moves `src` into the store. The caller has already written the bytes.
    #[allow(clippy::too_many_arguments)]
    pub async fn adopt(
        &self,
        id: &str,
        user: &str,
        kind: &str,
        media_type: &str,
        src: &std::path::Path,
        bytes: i64,
        prompt: Option<&str>,
    ) -> anyhow::Result<ImageRef> {
        let dest = self.path(id);
        if src != dest
            && let Err(error) = tokio::fs::rename(src, &dest).await
        {
            std::fs::copy(src, &dest).map_err(|copy| {
                anyhow::anyhow!("moving the upload failed: {error}; copy failed: {copy}")
            })?;
            std::fs::remove_file(src)?;
        }
        self.insert(id, user, kind, media_type, bytes, prompt, true)
            .await?;
        Ok(ImageRef {
            url: self.url(id),
            id: id.to_owned(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert(
        &self,
        id: &str,
        user: &str,
        kind: &str,
        media_type: &str,
        bytes: i64,
        prompt: Option<&str>,
        complete: bool,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO files (id, user_id, kind, media_type, bytes, prompt, complete) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(user)
        .bind(kind)
        .bind(media_type)
        .bind(bytes)
        .bind(prompt)
        .bind(i64::from(complete))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_progress(&self, id: &str, bytes: i64) -> anyhow::Result<()> {
        sqlx::query("UPDATE files SET bytes = ? WHERE id = ?")
            .bind(bytes)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn finish(
        &self,
        id: &str,
        media_type: &str,
        bytes: i64,
        prompt: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE files SET media_type = ?, bytes = ?, prompt = ?, complete = 1 WHERE id = ?",
        )
        .bind(media_type)
        .bind(bytes)
        .bind(prompt)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// How many bytes this account already keeps, partial uploads included.
    pub async fn used_bytes(&self, user: &str) -> anyhow::Result<i64> {
        sqlx::query_scalar("SELECT coalesce(sum(bytes), 0) FROM files WHERE user_id = ?")
            .bind(user)
            .fetch_one(&self.pool)
            .await
            .map_err(Into::into)
    }

    pub async fn meta(&self, id: &str) -> anyhow::Result<Option<FileMeta>> {
        self.meta_where(id, true).await
    }

    /// Includes an upload that is still receiving chunks.
    pub async fn meta_any(&self, id: &str) -> anyhow::Result<Option<FileMeta>> {
        self.meta_where(id, false).await
    }

    async fn meta_where(&self, id: &str, only_complete: bool) -> anyhow::Result<Option<FileMeta>> {
        let row: Option<(String, String, String, Option<String>, i64, i64)> = sqlx::query_as(
            "SELECT user_id, kind, media_type, prompt, bytes, complete FROM files WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(
            row.and_then(|(user_id, kind, media_type, prompt, bytes, complete)| {
                let complete = complete != 0;
                if only_complete && !complete {
                    return None;
                }
                Some(FileMeta {
                    user_id,
                    kind,
                    media_type,
                    prompt,
                    bytes,
                    complete,
                })
            }),
        )
    }

    pub async fn load(&self, id: &str) -> anyhow::Result<Option<StoredFile>> {
        let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT user_id, kind, media_type, prompt FROM files WHERE id = ? AND complete = 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        let Some((user_id, kind, media_type, prompt)) = row else {
            return Ok(None);
        };
        // Ids are UUIDs from the database, never a path a caller chose.
        let bytes = tokio::fs::read(self.dir.join(id)).await?;
        Ok(Some(StoredFile {
            user_id,
            kind,
            media_type,
            prompt,
            bytes,
        }))
    }

    pub async fn remove(&self, id: &str) -> anyhow::Result<()> {
        match tokio::fs::remove_file(self.dir.join(id)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Removes files whose rows are gone, if written at least `min_age` ago:
    /// `save` writes the bytes before the row.
    pub async fn sweep(&self, min_age: Duration) -> anyhow::Result<usize> {
        let known: std::collections::HashSet<String> = sqlx::query_scalar("SELECT id FROM files")
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect();
        let mut removed = 0;
        let mut entries = tokio::fs::read_dir(&self.dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name().to_string_lossy().into_owned();
            let age = entry
                .metadata()
                .await?
                .modified()?
                .elapsed()
                .unwrap_or_default();
            if !known.contains(&name) && age >= min_age {
                tokio::fs::remove_file(entry.path()).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Drops chunked uploads nobody finished. A day is long enough to resume.
    pub async fn sweep_incomplete(&self) -> anyhow::Result<usize> {
        let ids: Vec<String> = sqlx::query_scalar(
            "DELETE FROM files WHERE complete = 0 \
             AND created_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-1 day') RETURNING id",
        )
        .fetch_all(&self.pool)
        .await?;
        for id in &ids {
            self.remove(id).await?;
        }
        Ok(ids.len())
    }

    /// Files a chat is showing, including the PDF beside a made document.
    pub async fn chat_files(&self, chat: &str) -> anyhow::Result<Vec<String>> {
        sqlx::query_scalar(
            "WITH shown AS (SELECT mi.file_id AS id FROM message_images mi \
             JOIN messages m ON m.id = mi.message_id WHERE m.chat_id = ?) \
             SELECT id FROM shown \
             UNION \
             SELECT d.pdf_id FROM made_documents d \
             WHERE d.file_id IN (SELECT id FROM shown) AND d.pdf_id IS NOT NULL",
        )
        .bind(chat)
        .fetch_all(&self.pool)
        .await
        .map_err(Into::into)
    }

    /// Deletes `ids` once no chat, project or kept version still uses them.
    pub async fn drop_unused(&self, ids: &[String]) -> anyhow::Result<usize> {
        let mut removed = 0;
        for id in ids {
            if self.drop_one_unused(id).await? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    async fn drop_one_unused(&self, id: &str) -> anyhow::Result<bool> {
        let gone = sqlx::query(
            "DELETE FROM files WHERE id = ? \
             AND NOT EXISTS (SELECT 1 FROM message_images WHERE file_id = ?) \
             AND NOT EXISTS (SELECT 1 FROM project_files WHERE file_id = ?) \
             AND NOT EXISTS (SELECT 1 FROM project_file_versions WHERE file_id = ?) \
             AND NOT EXISTS ( \
                 SELECT 1 FROM made_documents d \
                 JOIN message_images mi ON mi.file_id = d.file_id \
                 WHERE d.pdf_id = ?)",
        )
        .bind(id)
        .bind(id)
        .bind(id)
        .bind(id)
        .bind(id)
        .execute(&self.pool)
        .await?;
        if gone.rows_affected() == 0 {
            return Ok(false);
        }
        self.remove(id).await?;
        Ok(true)
    }

    /// Drops generated downloads past `ttl_days`, then the oldest until the
    /// account is within `cap_bytes`. When the disk is past the health warning,
    /// keeps dropping the oldest until it is not, or until only project files
    /// remain.
    pub async fn sweep_generated(&self, ttl_days: i64, cap_bytes: i64) -> anyhow::Result<usize> {
        let mut removed = 0;
        let expired: Vec<String> = sqlx::query_scalar(
            "SELECT f.id FROM files f \
             WHERE f.kind = 'generated' \
             AND f.created_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ? || ' days') \
             AND NOT EXISTS (SELECT 1 FROM project_files p WHERE p.file_id = f.id) \
             AND NOT EXISTS (SELECT 1 FROM project_file_versions v WHERE v.file_id = f.id)",
        )
        .bind(ttl_days)
        .fetch_all(&self.pool)
        .await?;
        for id in expired {
            if self.delete_generated(&id).await? {
                removed += 1;
            }
        }
        removed += self.enforce_generated_cap(cap_bytes).await?;
        removed += self.relieve_disk().await?;
        Ok(removed)
    }

    async fn delete_generated(&self, id: &str) -> anyhow::Result<bool> {
        let pdf: Option<String> =
            sqlx::query_scalar("SELECT pdf_id FROM made_documents WHERE file_id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        let gone = sqlx::query(
            "DELETE FROM files WHERE id = ? AND kind = 'generated' \
             AND NOT EXISTS (SELECT 1 FROM project_files WHERE file_id = ?) \
             AND NOT EXISTS (SELECT 1 FROM project_file_versions WHERE file_id = ?)",
        )
        .bind(id)
        .bind(id)
        .bind(id)
        .execute(&self.pool)
        .await?;
        if gone.rows_affected() == 0 {
            return Ok(false);
        }
        self.remove(id).await?;
        if let Some(pdf) = pdf {
            let _ = self.drop_one_unused(&pdf).await?;
        }
        Ok(true)
    }

    async fn enforce_generated_cap(&self, cap: i64) -> anyhow::Result<usize> {
        let users: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM files WHERE kind = 'generated' GROUP BY user_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut removed = 0;
        for user in users {
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT f.id, f.bytes FROM files f \
                 WHERE f.user_id = ? AND f.kind = 'generated' \
                 AND NOT EXISTS (SELECT 1 FROM project_files p WHERE p.file_id = f.id) \
                 AND NOT EXISTS (SELECT 1 FROM project_file_versions v WHERE v.file_id = f.id) \
                 ORDER BY f.created_at ASC",
            )
            .bind(&user)
            .fetch_all(&self.pool)
            .await?;
            let mut total: i64 = rows.iter().map(|(_, bytes)| *bytes).sum();
            for (id, bytes) in rows {
                if total <= cap {
                    break;
                }
                if self.delete_generated(&id).await? {
                    total -= bytes;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    async fn relieve_disk(&self) -> anyhow::Result<usize> {
        let mut removed = 0;
        for _ in 0..10_000 {
            let Some(usage) = crate::disk::usage(&self.dir) else {
                break;
            };
            if !usage.warns() {
                break;
            }
            if removed == 0 {
                tracing::warn!(
                    percent = usage.used_percent,
                    "disk is nearly full; dropping oldest generated files"
                );
            }
            let oldest: Option<String> = sqlx::query_scalar(
                "SELECT f.id FROM files f \
                 WHERE f.kind = 'generated' \
                 AND NOT EXISTS (SELECT 1 FROM project_files p WHERE p.file_id = f.id) \
                 AND NOT EXISTS (SELECT 1 FROM project_file_versions v WHERE v.file_id = f.id) \
                 ORDER BY f.created_at ASC LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?;
            let Some(id) = oldest else { break };
            if !self.delete_generated(&id).await? {
                break;
            }
            removed += 1;
        }
        Ok(removed)
    }
}

/// The image type from the bytes themselves, not from what the client claimed.
pub const DEFAULT_IMAGE_MODEL: &str = "gemini-nano-banana-2.1";
const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1/models";

/// Google's Gemini image model, which draws from a prompt or changes a photo.
pub struct Painter {
    client: reqwest::Client,
    endpoint: String,
    key: String,
}

impl Painter {
    pub fn new(key: String, model: &str) -> Self {
        Self::with_endpoint(format!("{GEMINI_BASE}/{model}:generateContent"), key)
    }

    pub fn with_endpoint(endpoint: String, key: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and an agent builds");
        Self {
            client,
            endpoint,
            key,
        }
    }

    /// A new picture, or `source` (its media type and bytes) changed as `prompt`
    /// says. Returns the image's media type and bytes.
    pub async fn paint(
        &self,
        prompt: &str,
        source: Option<(&str, &[u8])>,
    ) -> anyhow::Result<(&'static str, Vec<u8>)> {
        let mut parts = vec![json!({ "text": prompt })];
        if let Some((media_type, bytes)) = source {
            parts.push(json!({
                "inline_data": { "mime_type": media_type, "data": STANDARD.encode(bytes) }
            }));
        }
        let body = json!({
            "contents": [{ "role": "user", "parts": parts }],
            "generationConfig": {
                "responseModalities": ["IMAGE"],
                "imageConfig": { "imageSize": "1K" }
            }
        });
        let response = self
            .client
            .post(&self.endpoint)
            .header("x-goog-api-key", &self.key)
            .json(&body)
            .send()
            .await
            .context("the image service could not be reached")?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .context("the image service replied oddly")?;
        // Google's 429 text invites the model to invent a wait; say only what is known.
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            bail!(
                "drawing is not available right now: the image service refused for lack of quota. \
                 Tell the person the picture could not be made and to try again later; do not \
                 guess when it will work"
            );
        }
        if !status.is_success() {
            let message = reply["error"]["message"].as_str().unwrap_or("no message");
            bail!("the image service refused ({status}): {message}");
        }
        let parts = reply["candidates"][0]["content"]["parts"].as_array();
        let Some(data) = parts.and_then(|parts| {
            parts.iter().find_map(|part| {
                let inline = part.get("inlineData").or_else(|| part.get("inline_data"))?;
                inline["data"].as_str()
            })
        }) else {
            // A refused prompt comes back as a finish reason and no picture.
            let reason = reply["candidates"][0]["finishReason"]
                .as_str()
                .or_else(|| reply["promptFeedback"]["blockReason"].as_str())
                .unwrap_or("none given");
            bail!("the image service drew nothing (reason: {reason}); try a different description");
        };
        let bytes = STANDARD
            .decode(data)
            .context("the image service returned a broken image")?;
        let media_type =
            sniff(&bytes).context("the image service returned something that is not an image")?;
        Ok((media_type, bytes))
    }
}

pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// [`sniff_document`] for a file on disk. The bytes are not held: a window
/// slides through the file, and Word still wins over a chart's workbook.
pub async fn sniff_file(
    path: &std::path::Path,
    name: &str,
) -> anyhow::Result<Option<&'static str>> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut buf = vec![0_u8; 64 * 1024];
    let mut overlap = Vec::<u8>::new();
    let mut word = false;
    let mut ppt = false;
    let mut xl = false;
    let mut ods = false;
    let mut ole_word = false;
    let mut ole_ppt = false;
    let mut ole_book = false;
    let mut saw_nul = false;
    let mut first = true;
    let word_name = utf16_name("WordDocument");
    let ppt_name = utf16_name("PowerPoint Document");
    let book_name = utf16_name("Workbook");
    let book_old = utf16_name("Book");
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if buf[..n].contains(&0) {
            saw_nul = true;
        }
        if first {
            first = false;
            // The whole file fitted in the window, so the in-memory sniffers decide.
            if n < buf.len() {
                if let Some(kind) = sniff(&buf[..n]) {
                    return Ok(Some(kind));
                }
                return Ok(sniff_document(&buf[..n], name));
            }
            if let Some(kind) = sniff(&buf[..n]) {
                return Ok(Some(kind));
            }
            if buf[..n].starts_with(b"%PDF-") {
                return Ok(Some(PDF));
            }
            if let Some(kind) = sniff_head(&buf[..n]) {
                return Ok(Some(kind));
            }
        }
        let mut window = std::mem::take(&mut overlap);
        window.extend_from_slice(&buf[..n]);
        ods |= contains(
            &window,
            b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet",
        );
        word |= contains(&window, b"word/document.xml");
        ppt |= contains(&window, b"ppt/presentation.xml");
        xl |= contains(&window, b"xl/workbook.xml");
        ole_word |= contains(&window, &word_name);
        ole_ppt |= contains(&window, &ppt_name);
        ole_book |= contains(&window, &book_name) || contains(&window, &book_old);
        let keep = 80;
        overlap = if window.len() > keep {
            window[window.len() - keep..].to_vec()
        } else {
            window
        };
        if word {
            return Ok(Some(crate::docs::DOCX));
        }
    }
    if ods {
        return Ok(Some(crate::docs::ODS));
    }
    if ppt {
        return Ok(Some(crate::docs::PPTX));
    }
    if xl {
        return Ok(Some(crate::docs::XLSX));
    }
    if ole_word {
        return Ok(Some(crate::docs::DOC));
    }
    if ole_ppt {
        return Ok(Some(crate::docs::PPT));
    }
    if ole_book {
        return Ok(Some(crate::docs::XLS));
    }
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    if !saw_nul && ext.as_deref() == Some("csv") {
        return Ok(Some(crate::docs::CSV));
    }
    if !saw_nul && ext.as_deref() == Some("xls") {
        return Ok(Some(crate::docs::XLS));
    }
    if !saw_nul && let Some(kind) = text_by_name(ext.as_deref()) {
        return Ok(Some(kind));
    }
    Ok(None)
}

/// Kinds that say what they are in their first bytes: an `OpenDocument` file
/// or an e-book opens with its type, stored uncompressed, and RTF with `{\rtf`.
fn sniff_head(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"{\\rtf") {
        return Some(crate::docs::RTF);
    }
    if let Some(kind) = sniff_recording(bytes) {
        return Some(kind);
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        return None;
    }
    let typed = bytes.get(30..)?.strip_prefix(b"mimetype")?;
    [
        crate::docs::ODS,
        crate::docs::ODT,
        crate::docs::ODP,
        crate::docs::EPUB,
    ]
    .into_iter()
    .find(|kind| typed.starts_with(kind.as_bytes()))
}

/// An audio or video recording, which a project transcribes.
fn sniff_recording(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [b'I', b'D', b'3', ..] => Some("audio/mpeg"),
        // ADTS AAC has layer bits 00, MPEG audio does not.
        [0xFF, b, ..] if b & 0xF6 == 0xF0 => Some("audio/aac"),
        [0xFF, b, ..] if b & 0xE0 == 0xE0 && b & 0x06 != 0 => Some("audio/mpeg"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'A',
            b'V',
            b'E',
            ..,
        ] => Some("audio/wav"),
        [b'O', b'g', b'g', b'S', ..] => Some("audio/ogg"),
        [b'f', b'L', b'a', b'C', ..] => Some("audio/flac"),
        [0x1A, 0x45, 0xDF, 0xA3, ..] => Some("audio/webm"),
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] => match brand.get(..4)? {
            b"M4A " | b"M4B " => Some("audio/mp4"),
            // HEIC and AVIF photos are ftyp boxes too, so only video brands count.
            b"isom" | b"iso2" | b"iso5" | b"mp41" | b"mp42" | b"avc1" | b"dash" | b"MSNV"
            | b"3gp4" | b"3gp5" | b"qt  " => Some("video/mp4"),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a project file is a recording, read by transcribing it.
pub fn is_recording(media_type: &str) -> bool {
    media_type.starts_with("audio/") || media_type.starts_with("video/")
}

/// Plain text has no signature, so its name says what it is.
fn text_by_name(ext: Option<&str>) -> Option<&'static str> {
    match ext? {
        "txt" | "text" => Some(crate::docs::TXT),
        "md" | "markdown" => Some(crate::docs::MD),
        "html" | "htm" => Some(crate::docs::HTML),
        _ => None,
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn utf16_name(name: &str) -> Vec<u8> {
    name.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A PDF, Word, `PowerPoint`, Excel or `OpenDocument` spreadsheet from the
/// bytes, or a CSV from its name, since plain text has no signature. Office
/// files are zips told apart by the part each must hold; Word is looked for
/// first, as a chart in a document carries a workbook of its own.
pub fn sniff_document(bytes: &[u8], name: &str) -> Option<&'static str> {
    let holds = |part: &[u8]| bytes.windows(part.len()).any(|w| w == part);
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    if bytes.starts_with(b"%PDF-") {
        return Some(PDF);
    }
    if let Some(kind) = sniff_head(bytes) {
        return Some(kind);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return if holds(b"word/document.xml") {
            Some(crate::docs::DOCX)
        } else if holds(b"ppt/presentation.xml") {
            Some(crate::docs::PPTX)
        } else if holds(b"xl/workbook.xml") {
            Some(crate::docs::XLSX)
        } else {
            None
        };
    }
    // Old Office files share one container; a workbook is a stream by that name.
    if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        let stream =
            |name: &str| -> Vec<u8> { name.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        if holds(&stream("WordDocument")) {
            return Some(crate::docs::DOC);
        }
        if holds(&stream("PowerPoint Document")) {
            return Some(crate::docs::PPT);
        }
        let workbook = holds(&stream("Workbook")) || holds(&stream("Book"));
        return workbook.then_some(crate::docs::XLS);
    }
    let text = !bytes.contains(&0);
    if ext.as_deref() == Some("csv") {
        return text.then_some(crate::docs::CSV);
    }
    if let Some(kind) = text_by_name(ext.as_deref()) {
        return text.then_some(kind);
    }
    // Banks and accounting programs save HTML or XML tables as .xls, which Excel opens.
    (ext.as_deref() == Some("xls") && text).then_some(crate::docs::XLS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_by_magic_bytes() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<svg"), None);
        assert_eq!(sniff(b"GIF89a"), None);
    }

    #[test]
    fn documents_are_pdfs_office_files_and_csv() {
        use crate::docs::{CSV, DOCX, PPTX, XLSX};
        assert_eq!(sniff_document(b"%PDF-1.7 ...", "a.pdf"), Some(PDF));
        assert_eq!(
            sniff_document(b"PK\x03\x04....word/document.xml....", "a.docx"),
            Some(DOCX)
        );
        assert_eq!(
            sniff_document(
                b"PK\x03\x04..word/document.xml..xl/workbook.xml..",
                "chart.docx"
            ),
            Some(DOCX)
        );
        assert_eq!(
            sniff_document(b"PK\x03\x04....ppt/presentation.xml....", "a.pptx"),
            Some(PPTX)
        );
        assert_eq!(
            sniff_document(b"PK\x03\x04....xl/workbook.xml....", "a.xlsx"),
            Some(XLSX)
        );
        assert_eq!(sniff_document(b"PK\x03\x04....other....", "a.zip"), None);
        assert_eq!(
            sniff_document("Име;Сума\n".as_bytes(), "Сметки.CSV"),
            Some(CSV)
        );
        assert_eq!(sniff_document(b"a,b\0", "a.csv"), None);
        assert_eq!(sniff_document(b"a,b\n", "a.txt"), Some(crate::docs::TXT));
        assert_eq!(
            sniff_document("# Бележки".as_bytes(), "a.MD"),
            Some(crate::docs::MD)
        );
        assert_eq!(sniff_document(b"a\0b", "a.txt"), None);
        assert_eq!(
            sniff_document(b"{\\rtf1\\ansi x}", "a.rtf"),
            Some(crate::docs::RTF)
        );
        assert_eq!(sniff_document(b"\xD0\xCF\x11\xE0 old .doc", "a.doc"), None);
    }

    #[test]
    fn old_excel_and_opendocument_spreadsheets() {
        use crate::docs::{ODS, XLS};
        let ole = |streams: &[&str]| {
            let mut bytes = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1....".to_vec();
            for s in streams {
                bytes.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
                bytes.extend([0, 0]);
            }
            bytes
        };
        assert_eq!(sniff_document(&ole(&["Workbook"]), "a.xls"), Some(XLS));
        assert_eq!(sniff_document(&ole(&["Book"]), "old"), Some(XLS));
        assert_eq!(
            sniff_document(&ole(&["WordDocument", "Workbook"]), "a.doc"),
            Some(crate::docs::DOC)
        );
        assert_eq!(
            sniff_document(&ole(&["PowerPoint Document"]), "a.ppt"),
            Some(crate::docs::PPT)
        );
        let zip = |kind: &str| {
            let mut bytes = b"PK\x03\x04".to_vec();
            bytes.extend([0; 26]);
            bytes.extend(format!("mimetypeapplication/vnd.oasis.opendocument.{kind}PK").bytes());
            bytes
        };
        assert_eq!(sniff_document(&zip("spreadsheet"), "a.ods"), Some(ODS));
        assert_eq!(
            sniff_document(&zip("text"), "a.odt"),
            Some(crate::docs::ODT)
        );
        assert_eq!(
            sniff_document(&zip("presentation"), "a.odp"),
            Some(crate::docs::ODP)
        );
        let mut epub = b"PK\x03\x04".to_vec();
        epub.extend([0; 26]);
        epub.extend(b"mimetypeapplication/epub+zipPK");
        assert_eq!(sniff_document(&epub, "book.epub"), Some(crate::docs::EPUB));
        assert_eq!(
            sniff_document(b"<html><table><tr><td>1</td></tr></table>", "Bank.XLS"),
            Some(XLS)
        );
        assert_eq!(sniff_document(b"<html>", "a.htm"), Some(crate::docs::HTML));
        assert_eq!(sniff_document(b"a\0b", "a.xls"), None);
    }

    #[test]
    fn recordings_are_told_from_photos() {
        assert_eq!(sniff_document(b"ID3\x04\0\0", "a"), Some("audio/mpeg"));
        assert_eq!(sniff_document(b"\xFF\xFB\x90\x64", "a"), Some("audio/mpeg"));
        assert_eq!(sniff_document(b"\xFF\xF1\x50\x80", "a"), Some("audio/aac"));
        assert_eq!(
            sniff_document(b"RIFF\x24\0\0\0WAVEfmt ", "a"),
            Some("audio/wav")
        );
        assert_eq!(
            sniff_document(b"\0\0\0\x20ftypM4A \0\0\0\0", "a"),
            Some("audio/mp4")
        );
        assert_eq!(
            sniff_document(b"\0\0\0\x20ftypisom\0\0\0\0", "a"),
            Some("video/mp4")
        );
        assert_eq!(sniff_document(b"\0\0\0\x18ftypheic\0\0", "a.heic"), None);
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0"), Some("image/jpeg"));
        assert!(is_recording("audio/ogg") && !is_recording("text/plain"));
    }

    async fn temp_files() -> (std::path::PathBuf, sqlx::SqlitePool, Store) {
        let root = std::env::temp_dir().join(format!("dancho-files-{}", crate::db::new_id()));
        let db = root.join("t.sqlite");
        std::fs::create_dir_all(&root).unwrap();
        let pool = crate::db::open(db.to_str().unwrap()).await.unwrap();
        let store = Store::new(root.join("files"), pool.clone(), None).unwrap();
        (root, pool, store)
    }

    #[tokio::test]
    async fn generated_downloads_expire_unless_a_project_kept_them() {
        let (root, pool, store) = temp_files().await;
        let user = crate::db::LOCAL_USER;
        let old = store
            .save(
                user,
                "generated",
                "application/pdf",
                b"old-pdf",
                Some("Old"),
            )
            .await
            .unwrap();
        let kept = store
            .save(
                user,
                "generated",
                crate::docs::DOCX,
                b"kept-doc",
                Some("Kept"),
            )
            .await
            .unwrap();
        let in_project = store
            .save(user, "generated", "application/pdf", b"book", Some("Book"))
            .await
            .unwrap();
        for id in [&old.id, &in_project.id] {
            sqlx::query(
                "UPDATE files SET created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-30 days') WHERE id = ?",
            )
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ('p', ?, 'Course')")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO project_files (project_id, file_id, name, text) VALUES ('p', ?, 'Book.pdf', '')",
        )
        .bind(&in_project.id)
        .execute(&pool)
        .await
        .unwrap();
        let removed = store
            .sweep_generated(GENERATED_TTL_DAYS, GENERATED_CAP_BYTES)
            .await
            .unwrap();
        assert_eq!(removed, 1);
        assert!(!store.path(&old.id).exists());
        assert!(store.path(&kept.id).exists());
        assert!(store.path(&in_project.id).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn generated_downloads_stay_under_the_cap_and_leave_with_the_chat() {
        let (root, pool, store) = temp_files().await;
        let user = crate::db::LOCAL_USER;
        let mut made = Vec::new();
        for index in 0..3 {
            let file = store
                .save(user, "generated", crate::docs::DOCX, &[b'x'; 40], Some("T"))
                .await
                .unwrap();
            sqlx::query("UPDATE files SET created_at = ? WHERE id = ?")
                .bind(format!("2026-02-0{}T00:00:00.000Z", index + 1))
                .bind(&file.id)
                .execute(&pool)
                .await
                .unwrap();
            made.push(file);
        }
        assert!(store.sweep_generated(1_000, 50).await.unwrap() >= 2);
        assert!(!store.path(&made[0].id).exists());
        assert!(store.path(&made[2].id).exists());

        sqlx::query("INSERT INTO chats (id, user_id, title) VALUES ('c', ?, 'Chat')")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO messages (id, chat_id, role, content) VALUES ('m', 'c', 'assistant', 'here')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO message_images (message_id, file_id, position) VALUES ('m', ?, 0)",
        )
        .bind(&made[2].id)
        .execute(&pool)
        .await
        .unwrap();
        let linked = store.chat_files("c").await.unwrap();
        assert_eq!(linked, vec![made[2].id.clone()]);
        sqlx::query("DELETE FROM chats WHERE id = 'c'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(store.drop_unused(&linked).await.unwrap(), 1);
        assert!(!store.path(&made[2].id).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

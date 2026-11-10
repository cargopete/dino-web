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
pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;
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
}

pub struct StoredFile {
    pub user_id: String,
    pub kind: String,
    pub media_type: String,
    pub prompt: Option<String>,
    pub bytes: Vec<u8>,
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

    pub async fn load(&self, id: &str) -> anyhow::Result<Option<StoredFile>> {
        let row: Option<(String, String, String, Option<String>)> =
            sqlx::query_as("SELECT user_id, kind, media_type, prompt FROM files WHERE id = ?")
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
    if bytes.starts_with(b"PK\x03\x04") {
        // An OpenDocument zip opens with its type, stored uncompressed.
        if bytes.get(30..).is_some_and(|b| {
            b.starts_with(b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet")
        }) {
            return Some(crate::docs::ODS);
        }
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
        let other = holds(&stream("WordDocument")) || holds(&stream("PowerPoint Document"));
        let workbook = holds(&stream("Workbook")) || holds(&stream("Book"));
        return (workbook && !other).then_some(crate::docs::XLS);
    }
    let text = !bytes.contains(&0);
    if ext.as_deref() == Some("csv") {
        return text.then_some(crate::docs::CSV);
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
        assert_eq!(sniff_document(b"a,b\n", "a.txt"), None);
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
            None
        );
        assert_eq!(
            sniff_document(&ole(&["PowerPoint Document"]), "a.ppt"),
            None
        );
        let zip = |kind: &str| {
            let mut bytes = b"PK\x03\x04".to_vec();
            bytes.extend([0; 26]);
            bytes.extend(format!("mimetypeapplication/vnd.oasis.opendocument.{kind}PK").bytes());
            bytes
        };
        assert_eq!(sniff_document(&zip("spreadsheet"), "a.ods"), Some(ODS));
        assert_eq!(sniff_document(&zip("text"), "a.odt"), None);
        assert_eq!(
            sniff_document(b"<html><table><tr><td>1</td></tr></table>", "Bank.XLS"),
            Some(XLS)
        );
        assert_eq!(sniff_document(b"<html>", "a.htm"), None);
        assert_eq!(sniff_document(b"a\0b", "a.xls"), None);
    }
}

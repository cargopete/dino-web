//! Photos people send, images dancho draws, and the API that draws them.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;

use crate::db;

pub const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;
pub const PDF: &str = "application/pdf";
const MAX_GENERATED_BYTES: usize = 20 * 1024 * 1024;
const IMAGE_MODEL: &str = "qwen-image-3.0-pro";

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

/// A PDF or a Word file, from the bytes. A `.docx` is a zip holding
/// `word/document.xml`; other zips (`.xlsx`, `.pptx`) are not documents here.
pub fn sniff_document(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"%PDF-") {
        return Some(PDF);
    }
    let zip = bytes.starts_with(b"PK\x03\x04");
    let word = bytes.windows(17).any(|w| w == b"word/document.xml");
    (zip && word).then_some(crate::docs::DOCX)
}

pub fn data_url(media_type: &str, bytes: &[u8]) -> String {
    format!("data:{media_type};base64,{}", STANDARD.encode(bytes))
}

/// Alibaba's image model, through the native multimodal endpoint.
pub struct Painter {
    client: reqwest::Client,
    endpoint: String,
    key: String,
}

impl Painter {
    pub fn new(native_base: &str, key: String) -> Self {
        Self::with_endpoint(
            format!("{native_base}/api/v1/services/aigc/multimodal-generation/generation"),
            key,
        )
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

    /// A new picture, or `source` changed as `prompt` says. Returns PNG bytes.
    pub async fn paint(&self, prompt: &str, source: Option<&str>) -> anyhow::Result<Vec<u8>> {
        let mut content = Vec::new();
        if let Some(image) = source {
            content.push(json!({ "image": image }));
        }
        content.push(json!({ "text": prompt }));
        let mut body = json!({
            "model": IMAGE_MODEL,
            "input": { "messages": [{ "role": "user", "content": content }] },
        });
        if source.is_none() {
            body["parameters"] = json!({ "size": "1024*1024" });
        }
        let response = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.key)
            .json(&body)
            .send()
            .await
            .context("the image service could not be reached")?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .context("the image service replied oddly")?;
        if !status.is_success() {
            let message = reply["message"].as_str().unwrap_or("no message");
            bail!("the image service refused ({status}): {message}");
        }
        let url = reply["output"]["choices"][0]["message"]["content"]
            .as_array()
            .and_then(|parts| parts.iter().find_map(|part| part["image"].as_str()))
            .context("the image service returned no image")?;
        self.download(url).await
    }

    async fn download(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        let response = self.client.get(url).send().await?.error_for_status()?;
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk?);
            if bytes.len() > MAX_GENERATED_BYTES {
                bail!("the generated image is larger than expected");
            }
        }
        if sniff(&bytes).is_none() {
            bail!("the image service returned something that is not an image");
        }
        Ok(bytes)
    }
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
    fn documents_are_pdfs_and_word_files_only() {
        assert_eq!(sniff_document(b"%PDF-1.7 ..."), Some(PDF));
        assert_eq!(
            sniff_document(b"PK\x03\x04....word/document.xml...."),
            Some(crate::docs::DOCX)
        );
        assert_eq!(sniff_document(b"PK\x03\x04....xl/workbook.xml...."), None);
        assert_eq!(sniff_document(b"\xD0\xCF\x11\xE0 old .doc"), None);
    }
}

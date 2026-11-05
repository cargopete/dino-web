//! Photos people send and files dancho makes, kept on disk.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use serde::Serialize;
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

/// A PDF, Word, `PowerPoint` or Excel file from the bytes, or a CSV from its
/// name, since plain text has no signature. Office files are zips told apart
/// by the part each must hold; Word is looked for first, as a chart in a
/// document carries a workbook of its own.
pub fn sniff_document(bytes: &[u8], name: &str) -> Option<&'static str> {
    if bytes.starts_with(b"%PDF-") {
        return Some(PDF);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let holds = |part: &[u8]| bytes.windows(part.len()).any(|w| w == part);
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
    let csv = name.to_lowercase().ends_with(".csv");
    (csv && !bytes.contains(&0)).then_some(crate::docs::CSV)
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
}

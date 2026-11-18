//! Documents, slide decks and spreadsheets, built by `deploy/docgen.py` from an outline the
//! model writes. python-docx and python-pptx are far ahead of anything in Rust.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

pub const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub const PPTX: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const CSV: &str = "text/csv";
pub const XLS: &str = "application/vnd.ms-excel";
pub const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_BYTES: u64 = 30 * 1024 * 1024;

/// The command that runs the generator, split on whitespace, as configured.
pub struct DocGen {
    program: String,
    args: Vec<String>,
}

impl DocGen {
    pub fn parse(command: &str) -> Option<Self> {
        let mut parts = command.split_whitespace().map(str::to_owned);
        Some(Self {
            program: parts.next()?,
            args: parts.collect(),
        })
    }

    /// Runs the generator on `spec` and returns the file's bytes.
    pub async fn build(&self, spec: &Value) -> anyhow::Result<Vec<u8>> {
        let out: PathBuf = std::env::temp_dir().join(format!("dancho-doc-{}", crate::db::new_id()));
        let mut child = tokio::process::Command::new(&self.program)
            .args(&self.args)
            .arg(&out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("the document generator could not be started")?;
        let mut stdin = child.stdin.take().context("no stdin for the generator")?;
        stdin.write_all(spec.to_string().as_bytes()).await?;
        drop(stdin);
        let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
            .await
            .context("the document took too long to build")??;
        let result = async {
            if !output.status.success() {
                let said = String::from_utf8_lossy(&output.stderr);
                let last = said.lines().last().unwrap_or("no message");
                bail!("the document could not be built: {last}");
            }
            if tokio::fs::metadata(&out).await?.len() > MAX_BYTES {
                bail!("the document came out larger than expected");
            }
            Ok(tokio::fs::read(&out).await?)
        }
        .await;
        let _ = tokio::fs::remove_file(&out).await;
        result
    }
}

/// Reads the text out of a document with `deploy/extract.py`.
pub struct Extractor {
    program: String,
    args: Vec<String>,
}

/// About 15,000 tokens of text per file: enough for a contract or a CV, not a book.
pub const MAX_TEXT_CHARS: usize = 50_000;

impl Extractor {
    pub fn parse(command: &str) -> Option<Self> {
        let mut parts = command.split_whitespace().map(str::to_owned);
        Some(Self {
            program: parts.next()?,
            args: parts.collect(),
        })
    }

    /// The file's text, cut to [`MAX_TEXT_CHARS`], and whether it was cut.
    pub async fn text(
        &self,
        path: &std::path::Path,
        media_type: &str,
    ) -> anyhow::Result<(String, bool)> {
        self.text_up_to(path, media_type, MAX_TEXT_CHARS).await
    }

    /// The file's text, cut to `limit` characters, and whether it was cut.
    ///
    /// A message attachment. A project file is read by [`Self::spawn_stream`]
    /// instead, with no limit on how long the whole file may take.
    pub async fn text_up_to(
        &self,
        path: &std::path::Path,
        media_type: &str,
        limit: usize,
    ) -> anyhow::Result<(String, bool)> {
        let child = self.spawn(path, media_type, false)?;
        let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
            .await
            .context("reading the file took too long")??;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            bail!(
                "{}",
                said.lines().last().unwrap_or("the file could not be read")
            );
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let cut = text.chars().count() > limit;
        Ok((text.chars().take(limit).collect(), cut))
    }

    /// Starts the reader. `stream` asks it to print one JSON event per page as
    /// it goes (`--stream`); an older reader ignores the flag and prints the
    /// text at the end, which the caller still accepts.
    pub fn spawn(
        &self,
        path: &std::path::Path,
        media_type: &str,
        stream: bool,
    ) -> anyhow::Result<tokio::process::Child> {
        let mut command = tokio::process::Command::new(&self.program);
        command
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if stream {
            command.arg("--stream");
        }
        command
            .spawn()
            .context("the file reader could not be started")
    }
}

/// What a download is called: the title, made safe for a filename.
pub fn filename(title: &str, media_type: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let stem: String = stem.chars().take(80).collect();
    let stem = if stem.is_empty() {
        "dancho".to_owned()
    } else {
        stem
    };
    format!("{stem}.{}", extension(media_type))
}

pub fn extension(media_type: &str) -> &'static str {
    match media_type {
        DOCX => "docx",
        PPTX => "pptx",
        XLSX => "xlsx",
        CSV => "csv",
        XLS => "xls",
        ODS => "ods",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        _ => "png",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_keep_cyrillic_and_drop_the_rest() {
        assert_eq!(
            filename("Писмо до общината: ремонт/улица", DOCX),
            "Писмо до общината ремонт улица.docx"
        );
        assert_eq!(filename("../../etc", PPTX), "etc.pptx");
        assert_eq!(filename("", DOCX), "dancho.docx");
    }
}

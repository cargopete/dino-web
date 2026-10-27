//! Documents and slide decks, built by `deploy/docgen.py` from an outline the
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
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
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

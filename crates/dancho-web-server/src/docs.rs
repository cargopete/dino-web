//! Documents, slide decks and spreadsheets, built by `deploy/docgen.py` from an outline the
//! model writes. python-docx and python-pptx are far ahead of anything in Rust.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use serde_json::Value;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;

pub const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub const PPTX: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const CSV: &str = "text/csv";
pub const XLS: &str = "application/vnd.ms-excel";
pub const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";
pub const ODT: &str = "application/vnd.oasis.opendocument.text";
pub const ODP: &str = "application/vnd.oasis.opendocument.presentation";
pub const EPUB: &str = "application/epub+zip";
pub const RTF: &str = "application/rtf";
pub const TXT: &str = "text/plain";
pub const MD: &str = "text/markdown";
pub const HTML: &str = "text/html";
pub const DOC: &str = "application/msword";
pub const PPT: &str = "application/vnd.ms-powerpoint";
/// Only ever unpacked into a project's files, never read as one.
pub const ZIP: &str = "application/zip";
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_BYTES: u64 = 30 * 1024 * 1024;
/// A reply as Word is text and equations; this is a long book's worth.
pub const MAX_REPLY_DOCX_BYTES: usize = 10 * 1024 * 1024;
/// A deck is turned into a PDF first, which takes `LibreOffice` a while.
const RENDER_TIMEOUT: Duration = Duration::from_secs(300);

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

    /// Runs the generator on `spec` and returns the file's bytes, and a PDF of
    /// it when `spec` asks for one.
    pub async fn build(&self, spec: &Value) -> anyhow::Result<Built> {
        let scratch = ScratchDir::new("dancho-doc-")?;
        let out = scratch.path.join("out");
        let pdf_out = scratch.path.join("out.pdf");
        let mut child = scratch
            .command(&self.program)
            .args(&self.args)
            .arg(&out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("the document generator could not be started")?;
        let mut stdin = child.stdin.take().context("no stdin for the generator")?;
        let wrote = stdin.write_all(spec.to_string().as_bytes()).await;
        drop(stdin);
        let output = wait_child(child, TIMEOUT, "the document took too long to build").await?;
        let mut said = String::from_utf8_lossy(&output.stderr).into_owned();
        if let Err(error) = &wrote {
            said.push('\n');
            said.push_str(&error.to_string());
        }
        if wrote.is_err() || !output.status.success() {
            return Err(build_error(&said));
        }
        if tokio::fs::metadata(&out).await?.len() > MAX_BYTES {
            bail!("the document came out larger than expected");
        }
        let bytes = tokio::fs::read(&out).await?;
        let pdf = if spec["pdf"].as_bool() == Some(true) {
            Some(match tokio::fs::read(&pdf_out).await {
                Ok(pdf) if pdf.len() as u64 <= MAX_BYTES => Ok(pdf),
                Ok(_) => Err("the PDF came out larger than expected".to_owned()),
                Err(_) => Err(said
                    .lines()
                    .rev()
                    .find_map(|line| line.strip_prefix("pdf failed: "))
                    .unwrap_or("no PDF was written")
                    .to_owned()),
            })
        } else {
            None
        };
        // `scratch` drops here, directory and both files with it.
        Ok(Built { bytes, pdf })
    }
}

impl DocGen {
    /// A PDF of a .docx the browser built from a reply, by `LibreOffice`.
    pub async fn pdf_of_docx(&self, docx: &[u8]) -> anyhow::Result<Vec<u8>> {
        // Each conversion is a whole LibreOffice process; a queue of them should not starve chat.
        static CONVERSIONS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let _turn = CONVERSIONS.acquire().await?;
        let scratch = ScratchDir::new("dancho-pdf-")?;
        let source = scratch.path.join("in.docx");
        let out = scratch.path.join("in.pdf");
        tokio::fs::write(&source, docx).await?;
        let mut child = scratch
            .command(&self.program)
            .args(&self.args)
            .arg(&out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("the document generator could not be started")?;
        let mut stdin = child.stdin.take().context("no stdin for the generator")?;
        let spec = serde_json::json!({ "kind": "pdf", "source": source });
        let wrote = stdin.write_all(spec.to_string().as_bytes()).await;
        drop(stdin);
        let output = wait_child(child, TIMEOUT, "the PDF took too long to make").await?;
        if let Err(error) = &wrote {
            let said = format!("{}\n{error}", String::from_utf8_lossy(&output.stderr));
            return Err(build_error(&said));
        }
        match tokio::fs::read(&out).await {
            Ok(pdf) if pdf.len() as u64 <= MAX_BYTES => Ok(pdf),
            Ok(_) => bail!("the PDF came out larger than expected"),
            Err(_) => {
                let said = String::from_utf8_lossy(&output.stderr);
                if os_error(&said) {
                    return Err(build_error(&said));
                }
                bail!(
                    "{}",
                    said.lines()
                        .rev()
                        .find_map(|line| line.strip_prefix("pdf failed: "))
                        .unwrap_or("no PDF was written")
                )
            }
        }
    }
}

/// A made file, and its PDF when one was asked for, or why there is none.
pub struct Built {
    pub bytes: Vec<u8>,
    pub pdf: Option<Result<Vec<u8>, String>>,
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
    pub async fn text_up_to(
        &self,
        path: &std::path::Path,
        media_type: &str,
        limit: usize,
    ) -> anyhow::Result<(String, bool)> {
        let scratch = ScratchDir::new("dancho-read-")?;
        let child = scratch
            .command(&self.program)
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("the file reader could not be started")?;
        let output = wait_child(child, TIMEOUT, "reading the file took too long").await?;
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

    /// The given pages (or slides) as PNGs (a photo as a JPEG), for a vision model. Pages the file
    /// does not have are left out.
    pub async fn render(
        &self,
        path: &std::path::Path,
        media_type: &str,
        pages: &[i64],
    ) -> anyhow::Result<Vec<(i64, Vec<u8>)>> {
        let scratch = ScratchDir::new("dancho-look-")?;
        let listed = pages
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let child = scratch
            .command(&self.program)
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .arg("render")
            .arg(&scratch.path)
            .arg(&listed)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("the page renderer could not be started")?;
        let output = wait_child(child, RENDER_TIMEOUT, "drawing the pages took too long").await?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            bail!(
                "{}",
                said.lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("the pages could not be drawn")
            );
        }
        let mut drawn = Vec::new();
        for &page in pages {
            for extension in ["png", "jpg"] {
                if let Ok(image) =
                    tokio::fs::read(scratch.path.join(format!("{page}.{extension}"))).await
                {
                    drawn.push((page, image));
                    break;
                }
            }
        }
        Ok(drawn)
    }

    /// Reads the file page by page. `on_page` sees each page as it is printed;
    /// returning `false` stops the read. There is no limit on the whole file:
    /// `idle` is how long one page may go without producing a line.
    pub async fn read_pages<F, Fut>(
        &self,
        path: &std::path::Path,
        media_type: &str,
        idle: Duration,
        mut on_page: F,
    ) -> anyhow::Result<()>
    where
        F: FnMut(PageUpdate) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<bool>>,
    {
        // Page images and a LibreOffice profile stay in here, and go when the
        // read does, including when a page's OCR is killed for taking too long.
        let scratch = ScratchDir::new("dancho-pages-")?;
        let mut child = scratch
            .command(&self.program)
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .arg("ocr")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("the file reader could not be started")?;
        let reader = child.id();
        let stdout = child
            .stdout
            .take()
            .context("no stdout from the file reader")?;
        let mut stderr = child
            .stderr
            .take()
            .context("no stderr from the file reader")?;
        let errors = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut stderr, &mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let mut parser = PageParser::default();
        let mut stopped = false;
        // Last, so a cancelled read kills the tree before the pipes close and
        // the child is reaped.
        let mut tree = TreeKill::new(reader);
        loop {
            let line = match tokio::time::timeout(idle, lines.next_line()).await {
                Err(_elapsed) => {
                    tree.kill();
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    let _ = errors.await;
                    bail!("reading a page took too long");
                }
                Ok(read) => read.context("the file reader stopped")?,
            };
            let Some(line) = line else { break };
            if let Some(update) = parser.push_line(&line)
                && !on_page(update).await?
            {
                stopped = true;
                break;
            }
        }
        if !stopped && let Some(update) = parser.finish() {
            let _ = on_page(update).await?;
        }
        if stopped {
            tree.kill();
            let _ = child.start_kill();
        }
        let status = child.wait().await;
        tree.disarm();
        let status = status.context("the file reader stopped")?;
        let said = errors.await.unwrap_or_default();
        if stopped {
            return Ok(());
        }
        if !status.success() {
            bail!(
                "{}",
                said.lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("the file could not be read")
            );
        }
        Ok(())
    }
}

/// What a student is told when a build hits an OS error such as a full disk.
/// The raw text stays in the log.
pub const BUILD_FAILED: &str = "The file couldn't be built. Please try again.";

/// Scratch left by a killed build or OCR. Young directories are a job that is
/// still running: a long book can take hours to read.
pub const SCRATCH_TTL: Duration = Duration::from_hours(12);

/// `detail` is a Python traceback or an `io::Error` display. Students see
/// [`BUILD_FAILED`] instead of either.
pub fn for_student(detail: &str) -> String {
    if os_error(detail) {
        BUILD_FAILED.to_owned()
    } else {
        detail.to_owned()
    }
}

fn os_error(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("no space left")
        || detail.contains("os error")
        || detail.contains("errno")
        || detail.contains("oserror")
        || detail.contains("disk quota exceeded")
}

fn build_error(stderr: &str) -> anyhow::Error {
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        tracing::error!("document build failed: {stderr}");
    }
    if os_error(stderr) {
        anyhow::anyhow!(BUILD_FAILED)
    } else {
        let last = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no message");
        anyhow::anyhow!("the document could not be built: {last}")
    }
}

/// A directory under the temp dir that a document or OCR job may fill.
/// Dropping it removes the directory. Jobs point `TMPDIR` here, so a page
/// image tesseract spills, or a `LibreOffice` profile, does not outlive the job.
struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    fn new(prefix: &str) -> anyhow::Result<Self> {
        let path = std::env::temp_dir().join(format!("{prefix}{}", crate::db::new_id()));
        std::fs::create_dir(&path).with_context(|| format!("creating {}", path.display()))?;
        Ok(Self { path })
    }

    fn command(&self, program: &str) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(program);
        command
            .env("TMPDIR", &self.path)
            .env("TEMP", &self.path)
            .env("TMP", &self.path)
            .env("XDG_CACHE_HOME", &self.path)
            .kill_on_drop(true);
        command
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Kills `pid` and every process still under it. `LibreOffice`'s `soffice.bin`
/// keeps writing after the launcher is killed; signalling the one pid leaves it.
struct TreeKill {
    pid: Option<u32>,
}

impl TreeKill {
    fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    fn disarm(&mut self) {
        self.pid = None;
    }

    fn kill(&mut self) {
        if let Some(pid) = self.pid.take() {
            kill_tree(pid);
        }
    }
}

impl Drop for TreeKill {
    fn drop(&mut self) {
        self.kill();
    }
}

fn kill_tree(pid: u32) {
    if pid <= 1 {
        return;
    }
    // Linux lists a process's children here until the parent is reaped, which
    // is still true while we hold the `Child`.
    let children =
        std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default();
    for word in children.split_whitespace() {
        if let Ok(child) = word.parse::<u32>() {
            kill_tree(child);
        }
    }
    let _ = std::process::Command::new("kill")
        .args(["-KILL", "--", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Waits for `child`. On timeout the whole process tree is killed before the
/// child is reaped, so its pid cannot be reused and then signalled.
async fn wait_child(
    child: tokio::process::Child,
    timeout: Duration,
    too_long: &'static str,
) -> anyhow::Result<std::process::Output> {
    let pid = child.id();
    let wait = child.wait_with_output();
    tokio::pin!(wait);
    // After `wait`, so cancelling this function kills the tree while the child
    // is still unreaped and its children are still listed under it.
    let mut tree = TreeKill::new(pid);
    tokio::select! {
        biased;
        output = &mut wait => {
            tree.disarm();
            output.context("the program stopped")
        }
        () = tokio::time::sleep(timeout) => {
            tree.kill();
            bail!("{too_long}");
        }
    }
}

/// Removes `dancho-*` files and directories in `dir` that have not been
/// touched for `min_age`. A job's own [`ScratchDir`] cleans up as it finishes;
/// this is for one the process did not get to drop.
pub fn sweep_scratch(dir: &std::path::Path, min_age: Duration) -> std::io::Result<usize> {
    let mut removed = 0;
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("dancho-") {
            continue;
        }
        let path = entry.path();
        // `DirEntry::metadata` follows links. A link named `dancho-*` must not
        // take its target with it.
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let age = metadata
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .unwrap_or_default();
        if age < min_age {
            continue;
        }
        let gone = if metadata.file_type().is_symlink() || !metadata.is_dir() {
            std::fs::remove_file(&path)
        } else {
            std::fs::remove_dir_all(&path)
        };
        if gone.is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// One page, slide or sheet as the reader prints it, or the whole file when it
/// has no such marks. An empty `block` is only the page count, before page one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageUpdate {
    pub total: Option<i64>,
    pub done: i64,
    pub kind: &'static str,
    pub block: String,
    /// The page's (or slide's) number in the file, when the reader marked one.
    pub number: Option<i64>,
    pub look: Look,
}

/// What a vision model could add to a page's text, as the reader marks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub figure: bool,
    pub maths: bool,
}

impl Look {
    pub fn any(self) -> bool {
        self.figure || self.maths
    }

    fn parse(line: &str) -> Option<Self> {
        let inner = line.trim().strip_prefix("[look:")?.strip_suffix(']')?;
        let mut look = Self::default();
        for word in inner.split(',').map(str::trim) {
            match word {
                "figure" => look.figure = true,
                "maths" => look.maths = true,
                _ => {}
            }
        }
        Some(look)
    }
}

#[derive(Default)]
struct PageParser {
    total: Option<i64>,
    done: i64,
    open: Option<OpenPage>,
    lead: String,
    marked: bool,
}

struct OpenPage {
    kind: &'static str,
    marker: String,
    number: i64,
    look: Look,
    body: String,
}

impl PageParser {
    fn push_line(&mut self, line: &str) -> Option<PageUpdate> {
        if let Some(total) = file_pages(line) {
            self.total = Some(total);
            return Some(self.note());
        }
        if let Some((kind, number, marker)) = page_marker(line) {
            self.marked = true;
            let update = self.take_open();
            self.open = Some(OpenPage {
                kind,
                marker,
                number,
                look: Look::default(),
                body: String::new(),
            });
            return update;
        }
        if let Some(open) = &mut self.open {
            if let Some(look) = Look::parse(line) {
                open.look = look;
                return None;
            }
            if !open.body.is_empty() {
                open.body.push('\n');
            }
            open.body.push_str(line);
        } else if !self.marked {
            if !self.lead.is_empty() {
                self.lead.push('\n');
            }
            self.lead.push_str(line);
        }
        None
    }

    fn finish(mut self) -> Option<PageUpdate> {
        if self.open.is_some() {
            return self.take_open();
        }
        if self.marked {
            return None;
        }
        let lead = self.lead.trim();
        if lead.is_empty() {
            return None;
        }
        self.done = 1;
        Some(PageUpdate {
            total: self.total,
            done: 1,
            kind: "text",
            block: format!("{lead}\n"),
            number: None,
            look: Look::default(),
        })
    }

    fn take_open(&mut self) -> Option<PageUpdate> {
        let open = self.open.take()?;
        self.done += 1;
        let body = open.body.trim_matches('\n');
        let block = if body.is_empty() {
            format!("{}\n", open.marker)
        } else {
            format!("{}\n{body}\n", open.marker)
        };
        Some(PageUpdate {
            total: self.total,
            done: self.done,
            kind: open.kind,
            block,
            number: Some(open.number),
            look: open.look,
        })
    }

    fn note(&self) -> PageUpdate {
        PageUpdate {
            total: self.total,
            done: self.done,
            kind: "text",
            block: String::new(),
            number: None,
            look: Look::default(),
        }
    }
}

fn file_pages(line: &str) -> Option<i64> {
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    inner.strip_prefix("file pages=")?.trim().parse().ok()
}

/// Whether the page was OCR'd, empty, or ordinary text, its number, and the marker line.
fn page_marker(line: &str) -> Option<(&'static str, i64, String)> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    let rest = inner
        .strip_prefix("page ")
        .or_else(|| inner.strip_prefix("slide "))
        .or_else(|| inner.strip_prefix("sheet "))?;
    let (number, note) = match rest.split_once(':') {
        Some((number, note)) => (number.trim(), note.trim()),
        None => (rest.trim(), ""),
    };
    let number = number.parse::<i64>().ok()?;
    // A printed page number may follow, as in `ocr, p. 35`.
    let kind = match note.split(',').next().map(str::trim) {
        Some("ocr") => "ocr",
        Some("no text") => "empty",
        _ => "text",
    };
    Some((kind, number, trimmed.to_owned()))
}

/// What a download is called: the title, made safe for a filename.
pub fn filename(title: &str, media_type: &str) -> String {
    let stem: String = title
        .chars()
        .fold(String::new(), |mut out, c| {
            match c {
                // Reserved in a name on Windows or macOS; a title's colon reads as a dash.
                ':' => out.push_str(" - "),
                '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' => out.push(' '),
                c if c.is_control() => out.push(' '),
                c => out.push(c),
            }
            out
        })
        .split_whitespace()
        .filter(|word| !word.chars().all(|c| c == '.'))
        .collect::<Vec<_>>()
        .join(" ");
    let stem: String = stem.chars().take(80).collect();
    let stem = stem.trim_matches(|c: char| c == '.' || c == '-' || c.is_whitespace());
    let stem = if stem.is_empty() { "dancho" } else { stem };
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
        ODT => "odt",
        ODP => "odp",
        EPUB => "epub",
        RTF => "rtf",
        TXT => "txt",
        HTML => "html",
        DOC => "doc",
        PPT => "ppt",
        ZIP => "zip",
        "audio/mpeg" => "mp3",
        "audio/aac" => "aac",
        "audio/mp4" => "m4a",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/webm" => "webm",
        "video/mp4" => "mp4",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "text/markdown" => "md",
        _ => "png",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_split_as_they_arrive() {
        let mut parser = PageParser::default();
        let head = parser.push_line("[file pages=3]").unwrap();
        assert_eq!(head.total, Some(3));
        assert!(head.block.is_empty());
        assert!(parser.push_line("[page 1]").is_none());
        assert!(parser.push_line("[look: figure, maths]").is_none());
        assert!(parser.push_line("First.").is_none());
        let second = parser.push_line("[page 2: ocr]").unwrap();
        assert_eq!(second.kind, "text");
        assert_eq!(second.block, "[page 1]\nFirst.\n");
        assert_eq!(second.number, Some(1));
        assert_eq!(
            second.look,
            Look {
                figure: true,
                maths: true
            }
        );
        assert!(parser.push_line("Сканирано.").is_none());
        let third = parser.push_line("[page 3: no text]").unwrap();
        assert_eq!(third.kind, "ocr");
        assert!(!third.look.any());
        assert_eq!(third.block, "[page 2: ocr]\nСканирано.\n");
        let last = parser.finish().unwrap();
        assert_eq!(last.kind, "empty");
        assert_eq!(last.done, 3);
        assert_eq!(last.block, "[page 3: no text]\n");
    }

    #[test]
    fn a_file_without_page_marks_is_one_block() {
        let mut parser = PageParser::default();
        assert!(parser.push_line("Договор за наем.").is_none());
        let done = parser.finish().unwrap();
        assert_eq!(done.kind, "text");
        assert_eq!(done.block, "Договор за наем.\n");
        assert_eq!(done.total, None);
    }

    #[test]
    fn filenames_keep_cyrillic_and_punctuation_and_drop_the_rest() {
        assert_eq!(
            filename("Писмо до общината: ремонт/улица", DOCX),
            "Писмо до общината - ремонт улица.docx"
        );
        assert_eq!(
            filename(
                "PRML Chapters 1–4: Detailed Study Guide (v2), Part I.",
                DOCX
            ),
            "PRML Chapters 1–4 - Detailed Study Guide (v2), Part I.docx"
        );
        assert_eq!(filename("../../etc", PPTX), "etc.pptx");
        assert_eq!(filename("", DOCX), "dancho.docx");
    }

    #[test]
    fn an_os_error_is_not_what_a_student_sees() {
        let shown = for_student(
            "the document could not be built: OSError: [Errno 28] No space left on device",
        );
        assert_eq!(shown, BUILD_FAILED);
        assert!(!shown.to_ascii_lowercase().contains("oserror"));
        assert!(!shown.contains("Errno"));
        assert_eq!(
            for_student("the document came out larger than expected"),
            "the document came out larger than expected"
        );
    }

    #[tokio::test]
    async fn a_full_disk_is_logged_and_told_as_a_retry() {
        let dir = std::env::temp_dir().join(format!("dancho-docgen-{}", crate::db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("tmpdir");
        let script = dir.join("docgen.sh");
        std::fs::write(
            &script,
            format!(
                "cat >/dev/null\nprintf '%s\\n' \"$TMPDIR\" > {note}\nprintf 'x' > \"$TMPDIR/leak\"\n\
                 echo 'OSError: [Errno 28] No space left on device' >&2\nexit 1\n",
                note = note.display()
            ),
        )
        .unwrap();
        let docgen = DocGen::parse(&format!("sh {}", script.display())).unwrap();
        let Err(error) = docgen
            .build(&serde_json::json!({"kind": "docx", "title": "T"}))
            .await
        else {
            panic!("the build was supposed to fail");
        };
        let shown = error.to_string();
        assert_eq!(shown, BUILD_FAILED, "{shown}");
        let scratch = std::fs::read_to_string(&note).unwrap();
        assert!(!std::path::Path::new(scratch.trim()).exists(), "{scratch}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scratch_older_than_the_ttl_is_removed_and_a_live_job_is_not() {
        let root = std::env::temp_dir().join(format!("dancho-sweep-root-{}", crate::db::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("dancho-ocr-old");
        let young = root.join("dancho-ocr-young");
        let other = root.join("keep-me");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("page.png"), vec![1, 2, 3, 4]).unwrap();
        std::fs::create_dir(&young).unwrap();
        std::fs::write(young.join("page.png"), b"y").unwrap();
        std::fs::write(&other, b"keep").unwrap();
        let ago = std::time::SystemTime::now() - SCRATCH_TTL - Duration::from_secs(60);
        std::fs::File::open(&old)
            .unwrap()
            .set_modified(ago)
            .unwrap();
        let removed = sweep_scratch(&root, SCRATCH_TTL).unwrap();
        assert_eq!(removed, 1, "only the old scratch directory");
        assert!(!old.exists());
        assert!(young.exists());
        assert!(other.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

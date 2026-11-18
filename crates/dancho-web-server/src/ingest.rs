//! Reads project files after the upload has returned.
//!
//! A file is queued in `project_files` and this task extracts it, one or two at
//! a time. Progress is written back as pages arrive. A restart finds anything
//! left in `reading` or `indexing`, drops the half-built index and queues it
//! again: the bytes are still on disk, so the read starts over rather than
//! failing the file. Deleting the file while it is read stops the work and
//! leaves no passages behind.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use serde::Deserialize;
use sqlx::SqlitePool;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::BufReader;
use tokio::sync::Notify;
use tokio::sync::Semaphore;
use tokio::sync::watch;

use crate::docs::Extractor;
use crate::images::Store;
use crate::projects;
use crate::retrieve::Embeddings;

/// How many files are read at once. Each one runs `extract.py`, and a scan
/// renders a page at a time, so two is enough to keep a small machine busy
/// without swapping.
const READERS: usize = 2;
/// No whole-file deadline: a textbook can take a long time. A page that
/// produces nothing for this long is stalled. OCR of one page is capped
/// shorter than this inside `extract.py`.
const STALL: Duration = Duration::from_secs(150);
const MAX_LINE: usize = 2 * 1024 * 1024;

/// Wakes the reader when a file is queued, and stops it when the last handle
/// is dropped (the end of a test, or process shutdown).
pub struct Handle {
    wake: Arc<Notify>,
    // Dropping the last handle stops the worker.
    _shutdown: Arc<Shutdown>,
}

struct Shutdown {
    stop: watch::Sender<bool>,
    wake: Arc<Notify>,
}

impl Drop for Shutdown {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.wake.notify_waiters();
    }
}

impl Handle {
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

/// Starts the reader on `pool`. Files left mid-read by an earlier process are
/// queued again before anything new is taken. `embeddings` indexes each file
/// once its passages are stored; without it, search stays keyword-only.
pub fn start(
    pool: SqlitePool,
    files: Arc<Store>,
    extractor: Arc<Extractor>,
    embeddings: Option<Arc<Embeddings>>,
) -> Arc<Handle> {
    let wake = Arc::new(Notify::new());
    let (stop_tx, stop_rx) = watch::channel(false);
    let handle = Arc::new(Handle {
        wake: Arc::clone(&wake),
        _shutdown: Arc::new(Shutdown {
            stop: stop_tx,
            wake: Arc::clone(&wake),
        }),
    });
    tokio::spawn(run(pool, files, extractor, embeddings, wake, stop_rx));
    handle
}

async fn run(
    pool: SqlitePool,
    files: Arc<Store>,
    extractor: Arc<Extractor>,
    embeddings: Option<Arc<Embeddings>>,
    wake: Arc<Notify>,
    mut stop: watch::Receiver<bool>,
) {
    if let Err(error) = requeue(&pool).await {
        tracing::error!("could not resume project files: {error:#}");
    }
    let slots = Arc::new(Semaphore::new(READERS));
    loop {
        if *stop.borrow() {
            break;
        }
        let permit = tokio::select! {
            biased;
            result = stop.changed() => {
                if result.is_err() || *stop.borrow() {
                    break;
                }
                continue;
            }
            permit = slots.clone().acquire_owned() => permit,
        };
        let Ok(permit) = permit else { break };
        match claim(&pool).await {
            Ok(Some((project, file))) => {
                let (pool, files, extractor, embeddings, stop) = (
                    pool.clone(),
                    Arc::clone(&files),
                    Arc::clone(&extractor),
                    embeddings.clone(),
                    stop.clone(),
                );
                tokio::spawn(async move {
                    let _permit = permit;
                    read_one(pool, files, extractor, embeddings, stop, project, file).await;
                });
            }
            Ok(None) => {
                drop(permit);
                tokio::select! {
                    biased;
                    result = stop.changed() => {
                        if result.is_err() || *stop.borrow() {
                            break;
                        }
                    }
                    () = wake.notified() => {}
                    () = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
            }
            Err(error) => {
                drop(permit);
                tracing::error!("could not take a project file to read: {error:#}");
                tokio::select! {
                    result = stop.changed() => {
                        if result.is_err() || *stop.borrow() {
                            break;
                        }
                    }
                    () = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
            }
        }
    }
}

/// `reading` and `indexing` rows belong to a process that stopped. The bytes
/// remain, so they are read again from the start; a half-written index would
/// duplicate passages.
pub async fn requeue(pool: &SqlitePool) -> anyhow::Result<()> {
    let stuck: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, file_id FROM project_files WHERE status IN ('reading', 'indexing')",
    )
    .fetch_all(pool)
    .await?;
    for (project, file) in stuck {
        clear_index(pool, &project, &file).await?;
        sqlx::query(
            "UPDATE project_files SET status = 'queued', progress = 0, text = '', pages = NULL, \
             read_pages = 0, empty_pages = 0, ocr_pages = 0, tables = 0, slides = 0, \
             error = NULL, error_code = NULL \
             WHERE project_id = ? AND file_id = ? AND status IN ('reading', 'indexing')",
        )
        .bind(&project)
        .bind(&file)
        .execute(pool)
        .await?;
    }
    Ok(())
}

async fn clear_index(pool: &SqlitePool, project: &str, file: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM project_passages WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(pool)
        .await?;
    // The file row stays, so the delete trigger does not drop its vectors.
    // A reread must not keep embeddings of the passages just removed.
    sqlx::query("DELETE FROM project_vectors WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(pool)
        .await?;
    Ok(())
}

async fn claim(pool: &SqlitePool) -> anyhow::Result<Option<(String, String)>> {
    loop {
        let next: Option<(String, String)> = sqlx::query_as(
            "SELECT project_id, file_id FROM project_files WHERE status = 'queued' \
             ORDER BY added_at LIMIT 1",
        )
        .fetch_optional(pool)
        .await?;
        let Some((project, file)) = next else {
            return Ok(None);
        };
        let taken = sqlx::query(
            "UPDATE project_files SET status = 'reading', progress = 0, error = NULL, \
             error_code = NULL WHERE project_id = ? AND file_id = ? AND status = 'queued'",
        )
        .bind(&project)
        .bind(&file)
        .execute(pool)
        .await?;
        if taken.rows_affected() == 1 {
            return Ok(Some((project, file)));
        }
    }
}

async fn read_one(
    pool: SqlitePool,
    files: Arc<Store>,
    extractor: Arc<Extractor>,
    embeddings: Option<Arc<Embeddings>>,
    stop: watch::Receiver<bool>,
    project: String,
    file: String,
) {
    match read_job(
        &pool,
        &files,
        &extractor,
        embeddings.as_deref(),
        &stop,
        &project,
        &file,
    )
    .await
    {
        Ok(End::Done | End::Gone | End::Stopped) => {}
        Err(error) => {
            tracing::warn!(%project, %file, "project file was not read: {error:#}");
            let message = error
                .to_string()
                .lines()
                .next()
                .unwrap_or("the file could not be read")
                .chars()
                .take(300)
                .collect::<String>();
            if let Err(update) = fail(&pool, &project, &file, "unreadable", &message).await {
                tracing::error!("could not record a failed project file: {update:#}");
            }
        }
    }
}

enum End {
    Done,
    Gone,
    Stopped,
}

async fn read_job(
    pool: &SqlitePool,
    files: &Store,
    extractor: &Extractor,
    embeddings: Option<&Embeddings>,
    stop: &watch::Receiver<bool>,
    project: &str,
    file: &str,
) -> anyhow::Result<End> {
    if *stop.borrow() {
        return Ok(End::Stopped);
    }
    let Some(meta) = files.meta(file).await? else {
        let _ = fail(
            pool,
            project,
            file,
            "unreadable",
            "the file is no longer stored",
        )
        .await;
        return Ok(End::Gone);
    };
    let path = files.path(file);
    if !tokio::fs::try_exists(&path).await? {
        let _ = fail(
            pool,
            project,
            file,
            "unreadable",
            "the file is no longer stored",
        )
        .await;
        return Ok(End::Gone);
    }
    let Some(extracted) = extract(
        extractor,
        &path,
        &meta.media_type,
        pool,
        stop,
        project,
        file,
    )
    .await?
    else {
        return Ok(End::Gone);
    };
    if *stop.borrow() {
        return Ok(End::Stopped);
    }
    if !extracted.ocr_available && !projects::meaningful(&extracted.text) {
        let _ = fail(
            pool,
            project,
            file,
            "ocr_unavailable",
            "this scan needs OCR, and the server has no OCR reader installed",
        )
        .await;
        return Ok(End::Done);
    }
    match index(pool, project, file, &extracted).await? {
        Index::Gone => Ok(End::Gone),
        Index::TooLong => Ok(End::Done),
        Index::Stored => {
            // After the passages are committed, so a failed embed still leaves
            // the file on the keyword index. The same call the upload used to
            // make before reading moved to the background.
            if let Some(embeddings) = embeddings {
                match crate::retrieve::index_file(pool, embeddings, project, file).await {
                    Ok(0) => {}
                    Ok(passages) => tracing::info!(passages, "embedded a project file"),
                    Err(error) => {
                        tracing::warn!(%error, "a project file was saved but not embedded");
                    }
                }
            }
            Ok(End::Done)
        }
    }
}

struct Extracted {
    text: String,
    pages: Option<i64>,
    read_pages: i64,
    empty_pages: i64,
    ocr_pages: i64,
    tables: i64,
    slides: i64,
    /// False when a page needed OCR and the reader reported that it could not.
    ocr_available: bool,
}

#[allow(clippy::too_many_lines)]
async fn extract(
    extractor: &Extractor,
    path: &Path,
    media_type: &str,
    pool: &SqlitePool,
    stop: &watch::Receiver<bool>,
    project: &str,
    file: &str,
) -> anyhow::Result<Option<Extracted>> {
    let mut child = extractor.spawn(path, media_type, true)?;
    let stdout = child
        .stdout
        .take()
        .context("the file reader has no output")?;
    let mut stderr = child
        .stderr
        .take()
        .context("the file reader has no error output")?;
    let errors = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf).await;
        buf
    });
    let mut lines = BufReader::new(stdout).lines();
    let mut extracted = Extracted {
        text: String::new(),
        pages: None,
        read_pages: 0,
        empty_pages: 0,
        ocr_pages: 0,
        tables: 0,
        slides: 0,
        ocr_available: true,
    };
    let mut mode: Option<bool> = None;
    let mut saw_done = false;
    let mut running_empty = 0_i64;
    let mut running_ocr = 0_i64;
    let mut stop_rx = stop.clone();
    let result = loop {
        if *stop.borrow() {
            let _ = child.start_kill();
            break Ok(None);
        }
        let line = tokio::select! {
            biased;
            result = stop_rx.changed() => {
                if result.is_err() || *stop_rx.borrow() {
                    let _ = child.start_kill();
                    break Ok(None);
                }
                continue;
            }
            line = tokio::time::timeout(STALL, lines.next_line()) => line,
        };
        let line = match line {
            Ok(Ok(line)) => line,
            Ok(Err(error)) => break Err(error).context("reading the file"),
            Err(_) => {
                let _ = child.start_kill();
                break Err(anyhow::anyhow!("reading the file stalled"));
            }
        };
        let Some(line) = line else { break Ok(Some(())) };
        if line.len() > MAX_LINE {
            let _ = child.start_kill();
            break Err(anyhow::anyhow!("a page was too large to read"));
        }
        if mode.is_none() {
            if line.trim().is_empty() {
                continue;
            }
            mode = Some(line.trim_start().starts_with('{'));
        }
        if mode == Some(false) {
            extracted.text.push_str(&line);
            extracted.text.push('\n');
            continue;
        }
        let Ok(event) = serde_json::from_str::<StreamEvent>(&line) else {
            let _ = child.start_kill();
            break Err(anyhow::anyhow!(
                "the file reader sent a page that could not be parsed"
            ));
        };
        match event.event.as_str() {
            "start" => {
                extracted.pages = event.pages;
                extracted.slides = event.slides;
                if !report(pool, project, file, 1, &extracted).await? {
                    let _ = child.start_kill();
                    break Ok(None);
                }
            }
            "unit" => {
                extracted.read_pages += 1;
                if event.empty {
                    running_empty += 1;
                }
                if event.ocr {
                    running_ocr += 1;
                }
                if event.kind.as_deref() == Some("slide") {
                    extracted.slides = extracted.slides.max(event.n.unwrap_or(extracted.slides));
                }
                extracted.empty_pages = running_empty;
                extracted.ocr_pages = running_ocr;
                if let Some(text) = event.text {
                    if !extracted.text.is_empty() {
                        extracted.text.push_str("\n\n");
                    }
                    extracted.text.push_str(&text);
                }
                let progress = progress_of(extracted.read_pages, extracted.pages);
                if !report(pool, project, file, progress, &extracted).await? {
                    let _ = child.start_kill();
                    break Ok(None);
                }
            }
            "done" => {
                saw_done = true;
                if let Some(pages) = event.pages {
                    extracted.pages = Some(pages);
                }
                extracted.empty_pages = event.empty_pages;
                extracted.ocr_pages = event.ocr_pages;
                extracted.tables = event.tables;
                extracted.slides = event.slides;
                if let Some(available) = event.ocr_available {
                    extracted.ocr_available = available;
                }
            }
            _ => {}
        }
    };
    let status = child.wait().await;
    let stderr: Vec<u8> = errors.await.unwrap_or_default();
    let result = result?;
    if result.is_none() {
        return Ok(None);
    }
    let status = status?;
    if !status.success() {
        let said = String::from_utf8_lossy(&stderr);
        let last = said
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("the file could not be read");
        anyhow::bail!("{last}");
    }
    if mode != Some(true) {
        let (pages, empty, ocr, slides, tables) = projects::count_marks(&extracted.text);
        extracted.pages = (pages > 0).then_some(pages);
        extracted.read_pages = pages;
        extracted.empty_pages = empty;
        extracted.ocr_pages = ocr;
        extracted.slides = slides;
        extracted.tables = tables;
    } else if !saw_done {
        extracted.empty_pages = running_empty;
        extracted.ocr_pages = running_ocr;
    }
    Ok(Some(extracted))
}

fn progress_of(read: i64, pages: Option<i64>) -> i64 {
    let Some(pages) = pages.filter(|n| *n > 0) else {
        return 1;
    };
    (read.saturating_mul(100) / pages).clamp(1, 99)
}

async fn report(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    progress: i64,
    extracted: &Extracted,
) -> anyhow::Result<bool> {
    let updated = sqlx::query(
        "UPDATE project_files SET status = 'reading', progress = ?, pages = ?, read_pages = ?, \
         empty_pages = ?, ocr_pages = ?, slides = ? \
         WHERE project_id = ? AND file_id = ? AND status IN ('reading', 'indexing')",
    )
    .bind(progress)
    .bind(extracted.pages)
    .bind(extracted.read_pages)
    .bind(extracted.empty_pages)
    .bind(extracted.ocr_pages)
    .bind(extracted.slides)
    .bind(project)
    .bind(file)
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

#[derive(Deserialize)]
struct StreamEvent {
    event: String,
    #[serde(default)]
    pages: Option<i64>,
    #[serde(default)]
    slides: i64,
    #[serde(default)]
    tables: i64,
    #[serde(default)]
    empty_pages: i64,
    #[serde(default)]
    ocr_pages: i64,
    #[serde(default)]
    ocr_available: Option<bool>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    n: Option<i64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    ocr: bool,
    #[serde(default)]
    empty: bool,
}

enum Index {
    Stored,
    Gone,
    TooLong,
}

/// Writes the text and its passages in one transaction. If the file was
/// deleted, the transaction writes nothing: a passage inserted after the
/// delete would have no row left to remove it.
async fn index(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    extracted: &Extracted,
) -> anyhow::Result<Index> {
    let text = projects::tidy(&extracted.text);
    let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let present: Option<String> =
        sqlx::query_scalar("SELECT status FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(file)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(status) = present else {
        tx.rollback().await?;
        return Ok(Index::Gone);
    };
    if status != "reading" && status != "indexing" {
        tx.rollback().await?;
        return Ok(Index::Gone);
    }
    let others: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(length(text)), 0) FROM project_files \
         WHERE project_id = ? AND file_id != ?",
    )
    .bind(project)
    .bind(file)
    .fetch_one(&mut *tx)
    .await?;
    let cap = i64::try_from(projects::MAX_PROJECT_CHARS).unwrap_or(i64::MAX);
    let left = cap.saturating_sub(others);
    if chars > left {
        sqlx::query(
            "UPDATE project_files SET status = 'failed', progress = 0, text = '', \
             error = ?, error_code = 'too_long' \
             WHERE project_id = ? AND file_id = ?",
        )
        .bind(format!(
            "a project's files hold at most {} characters together",
            projects::MAX_PROJECT_CHARS
        ))
        .bind(project)
        .bind(file)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(Index::TooLong);
    }
    sqlx::query("DELETE FROM project_passages WHERE project_id = ? AND file_id = ?")
        .bind(project)
        .bind(file)
        .execute(&mut *tx)
        .await?;
    let updated = sqlx::query(
        "UPDATE project_files SET text = ?, status = 'ready', progress = 100, pages = ?, \
         read_pages = ?, empty_pages = ?, ocr_pages = ?, tables = ?, slides = ?, \
         error = NULL, error_code = NULL \
         WHERE project_id = ? AND file_id = ? AND status IN ('reading', 'indexing')",
    )
    .bind(&text)
    .bind(extracted.pages)
    .bind(if extracted.read_pages > 0 {
        extracted.read_pages
    } else {
        extracted.pages.unwrap_or(0)
    })
    .bind(extracted.empty_pages)
    .bind(extracted.ocr_pages)
    .bind(extracted.tables)
    .bind(extracted.slides)
    .bind(project)
    .bind(file)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(Index::Gone);
    }
    for (passage, page) in projects::passages(&text) {
        sqlx::query(
            "INSERT INTO project_passages (text, project_id, file_id, page) VALUES (?, ?, ?, ?)",
        )
        .bind(passage)
        .bind(project)
        .bind(file)
        .bind(page)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE projects SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    )
    .bind(project)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Index::Stored)
}

async fn fail(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    code: &str,
    message: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE project_files SET status = 'failed', progress = 0, text = '', error = ?, \
         error_code = ? WHERE project_id = ? AND file_id = ? \
         AND status IN ('queued', 'reading', 'indexing')",
    )
    .bind(message)
    .bind(code)
    .bind(project)
    .bind(file)
    .execute(pool)
    .await?;
    clear_index(pool, project, file).await?;
    Ok(())
}

/// Puts a failed file back in the queue. Returns whether it was failed.
pub async fn retry(pool: &SqlitePool, project: &str, file: &str) -> anyhow::Result<bool> {
    clear_index(pool, project, file).await?;
    let updated = sqlx::query(
        "UPDATE project_files SET status = 'queued', progress = 0, text = '', pages = NULL, \
         read_pages = 0, empty_pages = 0, ocr_pages = 0, tables = 0, slides = 0, \
         error = NULL, error_code = NULL \
         WHERE project_id = ? AND file_id = ? AND status = 'failed'",
    )
    .bind(project)
    .bind(file)
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_moves_with_the_pages_and_stays_unfinished() {
        assert_eq!(progress_of(0, Some(10)), 1);
        assert_eq!(progress_of(4, Some(8)), 50);
        assert_eq!(progress_of(8, Some(8)), 99);
        assert_eq!(progress_of(3, None), 1);
    }
}

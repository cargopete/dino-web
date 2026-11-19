//! Reads project files after the upload has returned.
//!
//! One engine runs a single loop, two files at a time, so a textbook does not
//! sit inside the request that added it and a restart picks the file up again.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Context;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tokio::sync::Semaphore;

use tokio::sync::mpsc;

use crate::chat::Engine;
use crate::docs::PageUpdate;
use crate::projects;

const IDLE: Duration = Duration::from_secs(180);
const WORKERS: usize = 2;
/// Raw text is padded; past this many characters it cannot fit the project.
const RAW_CHARS: usize = 40_000_000;

static WAKE: Notify = Notify::const_new();

/// Wakes the reader. Safe to call when it is already working.
pub fn poke() {
    WAKE.notify_waiters();
}

/// Starts the reader unless this engine already has one.
pub fn start(engine: &Engine) {
    if engine.files.is_none() || engine.extractor.is_none() {
        return;
    }
    if engine.ingest_started.swap(true, Ordering::AcqRel) {
        return;
    }
    let engine = engine.clone();
    tokio::spawn(async move {
        if let Err(error) = run(engine).await {
            tracing::error!("project file reader stopped: {error:#}");
        }
    });
}

async fn run(engine: Engine) -> anyhow::Result<()> {
    loop {
        match requeue(&engine.pool).await {
            Ok(n) => {
                if n > 0 {
                    tracing::info!(n, "project files queued again after a restart");
                }
                break;
            }
            Err(error) => {
                tracing::warn!("could not resume project files: {error:#}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    let slots = Arc::new(Semaphore::new(WORKERS));
    let mut waiting = std::pin::pin!(WAKE.notified());
    loop {
        waiting.as_mut().enable();
        let mut started = false;
        while slots.available_permits() > 0 {
            let job = match claim(&engine.pool).await {
                Ok(job) => job,
                Err(error) => {
                    tracing::warn!("could not take a project file: {error:#}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    break;
                }
            };
            let Some(job) = job else {
                break;
            };
            started = true;
            let permit = slots
                .clone()
                .acquire_owned()
                .await
                .context("the reader semaphore closed")?;
            let engine = engine.clone();
            tokio::spawn(async move {
                let _permit = permit;
                if let Err(error) = process(&engine, &job).await {
                    tracing::warn!(
                        project = %job.project,
                        file = %job.file,
                        "reading a project file failed: {error:#}"
                    );
                    let _ = fail(
                        &engine.pool,
                        &job.project,
                        &job.file,
                        "unreadable",
                        &error.to_string(),
                    )
                    .await;
                }
                poke();
            });
        }
        if !started {
            // A poke that landed before anyone was waiting is not stored, so
            // the loop also wakes itself.
            tokio::select! {
                () = waiting.as_mut() => {}
                () = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            waiting.set(WAKE.notified());
        }
    }
}

struct Job {
    project: String,
    file: String,
    media_type: String,
}

/// Files left `reading` or `indexing` when the process stopped are read again
/// from the first page. Passages from a half-finished file are dropped.
async fn requeue(pool: &SqlitePool) -> anyhow::Result<u64> {
    let mut tx = pool.begin().await?;
    let stuck: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, file_id FROM project_files \
         WHERE status IN ('reading', 'indexing', 'uploading')",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (project, file) in stuck {
        projects::clear_passages(&mut tx, &project, &file).await?;
    }
    let done = sqlx::query(
        "UPDATE project_files SET status = 'queued', progress = 0, read_pages = 0, text = '', \
         error = NULL, error_code = NULL \
         WHERE status IN ('reading', 'indexing', 'uploading')",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

async fn claim(pool: &SqlitePool) -> anyhow::Result<Option<Job>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT pf.project_id, pf.file_id, f.media_type FROM project_files pf \
         JOIN files f ON f.id = pf.file_id \
         WHERE pf.status = 'queued' ORDER BY pf.added_at LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    let Some((project, file, media_type)) = row else {
        return Ok(None);
    };
    let taken = sqlx::query(
        "UPDATE project_files SET status = 'reading', progress = 0, error = NULL, error_code = NULL \
         WHERE project_id = ? AND file_id = ? AND status = 'queued'",
    )
    .bind(&project)
    .bind(&file)
    .execute(pool)
    .await?;
    if taken.rows_affected() == 0 {
        return Ok(None);
    }
    Ok(Some(Job {
        project,
        file,
        media_type,
    }))
}

async fn process(engine: &Engine, job: &Job) -> anyhow::Result<()> {
    let (Some(files), Some(extractor)) = (&engine.files, &engine.extractor) else {
        anyhow::bail!("documents are not available");
    };
    let path = files.path(&job.file);
    if !tokio::fs::try_exists(&path).await? {
        anyhow::bail!("the file is no longer stored");
    }
    if crate::images::is_recording(&job.media_type) {
        return transcribe(engine, job, &path).await;
    }
    // A saved answer is already text.
    if job.media_type == projects::MARKDOWN {
        let raw = tokio::fs::read(&path).await?;
        let text = projects::tidy(&String::from_utf8_lossy(&raw));
        return commit(engine, job, &text, None, 0, 0).await;
    }
    let mut raw = String::new();
    let mut total: Option<i64> = None;
    let mut done = 0_i64;
    let mut empty = 0_i64;
    let mut ocr = 0_i64;
    let mut over = false;
    let mut gone = false;
    let (tx, mut rx) = mpsc::channel(8);
    let reading = extractor.read_pages(&path, &job.media_type, IDLE, move |update| {
        let tx = tx.clone();
        async move { Ok(tx.send(update).await.is_ok()) }
    });
    tokio::pin!(reading);
    loop {
        tokio::select! {
            biased;
            update = rx.recv() => {
                let Some(update) = update else { break };
                if !absorb(&engine.pool, job, &mut raw, &mut total, &mut done, &mut empty, &mut ocr, &mut over, &update).await? {
                    gone = true;
                    break;
                }
                if over {
                    break;
                }
            }
            result = &mut reading => {
                result?;
                break;
            }
        }
    }
    while let Ok(update) = rx.try_recv() {
        if !absorb(
            &engine.pool,
            job,
            &mut raw,
            &mut total,
            &mut done,
            &mut empty,
            &mut ocr,
            &mut over,
            &update,
        )
        .await?
        {
            gone = true;
            break;
        }
    }
    if gone {
        return Ok(());
    }
    if over {
        fail(
            &engine.pool,
            &job.project,
            &job.file,
            "too_long",
            &format!(
                "a project's files hold at most {} characters together",
                projects::MAX_PROJECT_CHARS
            ),
        )
        .await?;
        return Ok(());
    }
    if !still_reading(&engine.pool, &job.project, &job.file).await? {
        return Ok(());
    }
    let text = projects::tidy(&raw);
    commit(
        engine,
        job,
        &text,
        total.or(Some(done).filter(|n| *n > 0)),
        empty,
        ocr,
    )
    .await
}

/// A recording heard piece by piece, each piece counted as a page read. Its
/// failure keeps the reason, which says more than that it was unreadable.
async fn transcribe(engine: &Engine, job: &Job, path: &std::path::Path) -> anyhow::Result<()> {
    let Some(voice) = &engine.voice else {
        anyhow::bail!("recordings cannot be transcribed here: speech to text is not set up");
    };
    let heard = crate::recording::transcribe(&engine.splitter, voice, path, |done, total| {
        progress(
            &engine.pool,
            &job.project,
            &job.file,
            Some(total),
            done,
            0,
            0,
        )
    })
    .await;
    match heard {
        Ok(Some(text)) => commit(engine, job, &projects::tidy(&text), None, 0, 0).await,
        Ok(None) => Ok(()),
        Err(error) => {
            fail(
                &engine.pool,
                &job.project,
                &job.file,
                "transcription",
                &format!("{error:#}"),
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn absorb(
    pool: &SqlitePool,
    job: &Job,
    raw: &mut String,
    total: &mut Option<i64>,
    done: &mut i64,
    empty: &mut i64,
    ocr: &mut i64,
    over: &mut bool,
    update: &PageUpdate,
) -> anyhow::Result<bool> {
    if let Some(pages) = update.total {
        *total = Some(pages);
    }
    if !update.block.is_empty() {
        match update.kind {
            "ocr" => *ocr += 1,
            "empty" => *empty += 1,
            _ => {}
        }
        *done = update.done;
        raw.push_str(&update.block);
        if raw.chars().count() > RAW_CHARS {
            *over = true;
        }
    }
    progress(pool, &job.project, &job.file, *total, *done, *empty, *ocr).await
}

async fn progress(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    total: Option<i64>,
    done: i64,
    empty: i64,
    ocr: i64,
) -> anyhow::Result<bool> {
    let denom = total.unwrap_or(done).max(done).max(1);
    let percent = (done.saturating_mul(100) / denom).clamp(0, 99);
    let pages = total.or(Some(done).filter(|n| *n > 0));
    let updated = sqlx::query(
        "UPDATE project_files SET progress = ?, pages = ?, read_pages = ?, empty_pages = ?, \
         ocr_pages = ? WHERE project_id = ? AND file_id = ? AND status = 'reading'",
    )
    .bind(percent)
    .bind(pages)
    .bind(done)
    .bind(empty)
    .bind(ocr)
    .bind(project)
    .bind(file)
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() > 0)
}

async fn still_reading(pool: &SqlitePool, project: &str, file: &str) -> anyhow::Result<bool> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM project_files WHERE project_id = ? AND file_id = ?")
            .bind(project)
            .bind(file)
            .fetch_optional(pool)
            .await?;
    Ok(status.as_deref() == Some("reading") || status.as_deref() == Some("indexing"))
}

#[allow(clippy::too_many_lines)]
async fn commit(
    engine: &Engine,
    job: &Job,
    text: &str,
    total: Option<i64>,
    empty: i64,
    ocr: i64,
) -> anyhow::Result<()> {
    let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    let mut conn = engine.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
    let outcome = async {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM project_files WHERE project_id = ? AND file_id = ?",
        )
        .bind(&job.project)
        .bind(&job.file)
        .fetch_optional(&mut *conn)
        .await?;
        if !matches!(status.as_deref(), Some("reading" | "indexing")) {
            return Ok::<_, anyhow::Error>(false);
        }
        let held: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(length(text)), 0) FROM project_files \
             WHERE project_id = ? AND file_id != ?",
        )
        .bind(&job.project)
        .bind(&job.file)
        .fetch_one(&mut *conn)
        .await?;
        if text.trim().is_empty() {
            // A reader that printed nothing did not even see pages. A scan still
            // names each page, including the ones it could not read.
            sqlx::query(
                "UPDATE project_files SET status = 'failed', progress = 0, text = '', \
                 error = ?, error_code = 'unreadable' \
                 WHERE project_id = ? AND file_id = ?",
            )
            .bind("the file had nothing to read")
            .bind(&job.project)
            .bind(&job.file)
            .execute(&mut *conn)
            .await?;
            return Ok(false);
        }
        if held.saturating_add(chars) > projects::MAX_PROJECT_CHARS {
            sqlx::query(
                "UPDATE project_files SET status = 'failed', progress = 0, text = '', \
                 pages = ?, read_pages = ?, empty_pages = ?, ocr_pages = ?, \
                 error = ?, error_code = 'too_long' \
                 WHERE project_id = ? AND file_id = ?",
            )
            .bind(total)
            .bind(total.unwrap_or(0))
            .bind(empty)
            .bind(ocr)
            .bind(format!(
                "a project's files hold at most {} characters together",
                projects::MAX_PROJECT_CHARS
            ))
            .bind(&job.project)
            .bind(&job.file)
            .execute(&mut *conn)
            .await?;
            return Ok(false);
        }
        let pages = total.filter(|n| *n > 0);
        // Stay indexing until the embeddings are stored, so search does not
        // treat the file as ready with only half of its index.
        sqlx::query(
            "UPDATE project_files SET text = ?, status = 'indexing', progress = 100, pages = ?, \
             read_pages = ?, empty_pages = ?, ocr_pages = ?, error = NULL, error_code = NULL \
             WHERE project_id = ? AND file_id = ? AND status IN ('reading', 'indexing')",
        )
        .bind(text)
        .bind(pages)
        .bind(pages.unwrap_or(0))
        .bind(empty)
        .bind(ocr)
        .bind(&job.project)
        .bind(&job.file)
        .execute(&mut *conn)
        .await?;
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM project_files WHERE project_id = ? AND file_id = ? AND status = 'indexing'",
        )
        .bind(&job.project)
        .bind(&job.file)
        .fetch_one(&mut *conn)
        .await?;
        if kept == 0 {
            return Ok(false);
        }
        projects::clear_passages(&mut conn, &job.project, &job.file).await?;
        for (passage, page) in projects::passages(text) {
            sqlx::query(
                "INSERT INTO project_passages (text, project_id, file_id, page) VALUES (?, ?, ?, ?)",
            )
            .bind(passage)
            .bind(&job.project)
            .bind(&job.file)
            .bind(page)
            .execute(&mut *conn)
            .await?;
        }
        for (page, label) in projects::page_labels(text) {
            sqlx::query(
                "INSERT OR REPLACE INTO project_page_labels (project_id, file_id, page, label) \
                 VALUES (?, ?, ?, ?)",
            )
            .bind(&job.project)
            .bind(&job.file)
            .bind(page)
            .bind(label)
            .execute(&mut *conn)
            .await?;
        }
        sqlx::query(
            "UPDATE projects SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
        )
        .bind(&job.project)
        .execute(&mut *conn)
        .await?;
        Ok(true)
    }
    .await;
    match outcome {
        Ok(stored) => {
            sqlx::query("COMMIT").execute(&mut *conn).await?;
            drop(conn);
            if stored {
                embed(engine, job).await;
            }
            Ok(())
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
            Err(error)
        }
    }
}

/// Embeddings run after the passages are committed and before the file is
/// ready. A failure still marks it ready, so it stays on the keyword index.
async fn embed(engine: &Engine, job: &Job) {
    if let Some(embeddings) = &engine.embeddings {
        let started = std::time::Instant::now();
        match crate::retrieve::index_file(&engine.pool, embeddings, &job.project, &job.file).await {
            Ok(0) => {}
            Ok(passages) => {
                let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                tracing::info!(passages, elapsed_ms, "embedded a project file");
            }
            Err(error) => tracing::warn!(
                project = %job.project,
                file = %job.file,
                "a project file was read but not embedded: {error:#}"
            ),
        }
    }
    let _ = sqlx::query(
        "UPDATE project_files SET status = 'ready', progress = 100 \
         WHERE project_id = ? AND file_id = ? AND status = 'indexing'",
    )
    .bind(&job.project)
    .bind(&job.file)
    .execute(&engine.pool)
    .await;
    // The delete trigger has already fired for a file removed mid-embed, so
    // vectors written after it would outlive the file.
    let _ = sqlx::query(
        "DELETE FROM project_vectors WHERE project_id = ? AND file_id = ? AND NOT EXISTS \
         (SELECT 1 FROM project_files WHERE project_id = ? AND file_id = ?)",
    )
    .bind(&job.project)
    .bind(&job.file)
    .bind(&job.project)
    .bind(&job.file)
    .execute(&engine.pool)
    .await;
}

async fn fail(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    code: &str,
    message: &str,
) -> anyhow::Result<()> {
    let message: String = message.chars().take(500).collect();
    sqlx::query(
        "UPDATE project_files SET status = 'failed', progress = 0, text = '', error = ?, error_code = ? \
         WHERE project_id = ? AND file_id = ? AND status IN ('queued', 'reading', 'indexing')",
    )
    .bind(message)
    .bind(code)
    .bind(project)
    .bind(file)
    .execute(pool)
    .await?;
    Ok(())
}

//! Reads project files after the upload has returned.
//!
//! One engine runs a single loop, two files at a time, so a textbook does not
//! sit inside the request that added it and a restart picks the file up again.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Context;
use futures_util::StreamExt as _;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tokio::sync::Semaphore;

use tokio::sync::mpsc;

use crate::chat::Engine;
use crate::docs::Look;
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

/// Resolves at the next poke, which follows every file the reader finishes.
#[cfg(test)]
pub fn poked() -> tokio::sync::futures::Notified<'static> {
    WAKE.notified()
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

#[allow(clippy::too_many_lines)]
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
    let mut wanted: Vec<Wanted> = Vec::new();
    let share = if engine.vision.is_some() {
        READ_SHARE
    } else {
        100
    };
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
                if !absorb(&engine.pool, job, (&mut raw, &mut wanted, share), &mut total, &mut done, &mut empty, &mut ocr, &mut over, &update).await? {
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
            (&mut raw, &mut wanted, share),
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
    if job.media_type == crate::docs::DOCX {
        wanted.extend(marked_pictures(&raw));
    }
    if !wanted.is_empty() {
        look_at_pages(engine, job, &path, &mut raw, wanted).await;
        if !still_reading(&engine.pool, &job.project, &job.file).await? {
            return Ok(());
        }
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
            (Some(total), done, 100),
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
    (raw, wanted, share): (&mut String, &mut Vec<Wanted>, i64),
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
        if let Some(page) = update.number.filter(|_| update.look.any()) {
            wanted.push(Wanted {
                end: raw.len(),
                page,
                look: update.look,
            });
        }
        if raw.chars().count() > RAW_CHARS {
            *over = true;
        }
    }
    progress(
        pool,
        &job.project,
        &job.file,
        (*total, *done, share),
        *empty,
        *ocr,
    )
    .await
}

/// A page the reader marked for a vision model, and where its block ends in the raw text.
struct Wanted {
    end: usize,
    page: i64,
    look: Look,
}

/// A Word file's pictures, which the reader marks `[picture N]` where they
/// stand, since it has no pages. Each is looked at as a page would be, and
/// counts as one in the cache and the caps.
fn marked_pictures(raw: &str) -> Vec<Wanted> {
    let mut found = Vec::new();
    let mut end = 0;
    for line in raw.split_inclusive('\n') {
        end += line.len();
        let number = line
            .trim_end()
            .strip_prefix("[picture ")
            .and_then(|rest| rest.strip_suffix(']'))
            .and_then(|n| n.parse::<i64>().ok());
        if let Some(page) = number {
            found.push(Wanted {
                end,
                page,
                look: Look {
                    figure: true,
                    maths: true,
                },
            });
        }
    }
    found
}

/// Pages drawn and looked at together; a deck is turned into pages once per batch.
const LOOK_BATCH: usize = 24;
const LOOKS_AT_ONCE: usize = 8;
/// The part of the progress bar that reading the text takes when pages may
/// be looked at after: on a textbook, looking takes several times as long.
const READ_SHARE: i64 = 40;
/// Failures in a row that end the pass, as a bad key or a model gone would.
const LOOK_FAILURES: usize = 3;

/// Adds to each marked page what a vision model sees there: its figures
/// described and its drawn maths as LaTeX. Within the caps on pages and spend
/// for this file and for the day; a page past them keeps its text alone.
/// Nothing here fails the file.
async fn look_at_pages(
    engine: &Engine,
    job: &Job,
    path: &std::path::Path,
    raw: &mut String,
    wanted: Vec<Wanted>,
) {
    let (Some(vision), Some(extractor)) = (&engine.vision, &engine.extractor) else {
        return;
    };
    let limits = vision.limits;
    let cached: Vec<(i64, String)> =
        sqlx::query_as("SELECT page, text FROM page_looks WHERE file_id = ? AND model = ?")
            .bind(&job.file)
            .bind(vision.model())
            .fetch_all(&engine.pool)
            .await
            .unwrap_or_default();
    let mut notes: HashMap<i64, String> = cached.into_iter().collect();
    let todo: Vec<(i64, Look)> = wanted
        .iter()
        .filter(|w| !notes.contains_key(&w.page))
        .map(|w| (w.page, w.look))
        .take(limits.file_pages)
        .collect();
    let cached = wanted
        .iter()
        .filter(|w| notes.contains_key(&w.page))
        .count();
    let skipped = wanted.len() - cached - todo.len();
    let mut spent = 0.0_f64;
    let mut failures = 0;
    let mut looked = 0_usize;
    let mut capped = skipped > 0;
    let mut through = 0;
    'batches: for batch in todo.chunks(LOOK_BATCH) {
        let today = spent_today(&engine.pool).await;
        if spent >= limits.file_usd || today >= limits.daily_usd {
            capped = true;
            break;
        }
        if !matches!(
            still_reading(&engine.pool, &job.project, &job.file).await,
            Ok(true)
        ) {
            return;
        }
        let numbers: Vec<i64> = batch.iter().map(|(page, _)| *page).collect();
        let drawn = match extractor.render(path, &job.media_type, &numbers).await {
            Ok(drawn) => drawn,
            Err(error) => {
                tracing::warn!(file = %job.file, "pages could not be drawn for the vision model: {error:#}");
                break;
            }
        };
        let looks = futures_util::stream::iter(drawn.into_iter().filter_map(|(page, png)| {
            let look = batch.iter().find(|(p, _)| *p == page)?.1;
            Some(async move { (page, vision.read_page(&png, look).await) })
        }))
        .buffer_unordered(LOOKS_AT_ONCE)
        .collect::<Vec<_>>()
        .await;
        through += batch.len();
        let _ = sqlx::query(
            "UPDATE project_files SET progress = ? \
             WHERE project_id = ? AND file_id = ? AND status = 'reading'",
        )
        .bind(look_progress(through, todo.len()))
        .bind(&job.project)
        .bind(&job.file)
        .execute(&engine.pool)
        .await;
        for (page, seen) in looks {
            match seen {
                Ok(seen) => {
                    failures = 0;
                    looked += 1;
                    spent += seen.usd;
                    record_look(&engine.pool, &job.file, page, vision.model(), &seen).await;
                    notes.insert(page, seen.text);
                }
                Err(error) => {
                    failures += 1;
                    tracing::warn!(file = %job.file, page, "the vision model could not read a page: {error:#}");
                    if failures >= LOOK_FAILURES {
                        break 'batches;
                    }
                }
            }
        }
    }
    // From the end, so each block's offset still holds when it is reached.
    for w in wanted.iter().rev() {
        if let Some(note) = notes.get(&w.page).filter(|n| !n.is_empty()) {
            raw.insert_str(w.end, note);
        }
    }
    tracing::info!(
        file = %job.file,
        marked = wanted.len(),
        looked,
        usd = spent,
        capped,
        "looked at a project file's figures and maths"
    );
}

fn look_progress(finished: usize, of: usize) -> i64 {
    let finished = i64::try_from(finished.min(of)).unwrap_or(0);
    let of = i64::try_from(of.max(1)).unwrap_or(1);
    (READ_SHARE + finished * (99 - READ_SHARE) / of).clamp(READ_SHARE, 99)
}

async fn spent_today(pool: &SqlitePool) -> f64 {
    sqlx::query_scalar("SELECT usd FROM vision_spend WHERE day = date('now')")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0.0)
}

/// Counts a look against the day, and keeps what it found for the file.
pub(crate) async fn record_look(
    pool: &SqlitePool,
    file: &str,
    page: i64,
    model: &str,
    seen: &crate::vision::Seen,
) {
    count_spend(pool, seen.usd).await;
    let _ = sqlx::query(
        "INSERT OR REPLACE INTO page_looks (file_id, page, model, text, usd) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(file)
    .bind(page)
    .bind(model)
    .bind(&seen.text)
    .bind(seen.usd)
    .execute(pool)
    .await;
}

pub(crate) async fn count_spend(pool: &SqlitePool, usd: f64) {
    let _ = sqlx::query(
        "INSERT INTO vision_spend (day, usd, pages) VALUES (date('now'), ?, 1) \
         ON CONFLICT(day) DO UPDATE SET usd = usd + excluded.usd, pages = pages + 1",
    )
    .bind(usd)
    .execute(pool)
    .await;
}

/// Whether a look now would stay inside the day's cap.
pub(crate) async fn may_look(pool: &SqlitePool, limits: crate::vision::Limits) -> bool {
    spent_today(pool).await < limits.daily_usd
}

async fn progress(
    pool: &SqlitePool,
    project: &str,
    file: &str,
    (total, done, share): (Option<i64>, i64, i64),
    empty: i64,
    ocr: i64,
) -> anyhow::Result<bool> {
    let denom = total.unwrap_or(done).max(done).max(1);
    let percent = (done.saturating_mul(share) / denom).clamp(0, 99);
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
             read_pages = ?, empty_pages = ?, ocr_pages = ?, error = NULL, error_code = NULL, \
             summary = NULL, topics = '', summary_tries = 0 \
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
    crate::summary::poke();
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

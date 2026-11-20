//! A few sentences and the topics of each read file, and an overview of the project made from
//! them, written by the small model so questions about the whole collection have something to
//! go on. A newly read file is summarised at once; one read before this process started waits
//! its turn, a gap apart, so a deploy does not send every old file at once.

use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::Notify;

use crate::chat::Engine;
use crate::lang::Lang;

/// Characters of a file the model is shown: its start and a few stretches further in.
const SAMPLE_CHARS: usize = 12_000;
/// Chapter titles shown with the sample.
const SAMPLE_HEADINGS: usize = 40;
/// Characters of summaries an overview is made from.
const OVERVIEW_INPUT_CHARS: usize = 30_000;
const MAX_SUMMARY_CHARS: usize = 700;
const MAX_TOPICS: usize = 8;
const MAX_TOPIC_CHARS: usize = 80;
const MAX_OVERVIEW_CHARS: usize = 1_500;
/// Stretches of a long file sampled after its start.
const STRETCHES: usize = 4;
pub const MAX_TRIES: i64 = 3;
/// Looked at again this often even when nothing pokes it, for files removed or renamed.
const IDLE: Duration = Duration::from_secs(30);

const FILE_PROMPT: &str = "You describe one file from a person's study project, so that it can \
    be found again among the others. Reply in exactly this form and nothing else:\n\
    Summary: two to four sentences on what the file is and what it covers.\n\
    Topics: its three to eight main topics, separated by semicolons.";

const OVERVIEW_PROMPT: &str = "You write a short overview of a person's study project from the \
    summaries of its files, so that a question about the whole collection can be answered. Write \
    three to six sentences of plain prose, no headings or lists: what the project is about, how \
    its files are organised, and its main topics, naming the files that cover each where that \
    helps. No labels such as Summary or Topics.";

/// The person reads these on the project page: Bulgarian for a Bulgarian file or for a project
/// whose files were added with the interface in Bulgarian.
fn written_in(text: &str, project: &str) -> Lang {
    if project == Lang::Bg.code() || Lang::of_text(text) == Lang::Bg {
        Lang::Bg
    } else {
        Lang::En
    }
}

fn in_language(prompt: &str, lang: Lang) -> String {
    match lang {
        Lang::Bg => format!(
            "{prompt} Write it all in Bulgarian, in Cyrillic, the topics too, whatever the \
             language of the file; keep the labels Summary and Topics as they are."
        ),
        Lang::En => format!("{prompt} Write it all in English."),
    }
}

static WAKE: Notify = Notify::const_new();

/// Wakes the summariser, as after a file is read.
pub fn poke() {
    WAKE.notify_waiters();
}

/// Starts the summariser once per engine, when the engine has one.
pub fn start(engine: &Engine) {
    let Some(gap) = engine.summaries else {
        return;
    };
    if engine.files.is_none() || engine.summary_started.swap(true, Ordering::AcqRel) {
        return;
    }
    let engine = engine.clone();
    tokio::spawn(async move { run(engine, gap).await });
}

async fn run(engine: Engine, gap: Duration) {
    let started: String = loop {
        match sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')")
            .fetch_one(&engine.pool)
            .await
        {
            Ok(now) => break now,
            Err(error) => {
                tracing::warn!("the summariser could not start: {error}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    let mut waiting = std::pin::pin!(WAKE.notified());
    loop {
        waiting.as_mut().enable();
        match step(&engine, &started).await {
            Ok(Some(Done::Fresh)) => continue,
            Ok(Some(Done::Old)) => {
                tokio::time::sleep(gap).await;
                continue;
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!("summarising project files: {error:#}");
                tokio::time::sleep(gap.max(Duration::from_secs(1))).await;
            }
        }
        tokio::select! {
            () = waiting.as_mut() => {}
            () = tokio::time::sleep(IDLE) => {}
        }
        waiting.set(WAKE.notified());
    }
}

enum Done {
    /// A file read since this process started, or an overview.
    Fresh,
    /// A file read before, summarised now.
    Old,
}

/// Summarises one file, or else makes one project's overview. None when nothing is due.
async fn step(engine: &Engine, started: &str) -> anyhow::Result<Option<Done>> {
    let due: Option<Due> = sqlx::query_as(
        "SELECT pf.project_id, pf.file_id, pf.name, pf.tag, pf.pages, pf.text, \
         pf.added_at >= ? AS fresh, p.lang FROM project_files pf JOIN projects p ON p.id = pf.project_id \
         WHERE pf.status = 'ready' AND pf.summary IS NULL AND pf.summary_tries < ? \
         ORDER BY fresh DESC, pf.added_at DESC LIMIT 1",
    )
    .bind(started)
    .bind(MAX_TRIES)
    .fetch_optional(&engine.pool)
    .await?;
    if let Some(due) = due {
        let fresh = due.fresh;
        summarise(engine, due).await?;
        crate::ingest::poke();
        return Ok(Some(if fresh { Done::Fresh } else { Done::Old }));
    }
    // Only once every file of the project is read and summarised, so a batch gives one overview.
    let project: Option<(String, i64)> = sqlx::query_as(
        "SELECT p.id, p.overview_due FROM projects p WHERE p.overview_due != p.overview_made \
         AND NOT EXISTS (SELECT 1 FROM project_files pf WHERE pf.project_id = p.id \
         AND (pf.status IN ('queued', 'reading', 'indexing', 'uploading') \
         OR (pf.status = 'ready' AND pf.summary IS NULL AND pf.summary_tries < ?))) LIMIT 1",
    )
    .bind(MAX_TRIES)
    .fetch_optional(&engine.pool)
    .await?;
    let Some((project, due)) = project else {
        return Ok(None);
    };
    overview(engine, &project, due).await?;
    crate::ingest::poke();
    Ok(Some(Done::Fresh))
}

#[derive(sqlx::FromRow)]
struct Due {
    project_id: String,
    file_id: String,
    name: String,
    tag: String,
    pages: Option<i64>,
    text: String,
    fresh: bool,
    lang: String,
}

fn model(engine: &Engine) -> String {
    let cheap = crate::models::cheap(engine.offer);
    if crate::models::is_offered(cheap, &engine.default_model, engine.offer) {
        cheap.to_owned()
    } else {
        engine.default_model.clone()
    }
}

async fn ask(engine: &Engine, prompt: &str, input: String, limit: usize) -> Result<String, String> {
    let model = model(engine);
    let session = engine
        .sessions
        .create(&model, prompt.into(), Vec::new())
        .map_err(|e| e.to_string())?;
    let (text, usage) = crate::chat::map_section_text(session, input, limit).await?;
    let usage = crate::trace::Usage {
        input_tokens: usage.input_tokens,
        cached_input_tokens: usage.cached_input_tokens,
        output_tokens: usage.output_tokens,
        reasoning_tokens: usage.reasoning_tokens,
    };
    tracing::debug!(
        model,
        usd = crate::prices::cost(&model, &usage).map_or(0.0, |c| c.usd),
        "summarised for a project"
    );
    Ok(text)
}

async fn summarise(engine: &Engine, due: Due) -> anyhow::Result<()> {
    let chars = i64::try_from(due.text.chars().count()).unwrap_or(i64::MAX);
    let mut input = format!("File: {}\n", due.name);
    if !due.tag.is_empty() {
        let _ = writeln!(input, "Folder: {}", due.tag);
    }
    if let Some(pages) = due.pages {
        let _ = writeln!(input, "Pages: {pages}");
    }
    let headings = crate::projects::outline(&due.text);
    let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
    let titles: Vec<&str> = headings
        .iter()
        .filter(|h| h.level == top)
        .take(SAMPLE_HEADINGS)
        .map(|h| h.title.as_str())
        .collect();
    if !titles.is_empty() {
        let _ = write!(input, "\nChapters:\n{}\n", titles.join("\n"));
    }
    let _ = write!(input, "\nText:\n{}", sample(&due.text, SAMPLE_CHARS));
    let prompt = in_language(
        FILE_PROMPT,
        written_in(&sample(&due.text, SAMPLE_CHARS), &due.lang),
    );
    let made = ask(engine, &prompt, input, 4 * MAX_SUMMARY_CHARS)
        .await
        .and_then(|reply| parse(&reply).ok_or_else(|| format!("no summary in: {reply}")));
    match made {
        Ok((summary, topics)) => {
            sqlx::query(
                "UPDATE project_files SET summary = ?, topics = ? WHERE project_id = ? \
                 AND file_id = ? AND status = 'ready' AND summary IS NULL AND length(text) = ?",
            )
            .bind(summary)
            .bind(topics.join("; "))
            .bind(&due.project_id)
            .bind(&due.file_id)
            .bind(chars)
            .execute(&engine.pool)
            .await?;
        }
        Err(error) => {
            tracing::info!(
                project = %due.project_id,
                file = %due.file_id,
                "a project file was not summarised: {error}"
            );
            sqlx::query(
                "UPDATE project_files SET summary_tries = summary_tries + 1 \
                 WHERE project_id = ? AND file_id = ?",
            )
            .bind(&due.project_id)
            .bind(&due.file_id)
            .execute(&engine.pool)
            .await?;
        }
    }
    Ok(())
}

async fn overview(engine: &Engine, project: &str, due: i64) -> anyhow::Result<()> {
    let files: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT name, tag, summary, topics FROM project_files WHERE project_id = ? \
         AND status = 'ready' AND enabled = 1 AND summary IS NOT NULL ORDER BY tag, added_at, name",
    )
    .bind(project)
    .fetch_all(&engine.pool)
    .await?;
    // One file's summary already says what an overview would.
    let text = if files.len() < 2 {
        String::new()
    } else {
        let mut input = String::new();
        for (name, tag, summary, topics) in &files {
            if input.len() > OVERVIEW_INPUT_CHARS {
                break;
            }
            let path = if tag.is_empty() {
                name.clone()
            } else {
                format!("{tag}/{name}")
            };
            let _ = writeln!(input, "- {path}: {summary} Topics: {topics}");
        }
        let lang: String = sqlx::query_scalar("SELECT lang FROM projects WHERE id = ?")
            .bind(project)
            .fetch_one(&engine.pool)
            .await?;
        let prompt = in_language(OVERVIEW_PROMPT, written_in(&input, &lang));
        match ask(engine, &prompt, input, MAX_OVERVIEW_CHARS).await {
            Ok(text) => plain(&text),
            Err(error) => {
                // Given up until the files change again, so a failing model is not asked in a loop.
                tracing::info!(project, "no project overview: {error}");
                String::new()
            }
        }
    };
    sqlx::query("UPDATE projects SET overview = ?, overview_made = ? WHERE id = ?")
        .bind(text)
        .bind(due)
        .bind(project)
        .execute(&engine.pool)
        .await?;
    Ok(())
}

/// The start of `text` and evenly spaced stretches of the rest, within `limit` characters.
fn sample(text: &str, limit: usize) -> String {
    let total = text.chars().count();
    if total <= limit {
        return text.to_owned();
    }
    let piece = limit / 2 / STRETCHES;
    let chars: Vec<char> = text.chars().collect();
    let mut out: String = chars[..limit / 2].iter().collect();
    let rest = total - limit / 2;
    for i in 1..=STRETCHES {
        let at = (limit / 2 + rest * i / (STRETCHES + 1)).min(total - piece);
        out.push_str("\n[…]\n");
        out.extend(&chars[at..at + piece]);
    }
    out
}

/// The summary and topics from a reply in the asked-for form. The labels may come back in the
/// file's language.
fn parse(reply: &str) -> Option<(String, Vec<String>)> {
    let mut summary = Vec::new();
    let mut topics = Vec::new();
    for line in reply.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(listed) = labelled(line, &["topics", "теми", "основни теми"]) {
            topics.extend(
                listed
                    .split([';', '\n'])
                    .map(|t| t.trim().trim_end_matches('.').trim())
                    .filter(|t| !t.is_empty())
                    .map(|t| t.chars().take(MAX_TOPIC_CHARS).collect::<String>()),
            );
        } else if let Some(said) = labelled(line, &["summary", "резюме", "обобщение"])
        {
            summary.push(said);
        } else if topics.is_empty() {
            summary.push(line.to_owned());
        }
    }
    let summary = summary.join(" ");
    let summary = summary.trim();
    if summary.is_empty() {
        return None;
    }
    topics.truncate(MAX_TOPICS);
    Some((summary.chars().take(MAX_SUMMARY_CHARS).collect(), topics))
}

fn labelled(line: &str, names: &[&str]) -> Option<String> {
    let (head, rest) = line.trim_start_matches(['*', '#', ' ']).split_once(':')?;
    let head = head.trim_matches(['*', ' ']).to_lowercase();
    names
        .contains(&head.as_str())
        .then(|| rest.trim_matches(['*', ' ']).to_owned())
}

/// Topics as stored, one string with semicolons between them.
pub fn topics(stored: &str) -> Vec<String> {
    stored
        .split(';')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether the file's summary or topics name `about`, every word of it.
pub fn names(summary: &str, topics: &str, about: &str) -> bool {
    let held = format!("{summary} {topics}").to_lowercase();
    let words: Vec<String> = about
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_lowercase)
        .collect();
    !words.is_empty() && words.iter().all(|w| held.contains(w.as_str()))
}

pub async fn overview_of(pool: &SqlitePool, project: &str) -> anyhow::Result<String> {
    Ok(
        sqlx::query_scalar("SELECT overview FROM projects WHERE id = ?")
            .bind(project)
            .fetch_optional(pool)
            .await?
            .map(|text: String| plain(&text))
            .unwrap_or_default(),
    )
}

/// An overview as prose, for a model that answers in the file summaries' labelled form anyway.
fn plain(text: &str) -> String {
    let topics = if Lang::of_text(text) == Lang::Bg {
        "Теми"
    } else {
        "Topics"
    };
    text.lines()
        .map(|line| {
            if let Some(listed) = labelled(line, &["topics", "теми", "основни теми"])
            {
                format!("{topics}: {listed}")
            } else {
                labelled(line, &["summary", "резюме", "обобщение"])
                    .unwrap_or_else(|| line.to_owned())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overview_drops_the_labels_a_model_echoes() {
        assert_eq!(
            plain("Summary: Проектът е за генетика.\nTopics: Закони на Мендел; кръстоски"),
            "Проектът е за генетика.\nТеми: Закони на Мендел; кръстоски"
        );
        assert_eq!(
            plain("The project covers rent."),
            "The project covers rent."
        );
    }

    #[test]
    fn a_reply_gives_its_summary_and_topics_in_either_language() {
        let (summary, topics) = parse(
            "Summary: Lecture notes on eigenvalues.\nThey work two examples.\n\
             Topics: eigenvalues; eigenvectors; diagonalisation.",
        )
        .unwrap();
        assert_eq!(
            summary,
            "Lecture notes on eigenvalues. They work two examples."
        );
        assert_eq!(topics, ["eigenvalues", "eigenvectors", "diagonalisation"]);
        let (summary, topics) =
            parse("**Резюме:** Договор за наем на апартамент.\n**Теми:** наем; депозит").unwrap();
        assert_eq!(summary, "Договор за наем на апартамент.");
        assert_eq!(topics, ["наем", "депозит"]);
        assert!(parse("Topics: a; b").is_none());
        assert_eq!(
            parse("Just a sentence about it.").unwrap(),
            ("Just a sentence about it.".to_owned(), Vec::new())
        );
    }

    #[test]
    fn a_summary_is_bulgarian_for_a_bulgarian_file_or_project() {
        assert_eq!(
            written_in("Генетиката изучава наследствеността.", ""),
            Lang::Bg
        );
        assert_eq!(written_in("Genetics studies heredity.", "bg"), Lang::Bg);
        assert_eq!(written_in("Genetics studies heredity.", "en"), Lang::En);
        assert_eq!(written_in("Genetics studies heredity.", ""), Lang::En);
        assert!(in_language(FILE_PROMPT, Lang::Bg).contains("in Bulgarian"));
    }

    #[test]
    fn a_long_file_is_sampled_from_start_to_end() {
        let text = (0..10_000)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let shown = sample(&text, 2_000);
        assert!(shown.chars().count() < 2_100, "{}", shown.chars().count());
        assert!(shown.starts_with("w0 w1 "));
        assert!(shown.contains("w8"), "a stretch from near the end");
        assert_eq!(sample("short", 2_000), "short");
    }

    #[test]
    fn a_topic_is_named_when_every_word_of_it_is() {
        assert!(names(
            "Notes on eigenvalues.",
            "linear maps; Eigenvectors",
            "eigenvectors"
        ));
        assert!(!names("", "Депозит; наем", "депозита наем"));
        assert!(names("", "Депозит; наем", "депозит"));
        assert!(!names("Notes.", "", "of"));
    }
}

//! Study tools in a project: flashcards kept on an SM-2 schedule, and the
//! quizzes taken, so the project page can say what is due and what was missed.
//! The quiz and the cards themselves are written by the model in the reply.

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::post;
use serde::Deserialize;
use serde::Serialize;
use sqlx::FromRow;

use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;
use crate::db;

type ApiResult<T> = Result<T, ApiError>;

const MAX_CARDS: usize = 100;
const MAX_QUESTIONS: i64 = 100;
const MAX_CARD_CHARS: usize = 2_000;
const MAX_TITLE_CHARS: usize = 200;
const MAX_DUE: i64 = 200;
const RECENT_QUIZZES: i64 = 10;
const MIN_EASE: f64 = 1.3;
/// Topics kept in the project's note from quizzes, the latest missed first.
const MAX_WEAK_TOPICS: usize = 8;
const MAX_TOPIC_CHARS: usize = 80;
const WEAK_HEADINGS: [&str; 2] = ["Weak topics, from quizzes:", "Слаби теми от тестовете:"];

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects/{id}/study", get(overview))
        .route("/api/projects/{id}/cards", post(add_cards))
        .route("/api/projects/{id}/cards/due", get(due_cards))
        .route("/api/projects/{id}/cards/anki", get(anki_export))
        .route("/api/projects/{id}/cards/{card}/review", post(review_card))
        .route("/api/projects/{id}/quizzes", post(add_quiz))
}

/// How well a card was remembered, as the four buttons say it.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Again,
    Hard,
    Good,
    Easy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Schedule {
    pub ease: f64,
    pub interval_days: i64,
    pub reps: i64,
    pub lapses: i64,
}

impl Grade {
    /// SM-2's 0-5 answer quality.
    fn quality(self) -> f64 {
        match self {
            Self::Again => 1.0,
            Self::Hard => 3.0,
            Self::Good => 4.0,
            Self::Easy => 5.0,
        }
    }
}

/// The next schedule after a review. A forgotten card is due again today and
/// starts over; a remembered one waits one day, then six, then grows by its ease.
pub fn next(schedule: Schedule, grade: Grade) -> Schedule {
    let q = grade.quality();
    let ease = (schedule.ease + 0.1 - (5.0 - q) * (0.08 + (5.0 - q) * 0.02)).max(MIN_EASE);
    if grade == Grade::Again {
        return Schedule {
            ease,
            interval_days: 0,
            reps: 0,
            lapses: schedule.lapses + 1,
        };
    }
    let interval_days = match schedule.reps {
        0 => 1,
        1 if grade == Grade::Hard => 3,
        1 => 6,
        _ => {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let grown = (schedule.interval_days.max(1) as f64 * ease).round() as i64;
            let grown = if grade == Grade::Hard {
                (schedule.interval_days.max(1) + 1).max(grown * 4 / 5)
            } else {
                grown
            };
            grown.max(schedule.interval_days + 1)
        }
    };
    let interval_days = if grade == Grade::Easy && schedule.reps < 2 {
        interval_days * 2
    } else {
        interval_days
    };
    Schedule {
        ease,
        interval_days,
        reps: schedule.reps + 1,
        lapses: schedule.lapses,
    }
}

async fn owned(engine: &Engine, user: &str, project: &str) -> ApiResult<()> {
    if crate::projects::role(&engine.pool, user, project)
        .await?
        .is_some()
    {
        Ok(())
    } else {
        Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such project",
        ))
    }
}

fn clipped(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

#[derive(Deserialize)]
struct NewCard {
    front: String,
    back: String,
    #[serde(default)]
    source_title: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    page: Option<i64>,
}

#[derive(Deserialize)]
struct NewCards {
    #[serde(default)]
    deck: String,
    cards: Vec<NewCard>,
}

#[derive(Serialize)]
struct Added {
    added: u64,
    /// Already kept, by the same front.
    kept: u64,
}

/// A card already kept, by its front, is left with its schedule.
async fn add_cards(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewCards>,
) -> ApiResult<(StatusCode, Json<Added>)> {
    owned(&engine, &user, &id).await?;
    if body.cards.is_empty() || body.cards.len() > MAX_CARDS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("1 to {MAX_CARDS} cards at a time"),
        ));
    }
    let deck = clipped(&body.deck, MAX_TITLE_CHARS);
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    let (mut added, mut kept) = (0, 0);
    for card in &body.cards {
        let front = clipped(&card.front, MAX_CARD_CHARS);
        let back = clipped(&card.back, MAX_CARD_CHARS);
        if front.is_empty() || back.is_empty() {
            continue;
        }
        let done = sqlx::query(
            "INSERT INTO study_cards (id, user_id, project_id, deck, front, back, source_title, source_url, page) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (user_id, project_id, front) DO NOTHING",
        )
        .bind(db::new_id())
        .bind(&user)
        .bind(&id)
        .bind(&deck)
        .bind(front)
        .bind(back)
        .bind(card.source_title.as_deref().map(|t| clipped(t, MAX_TITLE_CHARS)))
        .bind(card.source_url.as_deref().map(|u| clipped(u, MAX_CARD_CHARS)))
        .bind(card.page.filter(|p| *p > 0))
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
        if done.rows_affected() == 1 {
            added += 1;
        } else {
            kept += 1;
        }
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok((StatusCode::CREATED, Json(Added { added, kept })))
}

#[derive(Serialize, FromRow)]
struct Card {
    id: String,
    deck: String,
    front: String,
    back: String,
    source_title: Option<String>,
    source_url: Option<String>,
    page: Option<i64>,
    reps: i64,
    due_on: String,
}

async fn due_cards(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<Card>>> {
    owned(&engine, &user, &id).await?;
    let cards = sqlx::query_as::<_, Card>(
        "SELECT id, deck, front, back, source_title, source_url, page, reps, due_on FROM study_cards \
         WHERE user_id = ? AND project_id = ? AND due_on <= date('now') \
         ORDER BY due_on, created_at LIMIT ?",
    )
    .bind(&user)
    .bind(&id)
    .bind(MAX_DUE)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(cards))
}

/// Every kept card as a text file Anki (2.1.55 or later) imports as it is:
/// the header lines pick the note type and columns, and the card's id as the
/// note's guid makes a second import update the cards instead of doubling them.
async fn anki_export(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    owned(&engine, &user, &id).await?;
    let project: String = sqlx::query_scalar("SELECT name FROM projects WHERE id = ?")
        .bind(&id)
        .fetch_one(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let cards: Vec<AnkiCard> = sqlx::query_as(
        "SELECT id, deck, front, back, source_title, page FROM study_cards \
         WHERE user_id = ? AND project_id = ? ORDER BY created_at",
    )
    .bind(&user)
    .bind(&id)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let name = crate::docs::filename(&format!("{project} Anki"), "text/plain");
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/plain; charset=utf-8".to_owned(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"anki.txt\"; filename*=UTF-8''{}",
                    crate::api::percent(&name)
                ),
            ),
        ],
        anki_text(&project, &cards),
    )
        .into_response())
}

#[derive(FromRow)]
pub struct AnkiCard {
    pub id: String,
    pub deck: String,
    pub front: String,
    pub back: String,
    pub source_title: Option<String>,
    pub page: Option<i64>,
}

pub fn anki_text(project: &str, cards: &[AnkiCard]) -> String {
    let mut out = String::from(
        "#separator:tab\n#html:true\n#notetype:Basic\n#deck column:3\n#tags column:4\n#guid column:5\n",
    );
    let project = match deck_part(project) {
        name if name.is_empty() => "Dancho".to_owned(),
        name => name,
    };
    for card in cards {
        let mut back = anki_html(&card.back);
        let source = match (&card.source_title, card.page) {
            (Some(title), Some(page)) => Some(format!("{title}, p. {page}")),
            (Some(title), None) => Some(title.clone()),
            (None, Some(page)) => Some(format!("p. {page}")),
            (None, None) => None,
        };
        if let Some(source) = source {
            back.push_str("<br><small>");
            back.push_str(&escape_html(&source));
            back.push_str("</small>");
        }
        let deck = match deck_part(&card.deck) {
            deck if deck.is_empty() => project.clone(),
            deck => format!("{project}::{deck}"),
        };
        let fields = [
            anki_html(&card.front),
            back,
            deck,
            "dancho".to_owned(),
            format!("dancho-{}", card.id),
        ];
        let row: Vec<String> = fields.iter().map(|f| quoted(f)).collect();
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    out
}

/// Every field quoted, so a tab, newline or quote inside one cannot split it.
fn quoted(field: &str) -> String {
    format!("\"{}\"", field.replace('"', "\"\""))
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// "::" nests decks in Anki, so it does not stay inside one name.
fn deck_part(name: &str) -> String {
    name.replace("::", ":")
        .replace(['\t', '\n', '\r'], " ")
        .trim()
        .to_owned()
}

/// A card's Markdown as the HTML Anki shows: bold kept, lines broken, and
/// LaTeX moved from `$...$` to the `\(...\)` and `\[...\]` that Anki typesets.
pub fn anki_html(text: &str) -> String {
    let text = escape_html(text.trim())
        .replace('\t', " ")
        .replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find('$') {
        let display = rest[at..].starts_with("$$");
        let open = if display { 2 } else { 1 };
        let after = &rest[at + open..];
        let close = if display {
            after.find("$$")
        } else {
            after.find('$')
        };
        match close {
            Some(end) if end > 0 && !after[..end].contains("\n\n") => {
                out.push_str(&rest[..at]);
                out.push_str(if display { "\\[" } else { "\\(" });
                out.push_str(&after[..end]);
                out.push_str(if display { "\\]" } else { "\\)" });
                rest = &after[end + open..];
            }
            _ => {
                out.push_str(&rest[..at + open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    bold(&out).replace('\n', "<br>")
}

fn bold(text: &str) -> String {
    let parts: Vec<&str> = text.split("**").collect();
    if parts.len().is_multiple_of(2) {
        return text.to_owned();
    }
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 {
            out.push_str("<b>");
            out.push_str(part);
            out.push_str("</b>");
        } else {
            out.push_str(part);
        }
    }
    out
}

#[derive(Deserialize)]
struct Review {
    grade: Grade,
}

#[derive(Serialize)]
struct Reviewed {
    due_on: String,
    interval_days: i64,
}

async fn review_card(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path((id, card)): Path<(String, String)>,
    Json(body): Json<Review>,
) -> ApiResult<Json<Reviewed>> {
    owned(&engine, &user, &id).await?;
    let row: Option<(f64, i64, i64, i64)> = sqlx::query_as(
        "SELECT ease, interval_days, reps, lapses FROM study_cards \
         WHERE id = ? AND user_id = ? AND project_id = ?",
    )
    .bind(&card)
    .bind(&user)
    .bind(&id)
    .fetch_optional(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let Some((ease, interval_days, reps, lapses)) = row else {
        return Err(ApiError::coded(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such card",
        ));
    };
    let after = next(
        Schedule {
            ease,
            interval_days,
            reps,
            lapses,
        },
        body.grade,
    );
    let due_on: String = sqlx::query_scalar(
        "UPDATE study_cards SET ease = ?, interval_days = ?, reps = ?, lapses = ?, \
         due_on = date('now', '+' || ? || ' days'), \
         reviewed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? RETURNING due_on",
    )
    .bind(after.ease)
    .bind(after.interval_days)
    .bind(after.reps)
    .bind(after.lapses)
    .bind(after.interval_days)
    .bind(&card)
    .fetch_one(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(Reviewed {
        due_on,
        interval_days: after.interval_days,
    }))
}

#[derive(Deserialize)]
struct NewQuiz {
    title: String,
    score: i64,
    total: i64,
    /// The questions answered wrongly, as asked.
    #[serde(default)]
    missed: Vec<String>,
    /// Topics with a question missed, and topics whose questions were all right.
    #[serde(default)]
    weak: Vec<String>,
    #[serde(default)]
    strong: Vec<String>,
    #[serde(default)]
    lang: crate::lang::Lang,
}

async fn add_quiz(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<NewQuiz>,
) -> ApiResult<StatusCode> {
    owned(&engine, &user, &id).await?;
    if !(1..=MAX_QUESTIONS).contains(&body.total) || !(0..=body.total).contains(&body.score) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "the score is out of range",
        ));
    }
    let missed: Vec<String> = body
        .missed
        .iter()
        .take(MAX_CARDS)
        .map(|q| clipped(q, MAX_CARD_CHARS))
        .collect();
    let mut tx = engine.pool.begin().await.map_err(anyhow::Error::from)?;
    sqlx::query(
        "INSERT INTO study_quizzes (id, user_id, project_id, title, score, total, missed) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(db::new_id())
    .bind(&user)
    .bind(&id)
    .bind(clipped(&body.title, MAX_TITLE_CHARS))
    .bind(body.score)
    .bind(body.total)
    .bind(serde_json::to_string(&missed).map_err(anyhow::Error::from)?)
    .execute(&mut *tx)
    .await
    .map_err(anyhow::Error::from)?;
    if !body.weak.is_empty() || !body.strong.is_empty() {
        let memory: String = sqlx::query_scalar("SELECT memory FROM projects WHERE id = ?")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
        let note = with_weak_topics(&memory, &body.weak, &body.strong, body.lang);
        if note != memory {
            sqlx::query(
                "UPDATE projects SET memory = ?, \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
            )
            .bind(&note)
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
        }
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(StatusCode::CREATED)
}

/// The project's note with its weak-topics section brought up to date: topics
/// just missed go first, those answered right since leave, and the oldest go
/// once there are too many or the note would pass its length.
pub fn with_weak_topics(
    memory: &str,
    weak: &[String],
    strong: &[String],
    lang: crate::lang::Lang,
) -> String {
    let lines: Vec<&str> = memory.lines().collect();
    let mut kept_lines = Vec::new();
    let mut known = Vec::new();
    let mut heading = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some(h) = WEAK_HEADINGS.iter().find(|h| line == **h) {
            heading = Some(*h);
            i += 1;
            while let Some(item) = lines.get(i).and_then(|l| l.trim().strip_prefix("- ")) {
                known.push(item.trim().to_owned());
                i += 1;
            }
            continue;
        }
        kept_lines.push(lines[i]);
        i += 1;
    }
    let rest = kept_lines.join("\n").trim().to_owned();
    let key = |t: &str| t.trim().to_lowercase();
    let clean = |t: &String| -> Option<String> {
        let t: String = t
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_TOPIC_CHARS)
            .collect();
        (!t.is_empty()).then_some(t)
    };
    let weak: Vec<String> = weak.iter().filter_map(clean).collect();
    let passed: Vec<String> = strong
        .iter()
        .filter_map(clean)
        .map(|t| key(&t))
        .filter(|t| !weak.iter().any(|w| key(w) == *t))
        .collect();
    let mut topics: Vec<String> = Vec::new();
    for topic in weak.into_iter().chain(known) {
        if !passed.contains(&key(&topic)) && !topics.iter().any(|t| key(t) == key(&topic)) {
            topics.push(topic);
        }
    }
    topics.truncate(MAX_WEAK_TOPICS);
    let heading = heading.unwrap_or(match lang {
        crate::lang::Lang::En => WEAK_HEADINGS[0],
        crate::lang::Lang::Bg => WEAK_HEADINGS[1],
    });
    loop {
        let note = if topics.is_empty() {
            rest.clone()
        } else {
            let list: Vec<String> = topics.iter().map(|t| format!("- {t}")).collect();
            let section = format!("{heading}\n{}", list.join("\n"));
            if rest.is_empty() {
                section
            } else {
                format!("{rest}\n\n{section}")
            }
        };
        if topics.is_empty() || note.chars().count() <= crate::projects::MAX_MEMORY_CHARS {
            return note;
        }
        topics.pop();
    }
}

#[derive(Serialize)]
struct Quiz {
    title: String,
    score: i64,
    total: i64,
    missed: Vec<String>,
    taken_at: String,
}

#[derive(Serialize)]
struct Overview {
    cards: i64,
    due: i64,
    /// When the next card falls due, if none is due now.
    next_due: Option<String>,
    quizzes: Vec<Quiz>,
}

async fn overview(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Overview>> {
    owned(&engine, &user, &id).await?;
    let (cards, due, next_due): (i64, i64, Option<String>) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(due_on <= date('now')), 0), \
         MIN(CASE WHEN due_on > date('now') THEN due_on END) \
         FROM study_cards WHERE user_id = ? AND project_id = ?",
    )
    .bind(&user)
    .bind(&id)
    .fetch_one(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let quizzes: Vec<(String, i64, i64, String, String)> = sqlx::query_as(
        "SELECT title, score, total, missed, taken_at FROM study_quizzes \
         WHERE user_id = ? AND project_id = ? ORDER BY taken_at DESC LIMIT ?",
    )
    .bind(&user)
    .bind(&id)
    .bind(RECENT_QUIZZES)
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let quizzes = quizzes
        .into_iter()
        .map(|(title, score, total, missed, taken_at)| Quiz {
            title,
            score,
            total,
            missed: serde_json::from_str(&missed).unwrap_or_default(),
            taken_at,
        })
        .collect();
    Ok(Json(Overview {
        cards,
        due,
        next_due,
        quizzes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: Schedule = Schedule {
        ease: 2.5,
        interval_days: 0,
        reps: 0,
        lapses: 0,
    };

    #[test]
    fn remembered_cards_wait_one_day_then_six_then_grow() {
        let first = next(NEW, Grade::Good);
        assert_eq!((first.interval_days, first.reps), (1, 1));
        let second = next(first, Grade::Good);
        assert_eq!(second.interval_days, 6);
        let third = next(second, Grade::Good);
        assert_eq!(third.interval_days, 15);
        assert!((third.ease - 2.5).abs() < 1e-9);
    }

    #[test]
    fn a_forgotten_card_is_due_today_and_loses_ease() {
        let learnt = next(next(NEW, Grade::Good), Grade::Good);
        let lapsed = next(learnt, Grade::Again);
        assert_eq!(
            (lapsed.interval_days, lapsed.reps, lapsed.lapses),
            (0, 0, 1)
        );
        assert!(lapsed.ease < learnt.ease);
        assert_eq!(next(lapsed, Grade::Good).interval_days, 1);
    }

    #[test]
    fn hard_grows_slower_than_good_and_easy_faster() {
        let learnt = next(next(NEW, Grade::Good), Grade::Good);
        let hard = next(learnt, Grade::Hard).interval_days;
        let good = next(learnt, Grade::Good).interval_days;
        let easy = next(learnt, Grade::Easy).interval_days;
        assert!(hard > learnt.interval_days && hard < good && good < easy);
        assert_eq!(next(NEW, Grade::Easy).interval_days, 2);
    }

    fn topics(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn missed_topics_are_kept_in_the_note_until_answered_right() {
        use crate::lang::Lang;
        let note = with_weak_topics("Exam on 3 June.", &topics(&["Limits"]), &[], Lang::En);
        assert_eq!(
            note,
            "Exam on 3 June.\n\nWeak topics, from quizzes:\n- Limits"
        );
        let note = with_weak_topics(
            &note,
            &topics(&["Derivatives", "limits "]),
            &topics(&["Series"]),
            Lang::Bg,
        );
        assert_eq!(
            note, "Exam on 3 June.\n\nWeak topics, from quizzes:\n- Derivatives\n- limits",
            "a known heading is kept, and a topic is not listed twice"
        );
        let note = with_weak_topics(&note, &[], &topics(&["LIMITS", "Derivatives"]), Lang::En);
        assert_eq!(note, "Exam on 3 June.", "an empty section goes");
    }

    #[test]
    fn the_weak_topics_stay_within_their_count_and_the_note_length() {
        use crate::lang::Lang;
        let many: Vec<String> = (0..20).map(|i| format!("Topic {i}")).collect();
        let note = with_weak_topics("", &many, &[], Lang::Bg);
        assert!(note.starts_with("Слаби теми от тестовете:\n- Topic 0"));
        assert_eq!(note.lines().count(), 1 + MAX_WEAK_TOPICS);
        let full = "x".repeat(crate::projects::MAX_MEMORY_CHARS - 40);
        let note = with_weak_topics(&full, &many, &[], Lang::En);
        assert!(note.chars().count() <= crate::projects::MAX_MEMORY_CHARS);
        assert!(note.ends_with("- Topic 0"));
    }

    #[test]
    fn anki_rows_are_quoted_html_with_mathjax_and_nested_decks() {
        let card = AnkiCard {
            id: "c1".into(),
            deck: "Глава 5".into(),
            front: "What is **$\\frac{a}{b}$**?\tA \"ratio\"".into(),
            back: "a < b\n$$x^2$$ costs $5".into(),
            source_title: Some("Book.pdf".into()),
            page: Some(41),
        };
        let text = anki_text("Maths::Year 1", &[card]);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("#separator:tab"));
        assert!(text.contains("#html:true\n#notetype:Basic\n#deck column:3\n"));
        let row = text.lines().last().unwrap();
        let fields: Vec<&str> = row.split('\t').collect();
        assert_eq!(fields.len(), 5, "{row}");
        assert_eq!(
            fields[0],
            "\"What is <b>\\(\\frac{a}{b}\\)</b>? A \"\"ratio\"\"\""
        );
        assert_eq!(
            fields[1],
            "\"a &lt; b<br>\\[x^2\\] costs $5<br><small>Book.pdf, p. 41</small>\""
        );
        assert_eq!(fields[2], "\"Maths:Year 1::Глава 5\"");
        assert_eq!(fields[4], "\"dancho-c1\"");
    }

    #[test]
    fn ease_never_falls_below_its_floor() {
        let mut card = NEW;
        for _ in 0..20 {
            card = next(card, Grade::Again);
        }
        assert!((card.ease - MIN_EASE).abs() < 1e-9);
    }
}

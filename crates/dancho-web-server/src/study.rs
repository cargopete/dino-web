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

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/projects/{id}/study", get(overview))
        .route("/api/projects/{id}/cards", post(add_cards))
        .route("/api/projects/{id}/cards/due", get(due_cards))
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
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    Ok(StatusCode::CREATED)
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

    #[test]
    fn ease_never_falls_below_its_floor() {
        let mut card = NEW;
        for _ in 0..20 {
            card = next(card, Grade::Again);
        }
        assert!((card.ease - MIN_EASE).abs() < 1e-9);
    }
}

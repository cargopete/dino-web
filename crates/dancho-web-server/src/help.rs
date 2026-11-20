//! Help Dancho: a bank of questions a person answers a few at a time. Each answer
//! is kept the moment it is given, shapes that person's replies when it says how
//! they like them, and adds to what the operators see across everyone.

use std::collections::HashMap;
use std::sync::LazyLock;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::put;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;

use crate::admin::Admin;
use crate::api::ApiError;
use crate::auth::CurrentUser;
use crate::chat::Engine;

type ApiResult<T> = Result<T, ApiError>;

const MAX_TEXT_CHARS: usize = 2_000;
/// What a reply's prompt is given of the answers, at most.
const MAX_PROFILE_CHARS: usize = 2_500;
/// One free answer in the prompt, at most.
const MAX_PROFILE_ANSWER_CHARS: usize = 300;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub bg: String,
    pub en: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unlock {
    pub question: String,
    pub any: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: String,
    pub title: Text,
    pub sensitive: bool,
    pub unlock: Option<Unlock>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub id: String,
    pub bg: String,
    pub en: String,
    /// What Dancho does once it is picked: completes "Dancho will now …".
    pub says: Option<Text>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub a: Text,
    pub b: Text,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Single,
    Multi,
    Scale,
    Nps,
    Text,
    Yesno,
    Rank,
    Pair,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub section: String,
    pub v: i64,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub q: Text,
    pub hint: Option<Text>,
    pub options: Vec<Choice>,
    pub other: bool,
    pub optional: bool,
    pub unlock: Option<Unlock>,
    pub profile: bool,
    pub min: Option<Text>,
    pub max: Option<Text>,
    pub pair: Option<Pair>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bank {
    pub version: i64,
    pub sections: Vec<Section>,
    pub questions: Vec<Question>,
}

impl Bank {
    fn question(&self, id: &str) -> Option<&Question> {
        self.questions.iter().find(|q| q.id == id)
    }

    fn section(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// Shown to this person: its section and itself unlocked by what they answered.
    fn unlocked(&self, question: &Question, answers: &Answers) -> bool {
        let open = |unlock: &Option<Unlock>| {
            unlock.as_ref().is_none_or(|u| {
                answers.get(&u.question).is_some_and(|a| {
                    a.status == "answered"
                        && a.choices().iter().any(|c| u.any.iter().any(|w| w == c))
                })
            })
        };
        open(&question.unlock)
            && self
                .section(&question.section)
                .is_some_and(|s| open(&s.unlock))
    }

    /// Shown now or still able to be: no answer so far has ruled it out.
    fn possible(&self, question: &Question, answers: &Answers) -> bool {
        let open = |unlock: &Option<Unlock>| {
            unlock
                .as_ref()
                .is_none_or(|u| match answers.get(&u.question) {
                    Some(a) if a.status == "answered" => {
                        a.choices().iter().any(|c| u.any.iter().any(|w| w == c))
                    }
                    Some(a) if a.status == "never" => false,
                    _ => self
                        .question(&u.question)
                        .is_none_or(|gate| self.possible(gate, answers)),
                })
        };
        open(&question.unlock)
            && self
                .section(&question.section)
                .is_some_and(|s| open(&s.unlock))
    }
}

pub static BANK: LazyLock<Bank> = LazyLock::new(|| {
    serde_json::from_str(include_str!("help_questions.json")).expect("help_questions.json")
});

#[derive(Serialize, Clone)]
pub struct Answer {
    status: String,
    value: Option<Value>,
    updated_at: String,
}

impl Answer {
    fn choices(&self) -> Vec<&str> {
        self.value
            .as_ref()
            .and_then(|v| v["choices"].as_array())
            .map(|c| c.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }
}

type Answers = HashMap<String, Answer>;

async fn answers(pool: &SqlitePool, user: &str) -> anyhow::Result<Answers> {
    let rows: Vec<(String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT question_id, status, value, updated_at FROM help_answers WHERE user_id = ?",
    )
    .bind(user)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, status, value, updated_at)| {
            let value = value.and_then(|v| serde_json::from_str(&v).ok());
            (
                id,
                Answer {
                    status,
                    value,
                    updated_at,
                },
            )
        })
        .collect())
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Progress {
    answered: usize,
    declined: usize,
    /// The questions this person is shown, with what they answered so far.
    total: usize,
}

fn progress(bank: &Bank, answers: &Answers) -> Progress {
    let shown: Vec<&Question> = bank
        .questions
        .iter()
        .filter(|q| bank.unlocked(q, answers))
        .collect();
    let with = |status: &str| {
        shown
            .iter()
            .filter(|q| answers.get(&q.id).is_some_and(|a| a.status == status))
            .count()
    };
    // Counted out of every question that may still come, so answering never adds to the total.
    Progress {
        answered: with("answered"),
        declined: with("never"),
        total: bank
            .questions
            .iter()
            .filter(|q| bank.possible(q, answers))
            .count(),
    }
}

/// An answer as kept, checked against its question; an error says what is wrong.
fn checked(question: &Question, value: &Value) -> Result<Value, String> {
    let text = |key: &str| -> Result<Option<String>, String> {
        match &value[key] {
            Value::Null => Ok(None),
            Value::String(s) => {
                let s = s.trim();
                if s.chars().count() > MAX_TEXT_CHARS {
                    return Err(format!("{key} is longer than {MAX_TEXT_CHARS} characters"));
                }
                Ok((!s.is_empty()).then(|| s.to_owned()))
            }
            _ => Err(format!("{key} is not text")),
        }
    };
    let ids = |key: &str| -> Result<Vec<String>, String> {
        let Some(list) = value[key].as_array() else {
            return Ok(Vec::new());
        };
        let mut seen = Vec::new();
        for id in list {
            let id = id
                .as_str()
                .ok_or_else(|| format!("{key} holds a non-text id"))?;
            if !question.options.iter().any(|o| o.id == id) {
                return Err(format!("{id} is not an option"));
            }
            if !seen.iter().any(|s| s == id) {
                seen.push(id.to_owned());
            }
        }
        Ok(seen)
    };
    let other = if question.other { text("other")? } else { None };
    match question.kind {
        Kind::Single | Kind::Yesno | Kind::Multi => {
            let choices = ids("choices")?;
            let most = if question.kind == Kind::Multi {
                usize::MAX
            } else {
                1
            };
            if choices.len() > most || (choices.is_empty() && other.is_none()) {
                return Err("pick one".into());
            }
            Ok(json!({ "choices": choices, "other": other }))
        }
        Kind::Scale | Kind::Nps => {
            let (low, high) = if question.kind == Kind::Scale {
                (1, 5)
            } else {
                (0, 10)
            };
            match value["number"].as_i64() {
                Some(n) if (low..=high).contains(&n) => Ok(json!({ "number": n })),
                _ => Err(format!("a number from {low} to {high}")),
            }
        }
        Kind::Text => match text("text")? {
            Some(text) => Ok(json!({ "text": text })),
            None => Err("nothing written".into()),
        },
        Kind::Rank => {
            let order = ids("order")?;
            if order.len() != question.options.len() {
                return Err("rank every option".into());
            }
            Ok(json!({ "order": order }))
        }
        Kind::Pair => match value["pick"].as_str() {
            Some(pick @ ("a" | "b")) => Ok(json!({ "pick": pick })),
            _ => Err("pick a or b".into()),
        },
    }
}

/// What an answer says, in English, for the prompt.
fn told(question: &Question, value: &Value) -> Option<String> {
    let label = |id: &str| {
        question
            .options
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.en.as_str())
    };
    let list = |key: &str| -> Vec<&str> {
        value[key]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .filter_map(label)
                    .collect()
            })
            .unwrap_or_default()
    };
    let said = match question.kind {
        Kind::Single | Kind::Yesno | Kind::Multi => {
            let mut said = list("choices");
            if let Some(other) = value["other"].as_str() {
                said.push(other);
            }
            said.join(", ")
        }
        Kind::Scale => format!("{} of 5", value["number"].as_i64()?),
        Kind::Nps => format!("{} of 10", value["number"].as_i64()?),
        Kind::Text => value["text"].as_str()?.to_owned(),
        Kind::Rank => list("order").join(" > "),
        Kind::Pair => {
            let pair = question.pair.as_ref()?;
            let picked = if value["pick"].as_str()? == "a" {
                &pair.a
            } else {
                &pair.b
            };
            format!("preferred this sample: \"{}\"", picked.en)
        }
    };
    let said: String = said.chars().take(MAX_PROFILE_ANSWER_CHARS).collect();
    (!said.is_empty()).then_some(said)
}

#[derive(Serialize)]
pub struct Said {
    section: String,
    bg: String,
    en: String,
}

/// What the answers ask of Dancho, as the page shows it after a section.
fn said(bank: &Bank, answers: &Answers) -> Vec<Said> {
    let mut out = Vec::new();
    for question in bank
        .questions
        .iter()
        .filter(|q| q.profile && bank.unlocked(q, answers))
    {
        let Some(answer) = answers.get(&question.id).filter(|a| a.status == "answered") else {
            continue;
        };
        for id in answer.choices() {
            if let Some(says) = question
                .options
                .iter()
                .find(|o| o.id == id)
                .and_then(|o| o.says.as_ref())
            {
                out.push(Said {
                    section: question.section.clone(),
                    bg: says.bg.clone(),
                    en: says.en.clone(),
                });
            }
        }
    }
    out
}

/// The answers that shape replies, for a reply's prompt. Empty with none.
fn profile(bank: &Bank, answers: &Answers) -> String {
    let mut lines = String::new();
    for question in bank
        .questions
        .iter()
        .filter(|q| q.profile && bank.unlocked(q, answers))
    {
        let Some(answer) = answers.get(&question.id).filter(|a| a.status == "answered") else {
            continue;
        };
        let Some(value) = &answer.value else {
            continue;
        };
        let says: Vec<&str> = answer
            .choices()
            .into_iter()
            .filter_map(|id| question.options.iter().find(|o| o.id == id)?.says.as_ref())
            .map(|s| s.en.as_str())
            .collect();
        let line = if says.is_empty() {
            match told(question, value) {
                Some(said) => format!("- {} {said}", question.q.en),
                None => continue,
            }
        } else {
            format!("- {}", says.join("; "))
        };
        if lines.chars().count() + line.chars().count() > MAX_PROFILE_CHARS {
            break;
        }
        lines.push_str(&line);
        lines.push('\n');
    }
    lines
}

/// The block a reply's prompt gets from this person's answers, or nothing.
pub async fn profile_rule(pool: &SqlitePool, user: &str) -> anyhow::Result<String> {
    let answers = answers(pool, user).await?;
    let lines = profile(&BANK, &answers);
    if lines.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "\n\nWhat the person told you about themselves and how they like replies, on the Help \
         Dancho page, where they can change it. Lines starting with a question are their answer \
         to it; the others are how they want you to reply, which you follow unless they ask \
         otherwise in the chat:\n<profile>\n{lines}</profile>"
    ))
}

pub fn routes() -> Router<Engine> {
    Router::new()
        .route("/api/help", get(show))
        .route("/api/help/progress", get(show_progress))
        .route("/api/help/answers", axum::routing::delete(forget_all))
        .route("/api/help/answers/{id}", put(answer).delete(forget))
        .route("/api/admin/help", get(results))
}

#[derive(Serialize)]
struct Page {
    bank: &'static Bank,
    answers: Answers,
    progress: Progress,
    said: Vec<Said>,
}

async fn page(engine: &Engine, user: &str) -> ApiResult<Json<Page>> {
    let answers = answers(&engine.pool, user).await?;
    Ok(Json(Page {
        progress: progress(&BANK, &answers),
        said: said(&BANK, &answers),
        bank: &BANK,
        answers,
    }))
}

async fn show(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Page>> {
    page(&engine, &user).await
}

async fn show_progress(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Progress>> {
    let answers = answers(&engine.pool, &user).await?;
    Ok(Json(progress(&BANK, &answers)))
}

#[derive(Deserialize)]
struct Given {
    value: Option<Value>,
    /// `later` or `never`, in place of a value.
    status: Option<String>,
}

async fn answer(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(given): Json<Given>,
) -> ApiResult<Json<Page>> {
    let question = BANK
        .question(&id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such question"))?;
    let (status, value) = match (given.status.as_deref(), &given.value) {
        (Some(status @ ("later" | "never")), None) => (status, None),
        (None, Some(value)) => (
            "answered",
            Some(checked(question, value).map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e))?),
        ),
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "give a value, or a status of later or never",
            ));
        }
    };
    sqlx::query(
        "INSERT INTO help_answers (user_id, question_id, version, status, value) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT (user_id, question_id) DO UPDATE SET version = excluded.version, \
         status = excluded.status, value = excluded.value, \
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(&user)
    .bind(&id)
    .bind(question.v)
    .bind(status)
    .bind(value.map(|v| v.to_string()))
    .execute(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    page(&engine, &user).await
}

async fn forget(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Page>> {
    sqlx::query("DELETE FROM help_answers WHERE user_id = ? AND question_id = ?")
        .bind(&user)
        .bind(&id)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    page(&engine, &user).await
}

async fn forget_all(
    State(engine): State<Engine>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Page>> {
    sqlx::query("DELETE FROM help_answers WHERE user_id = ?")
        .bind(&user)
        .execute(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    page(&engine, &user).await
}

/// One answer as tallied: its status, value and day.
type Row<'a> = (&'a str, Option<Value>, &'a str);

/// Counts are far below where f64 loses whole numbers.
fn real(n: i64) -> f64 {
    f64::from(i32::try_from(n).unwrap_or(i32::MAX))
}

#[derive(Serialize, Default)]
struct Tally {
    id: String,
    respondents: i64,
    later: i64,
    declined: i64,
    /// Per option: picks, or for a ranking the mean place, first being 1.
    options: Vec<(String, f64)>,
    /// Per number from the lowest: how many gave it.
    numbers: Vec<i64>,
    mean: Option<f64>,
    picks: (i64, i64),
    /// Free answers, newest first, with no one's name on them.
    texts: Vec<(String, String)>,
}

/// Every question with what everyone answered, for the operators.
async fn results(State(engine): State<Engine>, _: Admin) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT question_id, status, value, updated_at FROM help_answers ORDER BY updated_at DESC",
    )
    .fetch_all(&engine.pool)
    .await
    .map_err(anyhow::Error::from)?;
    let people: i64 = sqlx::query_scalar("SELECT count(DISTINCT user_id) FROM help_answers")
        .fetch_one(&engine.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let mut by: HashMap<&str, Vec<Row>> = HashMap::new();
    for (id, status, value, at) in &rows {
        by.entry(id.as_str()).or_default().push((
            status.as_str(),
            value.as_deref().and_then(|v| serde_json::from_str(v).ok()),
            at.as_str(),
        ));
    }
    let tallies: Vec<Tally> = BANK
        .questions
        .iter()
        .map(|q| {
            tally(
                q,
                by.get(q.id.as_str()).map(Vec::as_slice).unwrap_or_default(),
            )
        })
        .collect();
    Ok(Json(
        json!({ "people": people, "bank": &*BANK, "tallies": tallies }),
    ))
}

fn tally(question: &Question, rows: &[Row]) -> Tally {
    let mut out = Tally {
        id: question.id.clone(),
        ..Tally::default()
    };
    let mut counts: Vec<f64> = vec![0.0; question.options.len()];
    let mut numbers: Vec<i64> = match question.kind {
        Kind::Scale => vec![0; 5],
        Kind::Nps => vec![0; 11],
        _ => Vec::new(),
    };
    for (status, value, at) in rows {
        match *status {
            "later" => out.later += 1,
            "never" => out.declined += 1,
            _ => {}
        }
        let Some(value) = value.as_ref().filter(|_| *status == "answered") else {
            continue;
        };
        out.respondents += 1;
        let place = |id: &str| question.options.iter().position(|o| o.id == id);
        for id in value["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(i) = place(id) {
                counts[i] += 1.0;
            }
        }
        for (rank, id) in value["order"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .enumerate()
        {
            if let Some(i) = place(id) {
                counts[i] += real(i64::try_from(rank + 1).unwrap_or(i64::MAX));
            }
        }
        if let Some(n) = value["number"].as_i64() {
            let low = i64::from(question.kind == Kind::Scale);
            if let Some(slot) = usize::try_from(n - low)
                .ok()
                .and_then(|i| numbers.get_mut(i))
            {
                *slot += 1;
            }
        }
        match value["pick"].as_str() {
            Some("a") => out.picks.0 += 1,
            Some("b") => out.picks.1 += 1,
            _ => {}
        }
        for key in ["text", "other"] {
            if let Some(text) = value[key].as_str() {
                out.texts
                    .push((text.to_owned(), at.get(..10).unwrap_or(at).to_owned()));
            }
        }
    }
    if question.kind == Kind::Rank && out.respondents > 0 {
        for count in &mut counts {
            *count /= real(out.respondents);
        }
    }
    out.options = question
        .options
        .iter()
        .map(|o| o.id.clone())
        .zip(counts)
        .collect();
    let given: i64 = numbers.iter().sum();
    if given > 0 {
        let low = i64::from(question.kind == Kind::Scale);
        let total: i64 = numbers.iter().zip(low..).map(|(n, v)| n * v).sum();
        out.mean = Some(real(total) / real(given));
    }
    out.numbers = numbers;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bank_holds_together() {
        let bank = &*BANK;
        let mut ids = std::collections::HashSet::new();
        for q in &bank.questions {
            assert!(ids.insert(q.id.as_str()), "{} twice", q.id);
            assert!(bank.section(&q.section).is_some(), "{}", q.id);
            let needs_options = matches!(
                q.kind,
                Kind::Single | Kind::Multi | Kind::Rank | Kind::Yesno
            );
            assert_eq!(needs_options, !q.options.is_empty(), "{}", q.id);
            assert_eq!(q.kind == Kind::Pair, q.pair.is_some(), "{}", q.id);
            for unlock in q
                .unlock
                .iter()
                .chain(bank.section(&q.section).and_then(|s| s.unlock.as_ref()))
            {
                let by = bank
                    .question(&unlock.question)
                    .unwrap_or_else(|| panic!("{}", q.id));
                assert!(
                    unlock
                        .any
                        .iter()
                        .all(|a| by.options.iter().any(|o| &o.id == a)),
                    "{}",
                    q.id
                );
            }
        }
    }

    fn given(id: &str, value: Value) -> (String, Answer) {
        (
            id.to_owned(),
            Answer {
                status: "answered".into(),
                value: Some(value),
                updated_at: String::new(),
            },
        )
    }

    #[test]
    fn answers_are_checked_against_their_question() {
        let bank = &*BANK;
        let single = bank
            .questions
            .iter()
            .find(|q| q.kind == Kind::Single)
            .unwrap();
        let first = &single.options[0].id;
        assert_eq!(
            checked(single, &json!({ "choices": [first] })).unwrap()["choices"],
            json!([first])
        );
        assert!(checked(single, &json!({ "choices": ["not-an-option"] })).is_err());
        assert!(checked(single, &json!({})).is_err());
        let scale = bank
            .questions
            .iter()
            .find(|q| q.kind == Kind::Scale)
            .unwrap();
        assert!(checked(scale, &json!({ "number": 6 })).is_err());
        assert_eq!(
            checked(scale, &json!({ "number": 5 })).unwrap(),
            json!({ "number": 5 })
        );
        let rank = bank
            .questions
            .iter()
            .find(|q| q.kind == Kind::Rank)
            .unwrap();
        assert!(checked(rank, &json!({ "order": [rank.options[0].id] })).is_err());
    }

    #[test]
    fn the_total_only_shrinks_as_answers_rule_questions_out() {
        let bank = &*BANK;
        let gate = bank
            .sections
            .iter()
            .find_map(|s| s.unlock.as_ref())
            .unwrap();
        let before = progress(bank, &Answers::new());
        assert_eq!(before.total, bank.questions.len());
        let opened: Answers = [given(&gate.question, json!({ "choices": [gate.any[0]] }))].into();
        let after = progress(bank, &opened);
        assert!(after.total <= before.total, "{after:?}");
        assert_eq!(after.answered, 1);
        let section = bank
            .sections
            .iter()
            .find(|s| s.unlock.as_ref().is_some_and(|u| std::ptr::eq(u, gate)))
            .unwrap();
        assert!(
            bank.questions
                .iter()
                .filter(|q| q.section == section.id && q.unlock.is_none())
                .all(|q| bank.possible(q, &opened))
        );
        let elsewhere = bank
            .question(&gate.question)
            .unwrap()
            .options
            .iter()
            .find(|o| !gate.any.contains(&o.id))
            .unwrap();
        let closed: Answers = [given(&gate.question, json!({ "choices": [elsewhere.id] }))].into();
        assert!(progress(bank, &closed).total < before.total);
    }

    #[test]
    fn a_style_answer_becomes_a_line_of_the_profile() {
        let bank = &*BANK;
        let (q, option) = bank
            .questions
            .iter()
            .filter(|q| q.profile && bank.unlocked(q, &Answers::new()))
            .find_map(|q| q.options.iter().find(|o| o.says.is_some()).map(|o| (q, o)))
            .unwrap();
        let answers: Answers = [given(&q.id, json!({ "choices": [option.id] }))].into();
        let lines = profile(bank, &answers);
        assert_eq!(lines, format!("- {}\n", option.says.as_ref().unwrap().en));
        assert_eq!(said(bank, &answers).len(), 1);
        assert!(profile(bank, &Answers::new()).is_empty());
    }
}

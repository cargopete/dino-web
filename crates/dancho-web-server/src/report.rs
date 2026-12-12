//! What the paid models cost and which replies went badly, posted to the alert
//! webhook every morning.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::civil::Time;
use jiff::tz::TimeZone;
use sqlx::FromRow;
use sqlx::SqlitePool;

use crate::alert::Alerter;
use crate::balance::Prepaid;
use crate::prices::Cost;

/// Late by at most this much after the hour set.
const EVERY: Duration = Duration::from_mins(5);

/// One user's replies on one model, priced.
#[derive(Debug, Clone)]
pub struct Spend {
    pub model: String,
    pub user: String,
    /// "Agent (user)" for replies in an agent's chat.
    pub agent: Option<String>,
    pub replies: i64,
    /// None for a model with no price.
    pub cost: Option<Cost>,
}

impl Spend {
    fn billed(&self) -> f64 {
        self.cost
            .filter(|cost| cost.billed)
            .map_or(0.0, |cost| cost.usd)
    }
}

#[derive(FromRow)]
struct Sums {
    model: String,
    user: String,
    agent: Option<String>,
    replies: i64,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
}

/// Replies started from `since` until `until`, or until now, at today's prices.
/// Ghost chats keep no traces, so they are never here.
pub async fn spend(
    pool: &SqlitePool,
    since: &str,
    until: Option<&str>,
) -> anyhow::Result<Vec<Spend>> {
    let rows: Vec<Sums> = sqlx::query_as(
        "SELECT json_extract(t.trace, '$.model') AS model, \
         coalesce(u.username, u.name) AS user, \
         CASE WHEN a.id IS NOT NULL THEN a.name || ' (' || coalesce(u.username, u.name) || ')' END \
            AS agent, count(*) AS replies, \
         coalesce(sum(json_extract(t.trace, '$.usage.input_tokens')), 0) AS input_tokens, \
         coalesce(sum(json_extract(t.trace, '$.usage.cached_input_tokens')), 0) AS cached_input_tokens, \
         coalesce(sum(json_extract(t.trace, '$.usage.output_tokens')), 0) AS output_tokens \
         FROM traces t JOIN messages m ON m.id = t.user_message_id \
         JOIN chats c ON c.id = m.chat_id JOIN users u ON u.id = c.user_id \
         LEFT JOIN agents a ON a.id = c.agent_id \
         WHERE json_extract(t.trace, '$.started_at') >= ? \
         AND (? IS NULL OR json_extract(t.trace, '$.started_at') < ?) \
         AND json_extract(t.trace, '$.model') != '' \
         GROUP BY json_extract(t.trace, '$.model'), u.id, c.agent_id",
    )
    .bind(since)
    .bind(until)
    .bind(until)
    .fetch_all(pool)
    .await?;
    let count = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok(rows
        .into_iter()
        .map(|row| {
            let usage = crate::trace::Usage {
                input_tokens: count(row.input_tokens),
                cached_input_tokens: count(row.cached_input_tokens),
                output_tokens: count(row.output_tokens),
                reasoning_tokens: 0,
            };
            Spend {
                cost: crate::prices::cost(&row.model, &usage),
                model: row.model,
                user: row.user,
                agent: row.agent,
                replies: row.replies,
            }
        })
        .collect())
}

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Total {
    pub name: String,
    pub replies: i64,
    /// Billed USD only: the flat-rate plan adds nothing here.
    pub usd: f64,
}

/// Summed by `key`, dearest first.
pub fn totals(spend: &[Spend], key: impl Fn(&Spend) -> &str) -> Vec<Total> {
    let mut totals: Vec<Total> = Vec::new();
    for row in spend {
        let name = key(row);
        let total = if let Some(found) = totals.iter_mut().find(|t| t.name == name) {
            found
        } else {
            totals.push(Total {
                name: name.to_owned(),
                replies: 0,
                usd: 0.0,
            });
            totals.last_mut().expect("just pushed")
        };
        total.replies += row.replies;
        total.usd += row.billed();
    }
    totals.sort_by(|a, b| b.usd.total_cmp(&a.usd).then(b.replies.cmp(&a.replies)));
    totals
}

fn usd(n: f64) -> String {
    if n > 0.0 && n < 0.1 {
        format!("${n:.3}")
    } else {
        format!("${n:.2}")
    }
}

/// Not `Sum`, which makes nothing -0.0 and prints it as "$-0.00".
fn sum<'a>(spend: impl Iterator<Item = &'a Spend>) -> f64 {
    spend.fold(0.0, |total, s| total + s.billed())
}

fn listed(totals: &[Total]) -> String {
    totals
        .iter()
        .filter(|t| t.usd > 0.0)
        .map(|t| format!("{} {}", t.name, usd(t.usd)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A reply is slow past this; the family stops waiting at about a minute.
const SLOW_MS: i64 = 60_000;
/// A model that says nothing for this long after being asked is worth knowing
/// about: the backup takes over at twenty seconds.
const SLOW_START_MS: i64 = 10_000;
/// Shorter questions, such as "yes" or "thanks", are repeated in the ordinary way.
const REPEAT_CHARS: i64 = 20;

/// Replies of a day that someone should read. Nobody presses the thumbs, so
/// these stand in for them.
#[derive(Debug, Default, PartialEq)]
pub struct Trouble {
    pub stopped: i64,
    pub failed: i64,
    pub slow: i64,
    /// A question sent again word for word in the same chat.
    pub repeated: i64,
    /// A made file kept percentages that nothing read holds.
    pub unchecked: i64,
    /// The model was slow to begin a round.
    pub slow_start: i64,
    /// The person said a spoken question was misheard.
    pub misheard: i64,
    /// Nobody could proofread the reply: the provider failed, timed out or answered unreadably.
    pub unproofread: i64,
    /// Whose replies those were, in the order met.
    pub users: Vec<String>,
}

#[derive(FromRow)]
struct Troubled {
    user: String,
    stopped: i64,
    failed: i64,
    slow: i64,
    repeated: i64,
    unchecked: i64,
    slow_start: i64,
    misheard: i64,
    unproofread: i64,
}

/// Among the replies started from `since` until `until`.
pub async fn trouble(pool: &SqlitePool, since: &str, until: &str) -> anyhow::Result<Trouble> {
    let rows: Vec<Troubled> = sqlx::query_as(
        "SELECT coalesce(u.username, u.name) AS user, \
         json_extract(t.trace, '$.ending') = 'stopped' AS stopped, \
         json_extract(t.trace, '$.ending') = 'failed' AS failed, \
         (json_extract(t.trace, '$.ending') = 'finished' \
          AND json_extract(t.trace, '$.duration_ms') > ?) AS slow, \
         (length(m.content) >= ? AND EXISTS(SELECT 1 FROM messages p \
          WHERE p.chat_id = m.chat_id AND p.role = 'user' AND p.seq < m.seq \
          AND p.content = m.content)) AS repeated, \
         EXISTS(SELECT 1 FROM json_each(t.trace, '$.notes') n \
          WHERE n.value LIKE ? || '%') AS unchecked, \
         EXISTS(SELECT 1 FROM json_each(t.trace, '$.starts_ms') s \
          WHERE s.value > ?) AS slow_start, \
         EXISTS(SELECT 1 FROM json_each(t.trace, '$.notes') n \
          WHERE n.value = ?) AS misheard, \
         EXISTS(SELECT 1 FROM json_each(t.trace, '$.notes') n \
          WHERE n.value LIKE ? || '%' OR n.value LIKE ? || '%' \
          OR n.value LIKE ? || '%') AS unproofread \
         FROM traces t JOIN messages m ON m.id = t.user_message_id \
         JOIN chats c ON c.id = m.chat_id JOIN users u ON u.id = c.user_id \
         WHERE json_extract(t.trace, '$.started_at') >= ? \
         AND json_extract(t.trace, '$.started_at') < ? ORDER BY t.id",
    )
    .bind(SLOW_MS)
    .bind(REPEAT_CHARS)
    .bind(crate::figures::UNCHECKED)
    .bind(SLOW_START_MS)
    .bind(crate::api::MISHEARD)
    .bind(crate::chat::PROOF_FAILED)
    .bind(crate::chat::PROOF_UNREADABLE)
    .bind(crate::chat::PROOF_TIMED_OUT)
    .bind(since)
    .bind(until)
    .fetch_all(pool)
    .await?;
    let mut trouble = Trouble::default();
    for row in rows {
        let flags = [
            row.stopped,
            row.failed,
            row.slow,
            row.repeated,
            row.unchecked,
            row.slow_start,
            row.misheard,
            row.unproofread,
        ];
        if flags.iter().sum::<i64>() == 0 {
            continue;
        }
        trouble.stopped += row.stopped;
        trouble.failed += row.failed;
        trouble.slow += row.slow;
        trouble.repeated += row.repeated;
        trouble.unchecked += row.unchecked;
        trouble.slow_start += row.slow_start;
        trouble.misheard += row.misheard;
        trouble.unproofread += row.unproofread;
        if !trouble.users.contains(&row.user) {
            trouble.users.push(row.user);
        }
    }
    Ok(trouble)
}

impl Trouble {
    /// None on a day with nothing to read.
    fn line(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.stopped, "stopped"),
            (self.failed, "failed"),
            (self.slow, "over a minute"),
            (self.repeated, "asked twice"),
            (self.unchecked, "with unchecked figures"),
            (self.slow_start, "slow to start"),
            (self.misheard, "misheard"),
            (self.unproofread, "unproofread"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
        (!parts.is_empty()).then(|| {
            format!(
                "Worth a look: {} ({})",
                parts.join(", "),
                self.users.join(", ")
            )
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Balance {
    /// Normal does not run on Kimi.
    NoMoonshot,
    Unread,
    Usd(f64),
}

/// The message for `day`.
#[allow(clippy::cast_precision_loss)]
pub fn compose(
    day: Date,
    yesterday: &[Spend],
    month: &[Spend],
    moonshot: Balance,
    trouble: &Trouble,
) -> String {
    let billed = sum(yesterday.iter());
    let replies: i64 = yesterday.iter().map(|s| s.replies).sum();
    let paid: i64 = yesterday
        .iter()
        .filter(|s| s.cost.is_some_and(|c| c.billed))
        .map(|s| s.replies)
        .sum();
    let mut text = format!(
        "**Dino spend, {}**: {} over {replies} {}",
        day.strftime("%a %-d %b"),
        usd(billed),
        if replies == 1 { "reply" } else { "replies" },
    );
    if paid > 0 {
        let _ = write!(text, " ({paid} paid, {} each)", usd(billed / paid as f64));
    }
    let by_model = listed(&totals(yesterday, |s| &s.model));
    if !by_model.is_empty() {
        let _ = write!(text, "\nModels: {by_model}");
    }
    let by_user = listed(&totals(yesterday, |s| &s.user));
    if !by_user.is_empty() {
        let _ = write!(text, "\nUsers: {by_user}");
    }
    let name = day.strftime("%B");
    let month_billed = sum(month.iter());
    let _ = write!(text, "\n{name} to date: {}", usd(month_billed));
    match moonshot {
        Balance::NoMoonshot => {}
        Balance::Unread => text.push_str("\nMoonshot balance: could not be read"),
        Balance::Usd(balance) => {
            let kimi = sum(month.iter().filter(|s| s.model == crate::models::KIMI));
            let rate = kimi / f64::from(day.day());
            let _ = write!(text, "\nMoonshot: {} left", usd(balance));
            if rate > 0.0 {
                let _ = write!(text, ", about {:.0} days at {name}'s rate", balance / rate);
            }
        }
    }
    if let Some(line) = trouble.line() {
        text.push('\n');
        text.push_str(&line);
    }
    text.push_str("\nGhost chats keep no traces and are not counted.");
    text
}

pub struct DailyReport {
    pool: SqlitePool,
    moonshot: Option<Arc<Prepaid>>,
    alerter: Alerter,
    at: Time,
    zone: TimeZone,
}

impl DailyReport {
    pub fn new(
        pool: SqlitePool,
        moonshot: Option<Arc<Prepaid>>,
        alerter: Alerter,
        at: Time,
        zone: TimeZone,
    ) -> Self {
        Self {
            pool,
            moonshot,
            alerter,
            at,
            zone,
        }
    }

    fn start(&self, day: Date) -> anyhow::Result<String> {
        Ok(day.to_zoned(self.zone.clone())?.timestamp().to_string())
    }

    /// Posts the report on yesterday once `at` has passed today, unless that
    /// day was already posted. Whether it posted.
    pub async fn tick(&self, now: Timestamp) -> anyhow::Result<bool> {
        let local = now.to_zoned(self.zone.clone());
        if local.time() < self.at {
            return Ok(false);
        }
        let today = local.date();
        let day = today.yesterday()?;
        let key = day.to_string();
        let done: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM cost_reports WHERE day = ?)")
                .bind(&key)
                .fetch_one(&self.pool)
                .await?;
        if done {
            return Ok(false);
        }
        let (from, until) = (self.start(day)?, self.start(today)?);
        let yesterday = spend(&self.pool, &from, Some(&until)).await?;
        let month = spend(&self.pool, &self.start(day.first_of_month())?, Some(&until)).await?;
        let moonshot = match &self.moonshot {
            Some(moonshot) => moonshot
                .balance()
                .await
                .ok()
                .map_or(Balance::Unread, Balance::Usd),
            None => Balance::NoMoonshot,
        };
        let trouble = trouble(&self.pool, &from, &until).await?;
        let text = compose(day, &yesterday, &month, moonshot, &trouble);
        let claimed = sqlx::query("INSERT OR IGNORE INTO cost_reports (day) VALUES (?)")
            .bind(&key)
            .execute(&self.pool)
            .await?;
        if claimed.rows_affected() == 0 {
            return Ok(false);
        }
        if let Err(error) = self.alerter.deliver(&text).await {
            sqlx::query("DELETE FROM cost_reports WHERE day = ?")
                .bind(&key)
                .execute(&self.pool)
                .await?;
            return Err(error.into());
        }
        Ok(true)
    }

    pub async fn watch(self) {
        let mut every = tokio::time::interval(EVERY);
        loop {
            every.tick().await;
            match self.tick(Timestamp::now()).await {
                Ok(true) => tracing::info!("posted the daily cost report"),
                Ok(false) => {}
                Err(error) => tracing::warn!("the daily cost report did not post: {error:#}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use jiff::civil::date;
    use jiff::civil::time;

    use super::*;

    fn priced(model: &str, user: &str, replies: i64, usd: f64) -> Spend {
        Spend {
            model: model.into(),
            user: user.into(),
            agent: None,
            replies,
            cost: Some(Cost {
                usd,
                billed: model != crate::models::DEFAULT,
            }),
        }
    }

    #[test]
    fn the_report_adds_up() {
        let yesterday = [
            priced("kimi-k3.1-pro", "pepe", 30, 1.20),
            priced("kimi-k3.1-pro", "mama", 10, 0.40),
            priced("claude-opus-5.5", "pepe", 2, 0.50),
            priced("qwen3.7-plus", "mama", 8, 0.03),
        ];
        let mut month = yesterday.to_vec();
        month.push(priced("kimi-k3.1-pro", "mama", 100, 10.40));
        let trouble = Trouble {
            stopped: 3,
            slow: 1,
            users: vec!["mama".into(), "pepe".into()],
            ..Trouble::default()
        };
        let text = compose(
            date(2026, 10, 30),
            &yesterday,
            &month,
            Balance::Usd(36.0),
            &trouble,
        );
        // Kimi: 12.00 over 30 days is 0.40 a day, so 36.00 lasts 90.
        assert_eq!(
            text,
            "**Dino spend, Fri 30 Oct**: $2.10 over 50 replies (42 paid, $0.050 each)\n\
             Models: kimi-k3.1-pro $1.60, claude-opus-5.5 $0.50\n\
             Users: pepe $1.70, mama $0.40\n\
             October to date: $12.50\n\
             Moonshot: $36.00 left, about 90 days at October's rate\n\
             Worth a look: 3 stopped, 1 over a minute (mama, pepe)\n\
             Ghost chats keep no traces and are not counted."
        );
    }

    #[test]
    fn a_quiet_day_says_so_plainly() {
        let text = compose(
            date(2026, 11, 1),
            &[],
            &[],
            Balance::Unread,
            &Trouble::default(),
        );
        assert_eq!(
            text,
            "**Dino spend, Sun 1 Nov**: $0.00 over 0 replies\n\
             November to date: $0.00\n\
             Moonshot balance: could not be read\n\
             Ghost chats keep no traces and are not counted."
        );
    }

    async fn serve(app: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    async fn reply(pool: &SqlitePool, chat: &str, model: &str, at: &str, input: u64) {
        let asked = crate::db::add_message(pool, chat, "user", "?", &[], None)
            .await
            .unwrap();
        let mut recorder = crate::trace::Recorder::start(model);
        recorder.usage(&dancho_protocol::TokenUsage {
            input_tokens: input,
            ..Default::default()
        });
        let mut trace = recorder.finish(crate::trace::Ending::Finished, None);
        trace.started_at = at.into();
        crate::db::save_trace(pool, &asked.id, None, &trace)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn posts_once_a_day_after_the_hour_and_across_a_restart() {
        let pool = crate::db::open_ghosts().await.unwrap();
        sqlx::query("INSERT INTO users (id, name, username) VALUES ('u1', '', 'carol')")
            .execute(&pool)
            .await
            .unwrap();
        let chat = crate::db::create_chat(&pool, "u1", None).await.unwrap().id;
        // Sofia is UTC+3 until 25 October, then UTC+2: 29 October began at 22:00 UTC on the 28th.
        reply(
            &pool,
            &chat,
            "kimi-k3.1-pro",
            "2026-10-28T21:59:59Z",
            1_000_000,
        )
        .await;
        reply(
            &pool,
            &chat,
            "kimi-k3.1-pro",
            "2026-10-28T22:00:00Z",
            250_000,
        )
        .await;
        reply(
            &pool,
            &chat,
            "kimi-k3.1-pro",
            "2026-10-29T21:59:59Z",
            250_000,
        )
        .await;
        reply(
            &pool,
            &chat,
            "kimi-k3.1-pro",
            "2026-10-29T22:00:00Z",
            1_000_000,
        )
        .await;

        let posts = Arc::new(Mutex::new(Vec::<String>::new()));
        let webhook = serve(axum::Router::new().route(
            "/hook",
            axum::routing::post({
                let posts = posts.clone();
                move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                    posts
                        .lock()
                        .unwrap()
                        .push(body["content"].as_str().unwrap().to_owned());
                }
            }),
        ))
        .await;
        let report = || {
            DailyReport::new(
                pool.clone(),
                None,
                Alerter::new(format!("{webhook}/hook")),
                time(9, 0, 0, 0),
                TimeZone::get("Europe/Sofia").unwrap(),
            )
        };
        let at = |when: &str| when.parse::<Timestamp>().unwrap();

        let first = report();
        assert!(
            !first.tick(at("2026-10-30T06:59:00Z")).await.unwrap(),
            "08:59 in Sofia"
        );
        assert!(first.tick(at("2026-10-30T07:00:00Z")).await.unwrap());
        assert!(!first.tick(at("2026-10-30T09:30:00Z")).await.unwrap());
        let restarted = report();
        assert!(!restarted.tick(at("2026-10-30T15:00:00Z")).await.unwrap());
        assert!(restarted.tick(at("2026-10-31T07:01:00Z")).await.unwrap());

        let posts = posts.lock().unwrap();
        assert_eq!(posts.len(), 2);
        // 500K input at $4 a million on the 29th; the month runs from the 1st.
        assert!(
            posts[0].starts_with(
                "**Dino spend, Thu 29 Oct**: $2.00 over 2 replies (2 paid, $1.00 each)\n\
                 Models: kimi-k3.1-pro $2.00\nUsers: carol $2.00\nOctober to date: $6.00\n"
            ),
            "{}",
            posts[0]
        );
        assert!(
            posts[1].contains("Fri 30 Oct**: $4.00 over 1 reply"),
            "{}",
            posts[1]
        );
    }

    #[tokio::test]
    async fn trouble_counts_the_replies_worth_reading() {
        use crate::trace::Ending;

        let pool = crate::db::open_ghosts().await.unwrap();
        sqlx::query(
            "INSERT INTO users (id, name, username) VALUES ('u1', '', 'carol'), ('u2', '', 'dave')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let carol = crate::db::create_chat(&pool, "u1", None).await.unwrap().id;
        let dave = crate::db::create_chat(&pool, "u2", None).await.unwrap().id;
        let question = "How do I keep woodworm out of an old chest?";
        let asked = |chat: String, content: &'static str, ending, ms: u64, note: Option<String>| {
            let pool = pool.clone();
            async move {
                let asked = crate::db::add_message(&pool, &chat, "user", content, &[], None)
                    .await
                    .unwrap();
                let mut recorder = crate::trace::Recorder::start("kimi-k3.1-pro");
                if let Some(note) = note {
                    recorder.note(note);
                }
                let mut trace = recorder.finish(ending, None);
                trace.started_at = "2026-11-12T10:00:00Z".into();
                trace.duration_ms = ms;
                // The failed one also kept its person waiting twelve seconds in a round.
                if ending == Ending::Failed {
                    trace.starts_ms = vec![400, 12_000];
                }
                crate::db::save_trace(&pool, &asked.id, None, &trace)
                    .await
                    .unwrap();
            }
        };
        asked(carol.clone(), question, Ending::Stopped, 62_000, None).await;
        // Sent again word for word, and slow; one reply, counted under both.
        asked(carol.clone(), question, Ending::Finished, 61_000, None).await;
        asked(carol.clone(), "thanks", Ending::Finished, 900, None).await;
        asked(carol, "thanks", Ending::Finished, 900, None).await;
        let figures = format!("{}: 10,7%", crate::figures::UNCHECKED);
        asked(
            dave.clone(),
            "Write it up",
            Ending::Finished,
            59_000,
            Some(figures),
        )
        .await;
        asked(dave.clone(), "And again", Ending::Failed, 100, None).await;
        let misheard = Some(crate::api::MISHEARD.to_owned());
        asked(dave, "Ракийно вино", Ending::Finished, 900, misheard).await;

        let day = trouble(&pool, "2026-11-12T00:00:00Z", "2026-11-13T00:00:00Z")
            .await
            .unwrap();
        assert_eq!(
            day,
            Trouble {
                stopped: 1,
                failed: 1,
                slow: 1,
                repeated: 1,
                unchecked: 1,
                slow_start: 1,
                misheard: 1,
                unproofread: 0,
                users: vec!["carol".into(), "dave".into()],
            }
        );
        assert_eq!(
            day.line().unwrap(),
            "Worth a look: 1 stopped, 1 failed, 1 over a minute, 1 asked twice, \
             1 with unchecked figures, 1 slow to start, 1 misheard (carol, dave)"
        );
        let quiet = trouble(&pool, "2026-11-13T00:00:00Z", "2026-11-14T00:00:00Z")
            .await
            .unwrap();
        assert_eq!(quiet.line(), None);
    }

    #[tokio::test]
    async fn a_failed_post_is_tried_again() {
        let pool = crate::db::open_ghosts().await.unwrap();
        let report = DailyReport::new(
            pool,
            None,
            Alerter::new("http://127.0.0.1:9/hook".into()),
            time(9, 0, 0, 0),
            TimeZone::UTC,
        );
        let now = "2026-10-30T10:00:00Z".parse().unwrap();
        assert!(report.tick(now).await.is_err());
        assert!(
            report.tick(now).await.is_err(),
            "the day was not marked done"
        );
    }
}

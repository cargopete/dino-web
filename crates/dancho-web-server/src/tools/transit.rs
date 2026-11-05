//! Sofia's public transport timetable, from the database `deploy/transit.py`
//! builds nightly out of Sofia Traffic's GTFS feed.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use sqlx::SqlitePool;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::sqlite::SqlitePoolOptions;
use time::Date;
use time::OffsetDateTime;
use time::UtcOffset;
use time::Weekday;

pub const TRANSIT: &str = "sofia_transport";
/// How far ahead departures from a stop are listed.
const AHEAD_SECONDS: i64 = 90 * 60;
/// Departures listed per stop: fewer when several stops match.
const MAX_DEPARTURES: usize = 40;
const MAX_DEPARTURES_EACH: usize = 12;
const MAX_STOP_NAMES: usize = 6;
const DAY: i64 = 24 * 3600;

pub struct Transit {
    pool: SqlitePool,
}

#[derive(Deserialize)]
pub struct Args {
    pub line: Option<String>,
    pub stop: Option<String>,
    /// `YYYY-MM-DD`; today in Sofia when absent.
    pub date: Option<String>,
}

impl Transit {
    /// Opens the database read-only. The nightly rebuild replaces the file, so
    /// connections are renewed hourly to see the new one.
    pub fn open(path: &Path) -> Self {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .immutable(false);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .max_lifetime(Duration::from_secs(3600))
            .connect_lazy_with(options);
        Self { pool }
    }

    pub async fn answer(&self, args: &Args, now: OffsetDateTime) -> Result<String, String> {
        let local = now.to_offset(sofia_offset(now));
        let date = match args
            .date
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            Some(text) => {
                parse_date(text).ok_or_else(|| format!("the date {text:?} is not YYYY-MM-DD"))?
            }
            None => local.date(),
        };
        let line = args
            .line
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty());
        let stop = args
            .stop
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let result = match (line, stop) {
            (None, None) => return Err("give a line, a stop, or both".into()),
            (Some(line), None) => self.line(line, date).await,
            (line, Some(stop)) => {
                // Departures run from now today, or from the start of another day.
                let from = if date == local.date() {
                    i64::from(local.hour()) * 3600 + i64::from(local.minute()) * 60
                } else {
                    0
                };
                self.stop(stop, line, date, from).await
            }
        };
        result.map_err(|e: sqlx::Error| format!("the timetable could not be read: {e}"))
    }

    /// Each direction of a line on `date`: its stops in order, and the first
    /// and last departure.
    async fn line(&self, wanted: &str, date: Date) -> Result<String, sqlx::Error> {
        let routes: Vec<(String, String, String, i64)> =
            sqlx::query_as("SELECT route_id, line, name, kind FROM routes")
                .fetch_all(&self.pool)
                .await?;
        let wanted = fold(wanted);
        let routes: Vec<_> = routes
            .into_iter()
            .filter(|r| fold(&r.1) == wanted)
            .collect();
        if routes.is_empty() {
            return Ok(format!("Sofia has no line {wanted}."));
        }
        let mut out = String::new();
        for (route, line, name, kind) in routes {
            let _ = writeln!(out, "{} {line} ({name}), {}:", kind_name(kind), day(date));
            let trips: Vec<(String, String, i64, i64)> = sqlx::query_as(
                "SELECT t.headsign, t.trip_id, count(*), min(st.departure) FROM trips t \
                 JOIN service_dates d ON d.service_id = t.service_id AND d.date = ? \
                 JOIN stop_times st ON st.trip_id = t.trip_id \
                 WHERE t.route_id = ? GROUP BY t.trip_id",
            )
            .bind(gtfs_date(date))
            .bind(&route)
            .fetch_all(&self.pool)
            .await?;
            if trips.is_empty() {
                out.push_str("  no trips that day\n\n");
                continue;
            }
            let mut directions: BTreeMap<String, Vec<(i64, String, i64)>> = BTreeMap::new();
            for (headsign, trip, stops, first) in trips {
                directions
                    .entry(headsign)
                    .or_default()
                    .push((stops, trip, first));
            }
            for (headsign, trips) in directions {
                let longest = trips.iter().max().map(|t| t.1.clone()).unwrap_or_default();
                let first = trips.iter().map(|t| t.2).min().unwrap_or(0);
                let last = trips.iter().map(|t| t.2).max().unwrap_or(0);
                let stops: Vec<(String, String)> = sqlx::query_as(
                    "SELECT s.name, s.code FROM stop_times st JOIN stops s ON s.stop_id = st.stop_id \
                     WHERE st.trip_id = ? ORDER BY st.seq",
                )
                .bind(&longest)
                .fetch_all(&self.pool)
                .await?;
                let stops: Vec<String> = stops
                    .iter()
                    .map(|(name, code)| format!("{name} ({code})"))
                    .collect();
                let _ = writeln!(
                    out,
                    "  towards {headsign}: {} trips, first {} and last {} from the first stop\n  stops: {}",
                    trips.len(),
                    clock(first),
                    clock(last),
                    stops.join(" – ")
                );
            }
            out.push('\n');
        }
        out.push_str("Scheduled times, not live positions. Stop numbers are in brackets.");
        Ok(out)
    }

    /// The next departures from the stops matching `wanted`, by name or number.
    async fn stop(
        &self,
        wanted: &str,
        line: Option<&str>,
        date: Date,
        from: i64,
    ) -> Result<String, sqlx::Error> {
        let stops: Vec<(String, String, String)> =
            sqlx::query_as("SELECT stop_id, code, name FROM stops")
                .fetch_all(&self.pool)
                .await?;
        let mut matched = match_stops(&stops, wanted);
        if matched.is_empty() {
            return Ok(format!("No stop is called or numbered {wanted:?}."));
        }
        // With a line, a name like Люлин means the stops that line calls at.
        if let Some(line) = line {
            let served = self.served_by(line).await?;
            let named = listing(&matched);
            matched.retain(|s| served.contains(&s.0));
            if matched.is_empty() {
                return Ok(format!(
                    "Line {line} does not stop at any stop matching {wanted:?}: {named}"
                ));
            }
        }
        let names: Vec<&str> = {
            let mut names: Vec<&str> = matched.iter().map(|s| s.2.as_str()).collect();
            names.dedup();
            names
        };
        if names.len() > MAX_STOP_NAMES {
            return Ok(format!(
                "Several stops match {wanted:?}; ask which, or use one of these numbers: {}",
                listing(&matched)
            ));
        }
        let ahead = if line.is_some() { DAY } else { AHEAD_SECONDS };
        let line = line.map(fold);
        let cap = if matched.len() == 1 {
            MAX_DEPARTURES
        } else {
            MAX_DEPARTURES_EACH
        };
        let yesterday = date.previous_day().unwrap_or(date);
        let mut out = String::new();
        for (stop_id, code, name) in &matched {
            // A trip from the day before runs past midnight with times over 24:00.
            let departures: Vec<(String, String, i64)> = sqlx::query_as(
                "SELECT r.line, t.headsign, st.departure - d.shift FROM stop_times st \
                 JOIN trips t ON t.trip_id = st.trip_id \
                 JOIN routes r ON r.route_id = t.route_id \
                 JOIN (SELECT service_id, 0 AS shift FROM service_dates WHERE date = ? \
                       UNION ALL SELECT service_id, ? FROM service_dates WHERE date = ?) d \
                   ON d.service_id = t.service_id \
                 WHERE st.stop_id = ? AND st.departure - d.shift BETWEEN ? AND ? \
                 ORDER BY 3",
            )
            .bind(gtfs_date(date))
            .bind(DAY)
            .bind(gtfs_date(yesterday))
            .bind(stop_id)
            .bind(from)
            .bind(from + ahead)
            .fetch_all(&self.pool)
            .await?;
            let departures: Vec<String> = departures
                .into_iter()
                .filter(|(l, _, _)| line.as_ref().is_none_or(|want| fold(l) == *want))
                .map(|(l, headsign, at)| format!("{} {l} → {headsign}", clock(at)))
                .take(cap)
                .collect();
            // Asked for one line, a stop it does not serve is left out.
            if departures.is_empty() && line.is_some() && matched.len() > 1 {
                continue;
            }
            let _ = writeln!(out, "{name} ({code}):");
            if departures.is_empty() {
                out.push_str(if line.is_some() {
                    "  no more departures that day\n"
                } else {
                    "  nothing in the next 90 minutes\n"
                });
            }
            for d in departures {
                let _ = writeln!(out, "  {d}");
            }
        }
        let span = if line.is_some() {
            "to the end of the day"
        } else {
            "for 90 minutes"
        };
        let _ = write!(
            out,
            "Departures {} from {}, {span}. Scheduled times, not live positions; \
             a stop has a number per direction.",
            day(date),
            clock(from)
        );
        Ok(out)
    }

    /// Every stop a line calls at, on any day.
    async fn served_by(&self, line: &str) -> Result<Vec<String>, sqlx::Error> {
        let routes: Vec<(String, String)> = sqlx::query_as("SELECT route_id, line FROM routes")
            .fetch_all(&self.pool)
            .await?;
        let wanted = fold(line);
        let mut served = Vec::new();
        for (route, _) in routes.iter().filter(|r| fold(&r.1) == wanted) {
            let stops: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT st.stop_id FROM trips t JOIN stop_times st ON st.trip_id = t.trip_id \
                 WHERE t.route_id = ?",
            )
            .bind(route)
            .fetch_all(&self.pool)
            .await?;
            served.extend(stops);
        }
        Ok(served)
    }
}

/// Names with their numbers, for the model to pick from rather than guess.
fn listing(stops: &[&(String, String, String)]) -> String {
    let mut out: Vec<String> = Vec::new();
    for (_, code, name) in stops.iter().map(|s| (&s.0, &s.1, &s.2)) {
        match out.last_mut() {
            Some(last) if last.starts_with(&format!("{name} (")) => {
                if !last.contains(&format!("({code}")) && !last.contains(&format!(" {code}")) {
                    last.truncate(last.len() - 1);
                    let _ = write!(last, ", {code})");
                }
            }
            _ => out.push(format!("{name} ({code})")),
        }
    }
    out.join("; ")
}

/// Stops by number, or else every stop whose name holds the words, exact first.
fn match_stops<'a>(
    stops: &'a [(String, String, String)],
    wanted: &str,
) -> Vec<&'a (String, String, String)> {
    let digits = wanted.trim_start_matches('0');
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return stops
            .iter()
            .filter(|s| s.1.trim_start_matches('0') == digits)
            .collect();
    }
    let wanted = wanted.to_uppercase();
    let mut found: Vec<_> = stops.iter().filter(|s| s.2.contains(&wanted)).collect();
    // The stop called exactly that comes first.
    found.sort_by_key(|s| (s.2 != wanted, s.2.clone(), s.1.clone()));
    found
}

/// A line name with Cyrillic look-alikes made Latin: the feed spells 7А and 3A
/// with different letters, and so will anyone asking.
fn fold(line: &str) -> String {
    line.trim()
        .to_uppercase()
        .chars()
        .map(|c| match c {
            'А' => 'A',
            'В' => 'B',
            'Е' => 'E',
            'К' => 'K',
            'М' => 'M',
            'Н' => 'H',
            'О' => 'O',
            'Р' => 'P',
            'С' => 'C',
            'Т' => 'T',
            'Х' => 'X',
            'У' => 'Y',
            other => other,
        })
        .collect()
}

fn kind_name(kind: i64) -> &'static str {
    match kind {
        0 => "Tram",
        1 => "Metro",
        11 => "Trolleybus",
        _ => "Bus",
    }
}

fn clock(seconds: i64) -> String {
    let minutes = seconds.rem_euclid(DAY) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-').map(str::parse::<i32>);
    let (year, month, day) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    let month = time::Month::try_from(u8::try_from(month).ok()?).ok()?;
    Date::from_calendar_date(year, month, u8::try_from(day).ok()?).ok()
}

fn gtfs_date(date: Date) -> String {
    format!(
        "{:04}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn day(date: Date) -> String {
    format!("{} {date}", date.weekday())
}

/// Sofia keeps EU summer time: UTC+3 from 01:00 UTC on the last Sunday of
/// March to 01:00 UTC on the last Sunday of October, UTC+2 otherwise.
fn sofia_offset(now: OffsetDateTime) -> UtcOffset {
    let now = now.to_offset(UtcOffset::UTC);
    let year = now.year();
    let last_sunday = |month: time::Month| {
        let mut day =
            Date::from_calendar_date(year, month, month.length(year)).expect("a real date");
        while day.weekday() != Weekday::Sunday {
            day = day.previous_day().expect("a real date");
        }
        day.with_hms(1, 0, 0).expect("a real time").assume_utc()
    };
    let summer = now >= last_sunday(time::Month::March) && now < last_sunday(time::Month::October);
    UtcOffset::from_hms(if summer { 3 } else { 2 }, 0, 0).expect("a real offset")
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    /// The schema `deploy/transit.py` writes, with line 309 one way and a
    /// night trip from the day before that is still running after midnight.
    async fn fixture() -> Transit {
        let path =
            std::env::temp_dir().join(format!("dancho-transit-{}.sqlite", crate::db::new_id()));
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        for statement in [
            "CREATE TABLE routes (route_id TEXT PRIMARY KEY, line TEXT NOT NULL, name TEXT NOT NULL, kind INTEGER)",
            "CREATE TABLE stops (stop_id TEXT PRIMARY KEY, code TEXT, name TEXT NOT NULL)",
            "CREATE TABLE trips (trip_id TEXT PRIMARY KEY, route_id TEXT NOT NULL, service_id TEXT NOT NULL, headsign TEXT NOT NULL)",
            "CREATE TABLE stop_times (trip_id TEXT NOT NULL, seq INTEGER NOT NULL, stop_id TEXT NOT NULL, departure INTEGER NOT NULL)",
            "CREATE TABLE service_dates (service_id TEXT NOT NULL, date TEXT NOT NULL)",
            "INSERT INTO routes VALUES ('A59', '309', 'КВ. ОРЛАНДОВЦИ - КВ. БЕНКОВСКИ', 3), ('N1', 'N1', 'НОЩЕН', 3)",
            "INSERT INTO stops VALUES ('s1', '0805', 'КВ. БЕНКОВСКИ'), ('s2', '0040', '60-ТО ОУ'), ('s3', '0650', 'Ж.К. ЛЮЛИН-1,2'), ('s4', '1142', 'Ж.К. ЛЮЛИН-5')",
            "INSERT INTO trips VALUES ('t1', 'A59', 'weekday', 'Ж.К. ЛЮЛИН-1,2'), ('t2', 'A59', 'weekday', 'Ж.К. ЛЮЛИН-1,2'), ('t3', 'N1', 'weekday', 'Ж.К. ЛЮЛИН-1,2')",
            "INSERT INTO stop_times VALUES ('t1', 1, 's1', 16200), ('t1', 2, 's2', 16320), ('t1', 3, 's3', 17400), \
             ('t2', 1, 's1', 72000), ('t2', 2, 's2', 72120), ('t3', 1, 's2', 87000)",
            "INSERT INTO service_dates VALUES ('weekday', '20261104'), ('weekday', '20261105')",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        pool.close().await;
        Transit::open(&path)
    }

    fn args(line: Option<&str>, stop: Option<&str>) -> Args {
        Args {
            line: line.map(str::to_owned),
            stop: stop.map(str::to_owned),
            date: None,
        }
    }

    #[tokio::test]
    async fn a_line_and_a_stop() {
        let transit = fixture().await;
        // 19:50 in Sofia.
        let evening = datetime!(2026-11-05 17:50 UTC);
        let line = transit
            .answer(&args(Some("309"), None), evening)
            .await
            .unwrap();
        assert!(line.contains("Bus 309"), "{line}");
        assert!(
            line.contains("towards Ж.К. ЛЮЛИН-1,2: 2 trips, first 04:30 and last 20:00"),
            "{line}"
        );
        assert!(
            line.contains("КВ. БЕНКОВСКИ (0805) – 60-ТО ОУ (0040) – Ж.К. ЛЮЛИН-1,2 (0650)"),
            "{line}"
        );
        let stop = transit
            .answer(&args(None, Some("40")), evening)
            .await
            .unwrap();
        assert!(
            stop.contains("60-ТО ОУ (0040):\n  20:02 309 → Ж.К. ЛЮЛИН-1,2"),
            "{stop}"
        );
        assert!(!stop.contains("04:32"), "{stop}");

        // 00:05 the next night: yesterday's night bus is still to come at 00:10.
        let night = datetime!(2026-11-05 22:05 UTC);
        let stop = transit
            .answer(&args(Some("N1"), Some("60-то оу")), night)
            .await
            .unwrap();
        assert!(stop.contains("00:10 N1 → Ж.К. ЛЮЛИН-1,2"), "{stop}");
        assert!(
            transit
                .answer(&args(Some("999"), None), evening)
                .await
                .unwrap()
                .contains("no line 999")
        );
        assert!(transit.answer(&args(None, None), evening).await.is_err());

        // A name shared by many stops means the ones the line calls at.
        let lyulin = transit
            .answer(&args(Some("309"), Some("люлин")), evening)
            .await
            .unwrap();
        assert!(
            lyulin.contains("Ж.К. ЛЮЛИН-1,2 (0650)") && !lyulin.contains("1142"),
            "{lyulin}"
        );
        let guessed = transit
            .answer(&args(Some("309"), Some("1142")), evening)
            .await
            .unwrap();
        assert!(
            guessed.contains(
                "Line 309 does not stop at any stop matching \"1142\": Ж.К. ЛЮЛИН-5 (1142)"
            ),
            "{guessed}"
        );
    }

    #[test]
    fn sofia_changes_clocks_with_the_eu() {
        let hours = |t: OffsetDateTime| sofia_offset(t).whole_hours();
        assert_eq!(hours(datetime!(2026-11-05 18:00 UTC)), 2);
        assert_eq!(hours(datetime!(2026-07-01 12:00 UTC)), 3);
        assert_eq!(hours(datetime!(2026-03-29 00:59 UTC)), 2);
        assert_eq!(hours(datetime!(2026-03-29 01:00 UTC)), 3);
        assert_eq!(hours(datetime!(2026-10-25 00:59 UTC)), 3);
        assert_eq!(hours(datetime!(2026-10-25 01:00 UTC)), 2);
    }

    #[test]
    fn lines_fold_cyrillic_look_alikes() {
        assert_eq!(fold("7а"), fold("7A"));
        assert_eq!(fold("М2"), "M2");
        assert_eq!(fold(" 12тм "), fold("12TM"));
        assert_eq!(clock(25 * 3600 + 5 * 60), "01:05");
        assert_eq!(gtfs_date(parse_date("2026-11-05").unwrap()), "20261105");
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(parse_date("tomorrow"), None);
    }

    #[test]
    fn stops_by_number_or_name() {
        let stops = vec![
            ("a".into(), "0328".into(), "БУЛ. К. ВЕЛИЧКОВ".into()),
            ("b".into(), "2545".into(), "СЕРДИКА".into()),
            ("c".into(), "2546".into(), "МЕТРОСТАНЦИЯ СЕРДИКА".into()),
        ];
        let ids = |wanted: &str| -> Vec<String> {
            match_stops(&stops, wanted)
                .iter()
                .map(|s| s.0.clone())
                .collect()
        };
        assert_eq!(ids("328"), ["a"]);
        assert_eq!(ids("сердика"), ["b", "c"]);
        assert_eq!(ids("метростанция"), ["c"]);
        assert!(ids("9999").is_empty());
    }
}

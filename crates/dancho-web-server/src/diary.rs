//! A food diary: each day's meals with the calories and macros dancho
//! estimated, so totals can run across days.

use std::fmt::Write as _;

use dancho_protocol::ToolDefinition;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;
use time::Date;
use time::Duration;

pub const FOOD_DIARY: &str = "food_diary";
const MAX_ITEMS: usize = 60;
const MAX_DAYS: i64 = 62;
const MAX_NUMBER: f64 = 20_000.0;

#[derive(Deserialize)]
struct Args {
    action: String,
    day: Option<String>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    food: String,
    kcal: f64,
    #[serde(default)]
    protein: f64,
    #[serde(default)]
    carbs: f64,
    #[serde(default)]
    fat: f64,
}

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: FOOD_DIARY.into(),
        description: "The person's food diary. When they tell you what they ate so that you \
                      count it, save that day with save_day, every item of the day with your \
                      estimate; a correction saves the whole day again. Use read for a day, a \
                      week or a comparison between days, rather than recounting from the chat, \
                      and delete_day when they ask. Show a day the same way each time, one table of \
                      food, kcal, protein, carbs and fat with a total row, unless they ask for \
                      another layout. Days are YYYY-MM-DD."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["save_day", "read", "delete_day"] },
                "day": { "type": "string", "description": "for save_day and delete_day" },
                "from": { "type": "string", "description": "for read; a week before `to` when left out" },
                "to": { "type": "string", "description": "for read; today when left out" },
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "food": { "type": "string", "description": "what and how much, e.g. 300 g mushroom risotto" },
                            "kcal": { "type": "number" },
                            "protein": { "type": "number", "description": "grams" },
                            "carbs": { "type": "number", "description": "grams" },
                            "fat": { "type": "number", "description": "grams" }
                        },
                        "required": ["food", "kcal"]
                    }
                }
            },
            "required": ["action"]
        }),
    }
}

/// Runs a call for `user`, with `today` as the person's date. The text is for
/// the model, and the summary for the row the browser shows.
pub async fn run(
    pool: &SqlitePool,
    user: &str,
    arguments: &serde_json::Value,
    today: Date,
) -> Result<String, String> {
    let args: Args =
        serde_json::from_value(arguments.clone()).map_err(|e| format!("bad arguments: {e}"))?;
    let day =
        |text: Option<&str>, default: Date| match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => parse_date(text).ok_or_else(|| format!("{text:?} is not YYYY-MM-DD")),
            None => Ok(default),
        };
    let db = |e: sqlx::Error| format!("the diary could not be read or saved: {e}");
    match args.action.as_str() {
        "save_day" => {
            let Some(text) = args.day.as_deref() else {
                return Err("save_day needs the day".into());
            };
            let day = day(Some(text), today)?;
            if day > today + Duration::days(1) {
                return Err("that day has not come yet".into());
            }
            save(pool, user, day, &args.items).await.map_err(db)?;
            read(pool, user, day, day).await.map_err(db)
        }
        "read" => {
            let to = day(args.to.as_deref(), today)?;
            let from = day(args.from.as_deref(), to - Duration::days(6))?;
            if from > to || (to - from).whole_days() >= MAX_DAYS {
                return Err(format!("read at most {MAX_DAYS} days, from before to"));
            }
            read(pool, user, from, to).await.map_err(db)
        }
        "delete_day" => {
            let day = day(args.day.as_deref(), today)?;
            sqlx::query("DELETE FROM food_diary WHERE user_id = ? AND day = ?")
                .bind(user)
                .bind(day.to_string())
                .execute(pool)
                .await
                .map_err(db)?;
            Ok(format!("{day} is no longer in the diary."))
        }
        other => Err(format!("no action called {other:?}")),
    }
}

async fn save(pool: &SqlitePool, user: &str, day: Date, items: &[Item]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM food_diary WHERE user_id = ? AND day = ?")
        .bind(user)
        .bind(day.to_string())
        .execute(&mut *tx)
        .await?;
    let sane = |n: f64| {
        if n.is_finite() {
            n.clamp(0.0, MAX_NUMBER)
        } else {
            0.0
        }
    };
    for (position, item) in items.iter().take(MAX_ITEMS).enumerate() {
        sqlx::query("INSERT INTO food_diary VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(user)
            .bind(day.to_string())
            .bind(i64::try_from(position).unwrap_or(i64::MAX))
            .bind(item.food.trim())
            .bind(sane(item.kcal))
            .bind(sane(item.protein))
            .bind(sane(item.carbs))
            .bind(sane(item.fat))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

async fn read(pool: &SqlitePool, user: &str, from: Date, to: Date) -> Result<String, sqlx::Error> {
    let rows: Vec<(String, String, f64, f64, f64, f64)> = sqlx::query_as(
        "SELECT day, food, kcal, protein, carbs, fat FROM food_diary \
         WHERE user_id = ? AND day BETWEEN ? AND ? ORDER BY day, position",
    )
    .bind(user)
    .bind(from.to_string())
    .bind(to.to_string())
    .fetch_all(pool)
    .await?;
    let span = if from == to {
        from.to_string()
    } else {
        format!("{from} to {to}")
    };
    if rows.is_empty() {
        return Ok(format!("Nothing is in the diary for {span}."));
    }
    let mut out = String::new();
    let mut days: Vec<[f64; 4]> = Vec::new();
    let mut current: Option<&str> = None;
    for (day, food, kcal, protein, carbs, fat) in &rows {
        if current != Some(day.as_str()) {
            if let Some(total) = days.last() {
                let _ = writeln!(out, "  total: {}", macros(total));
            }
            let _ = writeln!(out, "{day}:");
            current = Some(day);
            days.push([0.0; 4]);
        }
        let total = days.last_mut().expect("a day was just started");
        for (sum, n) in total.iter_mut().zip([kcal, protein, carbs, fat]) {
            *sum += n;
        }
        let _ = writeln!(
            out,
            "  {food}: {}",
            macros(&[*kcal, *protein, *carbs, *fat])
        );
    }
    if let Some(total) = days.last() {
        let _ = writeln!(out, "  total: {}", macros(total));
    }
    if days.len() > 1 {
        #[allow(clippy::cast_precision_loss)]
        let count = days.len() as f64;
        let mut average = [0.0; 4];
        for day in &days {
            for (sum, n) in average.iter_mut().zip(day) {
                *sum += n / count;
            }
        }
        let _ = writeln!(
            out,
            "Average over the {} days logged in {span}: {}",
            days.len(),
            macros(&average)
        );
    }
    Ok(out.trim_end().to_owned())
}

fn macros([kcal, protein, carbs, fat]: &[f64; 4]) -> String {
    format!("{kcal:.0} kcal, protein {protein:.0} g, carbs {carbs:.0} g, fat {fat:.0} g")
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

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[tokio::test]
    async fn days_are_saved_whole_and_totalled() {
        let path =
            std::env::temp_dir().join(format!("dancho-diary-{}.sqlite", crate::db::new_id()));
        let pool = crate::db::open(path.to_str().unwrap()).await.unwrap();
        let user = crate::db::LOCAL_USER;
        let today = date!(2026 - 11 - 05);
        let save = |day: &str, items: serde_json::Value| json!({ "action": "save_day", "day": day, "items": items });
        let run = |args: serde_json::Value| {
            let pool = pool.clone();
            async move { run(&pool, user, &args, today).await }
        };

        let first = save(
            "2026-11-03",
            json!([{ "food": "400 g мусака", "kcal": 760, "protein": 30, "carbs": 48, "fat": 48 },
                   { "food": "2 круши", "kcal": 220, "protein": 1, "carbs": 58 }]),
        );
        let saved = run(first).await.unwrap();
        assert!(
            saved.contains("total: 980 kcal, protein 31 g, carbs 106 g, fat 48 g"),
            "{saved}"
        );

        // The oil was the whole tray's: the day is saved again, not added to.
        let corrected = save(
            "2026-11-03",
            json!([{ "food": "400 g мусака без заливка", "kcal": 580, "protein": 28, "carbs": 43, "fat": 30 },
                   { "food": "2 круши", "kcal": 220, "protein": 1, "carbs": 58 }]),
        );
        let saved = run(corrected).await.unwrap();
        assert!(saved.contains("total: 800 kcal"), "{saved}");
        assert!(!saved.contains("760"), "{saved}");

        run(save(
            "2026-11-04",
            json!([{ "food": "макарони", "kcal": 400 }]),
        ))
        .await
        .unwrap();
        let week = run(json!({ "action": "read" })).await.unwrap();
        assert!(
            week.contains("2026-11-03:") && week.contains("2026-11-04:"),
            "{week}"
        );
        assert!(
            week.contains("Average over the 2 days logged in 2026-10-30 to 2026-11-05: 600 kcal"),
            "{week}"
        );

        run(json!({ "action": "delete_day", "day": "2026-11-04" }))
            .await
            .unwrap();
        let day = run(json!({ "action": "read", "from": "2026-11-04", "to": "2026-11-04" }))
            .await
            .unwrap();
        assert_eq!(day, "Nothing is in the diary for 2026-11-04.");
        assert!(run(save("2026-11-09", json!([]))).await.is_err(), "not yet");
        assert!(
            run(json!({ "action": "read", "from": "2026-01-01" }))
                .await
                .is_err()
        );
        assert!(run(json!({ "action": "save_day" })).await.is_err());
    }
}

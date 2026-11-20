//! Current weather and a forecast from Open-Meteo, which needs no key: the
//! place is found by name, then the forecast is read for its coordinates.

use std::fmt::Write as _;
use std::time::Duration;

use dancho_protocol::ToolDefinition;
use jiff::civil::Date;
use reqwest::Url;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json;

use crate::db::Source;

pub const WEATHER: &str = "weather";
const GEOCODING_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
const OPEN_METEO: &str = "https://open-meteo.com/";
const DEFAULT_DAYS: u8 = 3;
const MAX_DAYS: u8 = 7;
/// Places asked of the search, so that a country or region given can pick one.
const MATCHES: usize = 10;
const MAX_OTHERS: usize = 3;
const CURRENT: &str = "temperature_2m,apparent_temperature,relative_humidity_2m,precipitation,\
                       weather_code,wind_speed_10m,wind_gusts_10m";
const DAILY: &str = "weather_code,temperature_2m_max,temperature_2m_min,\
                     precipitation_probability_max,precipitation_sum,wind_speed_10m_max,\
                     wind_gusts_10m_max";
/// The day's maximum counts hours already gone; these say what is still to come today.
const HOURLY: &str = "precipitation_probability";

pub struct OpenMeteo {
    client: reqwest::Client,
    geocoding: String,
    forecast: String,
}

#[derive(Deserialize)]
pub struct Args {
    place: String,
    days: Option<u8>,
}

/// A forecast as the model reads it, and the place its name was taken for.
#[derive(Debug)]
pub struct Forecast {
    pub place: String,
    pub source: Source,
    text: String,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    results: Vec<Place>,
}

#[derive(Deserialize)]
struct Place {
    name: String,
    latitude: f64,
    longitude: f64,
    country: Option<String>,
    country_code: Option<String>,
    admin1: Option<String>,
}

#[derive(Deserialize)]
struct Report {
    timezone: Option<String>,
    elevation: Option<f64>,
    current: Option<Current>,
    daily: Daily,
    hourly: Option<Hourly>,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    #[serde(default)]
    precipitation_probability: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct Current {
    time: String,
    temperature_2m: Option<f64>,
    apparent_temperature: Option<f64>,
    relative_humidity_2m: Option<f64>,
    precipitation: Option<f64>,
    weather_code: Option<u8>,
    wind_speed_10m: Option<f64>,
    wind_gusts_10m: Option<f64>,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    #[serde(default)]
    weather_code: Vec<Option<u8>>,
    #[serde(default)]
    temperature_2m_max: Vec<Option<f64>>,
    #[serde(default)]
    temperature_2m_min: Vec<Option<f64>>,
    #[serde(default)]
    precipitation_probability_max: Vec<Option<f64>>,
    #[serde(default)]
    precipitation_sum: Vec<Option<f64>>,
    #[serde(default)]
    wind_speed_10m_max: Vec<Option<f64>>,
    #[serde(default)]
    wind_gusts_10m_max: Vec<Option<f64>>,
}

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: WEATHER.into(),
        description: "The weather now and the forecast for a place, day by day for up to 7 \
                      days, from Open-Meteo: lows and highs, chance and amount of precipitation, \
                      wind. Use it, not web_search, for any question about the weather or what \
                      to expect outdoors on a coming day. The result names the place it found: \
                      check that it is the one meant, say in the answer which place the forecast \
                      is for, and cite its number."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "place": { "type": "string", "description": "A town or city, e.g. Банско or Thessaloniki; add the country or region after a comma when the name is a common one, e.g. Елена, Велико Търново" },
                "days": { "type": "integer", "minimum": 1, "maximum": 7, "description": "Days from today, default 3." }
            },
            "required": ["place"]
        }),
    }
}

impl Default for OpenMeteo {
    fn default() -> Self {
        Self::with_endpoints(GEOCODING_URL.into(), FORECAST_URL.into())
    }
}

impl OpenMeteo {
    pub fn with_endpoints(geocoding: String, forecast: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            client,
            geocoding,
            forecast,
        }
    }

    pub async fn forecast(&self, args: &Args) -> Result<Forecast, String> {
        let days = args.days.unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS);
        let (place, others) = self.locate(&args.place).await?;
        let report: Report = self
            .get(
                &self.forecast,
                &[
                    ("latitude", place.latitude.to_string()),
                    ("longitude", place.longitude.to_string()),
                    ("current", CURRENT.into()),
                    ("daily", DAILY.into()),
                    ("hourly", HOURLY.into()),
                    ("forecast_days", days.to_string()),
                    ("timezone", "auto".into()),
                ],
                "forecast",
            )
            .await?;
        let mut text = describe(&place.label(), &report);
        if args.days.is_some_and(|asked| asked > MAX_DAYS) {
            let _ = write!(text, "\nNo more than {MAX_DAYS} days ahead are given.");
        }
        if !others.is_empty() {
            let _ = write!(
                text,
                "\nOther places with this name: {}. For one of them, give the name with its \
                 country or region after a comma.",
                others.join("; ")
            );
        }
        Ok(Forecast {
            place: place.label(),
            source: Source {
                title: "Open-Meteo".into(),
                url: OPEN_METEO.into(),
                snippet: String::new(),
                ..Source::default()
            },
            text,
        })
    }

    /// The place a name stands for, and how the other matches are called.
    async fn locate(&self, asked: &str) -> Result<(Place, Vec<String>), String> {
        let mut parts = asked.split(',').map(str::trim).filter(|p| !p.is_empty());
        let name = parts.next().ok_or("give a place, e.g. Sofia")?;
        let within: Vec<String> = parts.map(str::to_lowercase).collect();
        // Asked in English, the search finds no place by its Cyrillic name.
        let cyrillic = name.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
        let found: Found = self
            .get(
                &self.geocoding,
                &[
                    ("name", name.to_owned()),
                    ("count", MATCHES.to_string()),
                    ("language", if cyrillic { "bg" } else { "en" }.into()),
                ],
                "place search",
            )
            .await?;
        let mut places = found.results;
        if places.is_empty() {
            return Err(format!(
                "no place called {name:?} was found; give a town or city by its usual name, or \
                 in Latin letters"
            ));
        }
        let chosen = places
            .iter()
            .position(|place| place.is_within(&within))
            .unwrap_or(0);
        let place = places.remove(chosen);
        let label = place.label();
        let mut others: Vec<String> = Vec::new();
        for other in places.iter().map(Place::label) {
            if other != label && !others.contains(&other) {
                others.push(other);
            }
        }
        others.truncate(MAX_OTHERS);
        Ok((place, others))
    }

    async fn get<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: &[(&str, String)],
        what: &str,
    ) -> Result<T, String> {
        let url = Url::parse_with_params(endpoint, params)
            .map_err(|error| format!("bad {what} address: {error}"))?;
        let failed = |error: reqwest::Error| format!("the {what} failed: {}", error.without_url());
        let response = self.client.get(url).send().await.map_err(failed)?;
        let status = response.status();
        let text = response.text().await.map_err(failed)?;
        let body: Option<Value> = serde_json::from_str(&text).ok();
        if let Some(reason) = body.as_ref().and_then(|b| b["reason"].as_str()) {
            return Err(format!("the {what} said: {reason}"));
        }
        match body {
            Some(body) if status.is_success() => serde_json::from_value(body)
                .map_err(|error| format!("the {what} could not be read: {error}")),
            _ => Err(format!("the {what} returned {status}")),
        }
    }
}

impl Place {
    /// Name, region and country, the region left out when it repeats the name.
    fn label(&self) -> String {
        let mut label = self.name.clone();
        for part in [&self.admin1, &self.country].into_iter().flatten() {
            if *part != self.name {
                let _ = write!(label, ", {part}");
            }
        }
        label
    }

    fn is_within(&self, within: &[String]) -> bool {
        !within.is_empty()
            && [&self.admin1, &self.country, &self.country_code]
                .into_iter()
                .flatten()
                .any(|part| within.contains(&part.to_lowercase()))
    }
}

fn describe(place: &str, report: &Report) -> String {
    let mut text = format!("Weather for {place}");
    if let Some(metres) = report.elevation {
        let _ = write!(text, " ({} m)", whole(metres));
    }
    if let Some(zone) = &report.timezone {
        let _ = write!(text, ", times in {zone}");
    }
    text.push_str(". Temperatures in °C, wind in km/h, precipitation in mm.");
    if let Some(now) = &report.current {
        let _ = write!(text, "\nNow ({})", now.time.replace('T', " "));
        let mut parts = Vec::new();
        if let Some(code) = now.weather_code {
            parts.push(sky(code));
        }
        if let Some(degrees) = now.temperature_2m {
            parts.push(format!("{}°", whole(degrees)));
        }
        if let Some(degrees) = now.apparent_temperature {
            parts.push(format!("feels like {}°", whole(degrees)));
        }
        if let Some(percent) = now.relative_humidity_2m {
            parts.push(format!("humidity {}%", whole(percent)));
        }
        parts.extend(wind(now.wind_speed_10m, now.wind_gusts_10m, "wind"));
        if let Some(mm) = now.precipitation.filter(|mm| *mm > 0.0) {
            parts.push(format!("precipitation {}", tenths(mm)));
        }
        let _ = write!(text, ": {}", parts.join(", "));
        if let Some(rest) = report
            .hourly
            .as_ref()
            .and_then(|h| rest_of_today(&now.time, h))
        {
            let _ = write!(text, "\n{rest}");
        }
    }
    let daily = &report.daily;
    for (index, day) in daily.time.iter().enumerate() {
        let at = |values: &[Option<f64>]| values.get(index).copied().flatten();
        let mut parts = Vec::new();
        if let Some(code) = daily.weather_code.get(index).copied().flatten() {
            parts.push(sky(code));
        }
        match (at(&daily.temperature_2m_min), at(&daily.temperature_2m_max)) {
            (Some(low), Some(high)) => {
                parts.push(format!("low {}°, high {}°", whole(low), whole(high)));
            }
            (Some(low), None) => parts.push(format!("low {}°", whole(low))),
            (None, Some(high)) => parts.push(format!("high {}°", whole(high))),
            (None, None) => {}
        }
        match (
            at(&daily.precipitation_probability_max),
            at(&daily.precipitation_sum),
        ) {
            (Some(chance), Some(mm)) => parts.push(format!(
                "precipitation {}% likely, {} in all",
                whole(chance),
                tenths(mm)
            )),
            (Some(chance), None) => parts.push(format!("precipitation {}% likely", whole(chance))),
            (None, Some(mm)) => parts.push(format!("precipitation {} in all", tenths(mm))),
            (None, None) => {}
        }
        parts.extend(wind(
            at(&daily.wind_speed_10m_max),
            at(&daily.wind_gusts_10m_max),
            "wind up to",
        ));
        let _ = write!(text, "\n{}: {}", dated(day), parts.join(", "));
    }
    text
}

/// The likeliest hour for rain from the current hour to midnight.
fn rest_of_today(now: &str, hourly: &Hourly) -> Option<String> {
    let (today, clock) = now.split_once('T')?;
    let hour = format!("{today}T{}:00", clock.get(..2)?);
    let (at, chance) = hourly
        .time
        .iter()
        .zip(&hourly.precipitation_probability)
        .filter(|(time, _)| time.starts_with(today) && time.as_str() >= hour.as_str())
        .filter_map(|(time, chance)| Some((time, (*chance)?)))
        .fold(
            None,
            |best: Option<(&String, f64)>, (time, chance)| match best {
                Some((_, top)) if top >= chance => best,
                _ => Some((time, chance)),
            },
        )?;
    Some(format!(
        "Rest of today: precipitation at most {}% likely, highest at {}",
        whole(chance),
        at.split_once('T')?.1
    ))
}

/// The forecast under its citation number.
pub fn render(forecast: &Forecast, number: usize) -> String {
    format!(
        "[{number}] {}\n{}\n{}",
        forecast.source.title, forecast.source.url, forecast.text
    )
}

fn wind(speed: Option<f64>, gusts: Option<f64>, name: &str) -> Option<String> {
    let mut wind = format!("{name} {}", whole(speed?));
    if let Some(gusts) = gusts {
        let _ = write!(wind, ", gusts {}", whole(gusts));
    }
    Some(wind)
}

/// The day with its weekday, which a model otherwise works out wrongly.
fn dated(day: &str) -> String {
    day.parse::<Date>().map_or_else(
        |_| day.to_owned(),
        |date| date.strftime("%a %F").to_string(),
    )
}

/// Rounded to a whole number, without the "-0" that -0.4 would print as.
fn whole(value: f64) -> String {
    let text = format!("{value:.0}");
    if text == "-0" { "0".into() } else { text }
}

fn tenths(mm: f64) -> String {
    if mm.abs() < 0.05 {
        "0 mm".into()
    } else {
        format!("{mm:.1} mm")
    }
}

/// WMO weather interpretation codes, as Open-Meteo's documentation words them.
fn sky(code: u8) -> String {
    let words = match code {
        0 => "clear sky",
        1 => "mainly clear",
        2 => "partly cloudy",
        3 => "overcast",
        45 => "fog",
        48 => "freezing fog leaving rime",
        51 => "light drizzle",
        53 => "moderate drizzle",
        55 => "dense drizzle",
        56 => "light freezing drizzle",
        57 => "dense freezing drizzle",
        61 => "slight rain",
        63 => "moderate rain",
        65 => "heavy rain",
        66 => "light freezing rain",
        67 => "heavy freezing rain",
        71 => "slight snowfall",
        73 => "moderate snowfall",
        75 => "heavy snowfall",
        77 => "snow grains",
        80 => "slight rain showers",
        81 => "moderate rain showers",
        82 => "violent rain showers",
        85 => "slight snow showers",
        86 => "heavy snow showers",
        95 => "thunderstorm",
        96 => "thunderstorm with slight hail",
        99 => "thunderstorm with heavy hail",
        other => return format!("weather code {other}"),
    };
    words.into()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::Mutex;

    use super::*;

    type Seen = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

    /// Open-Meteo's two services on one port. `places` answers a search by the
    /// language asked for; `forecast` answers with its status.
    pub(crate) async fn fake_open_meteo(
        places: fn(&str) -> Value,
        forecast: (u16, Value),
        seen: Seen,
    ) -> OpenMeteo {
        type Query = axum::extract::Query<HashMap<String, String>>;
        let log = seen.clone();
        let app = axum::Router::new()
            .route(
                "/v1/search",
                axum::routing::get(move |axum::extract::Query(query): Query| {
                    let reply = places(&query["language"]);
                    log.lock().unwrap().push(("search".into(), query));
                    async move { axum::Json(reply) }
                }),
            )
            .route(
                "/v1/forecast",
                axum::routing::get(move |axum::extract::Query(query): Query| {
                    let (status, reply) = forecast.clone();
                    seen.lock().unwrap().push(("forecast".into(), query));
                    async move {
                        (
                            axum::http::StatusCode::from_u16(status).unwrap(),
                            axum::Json(reply),
                        )
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        OpenMeteo::with_endpoints(format!("{base}/search"), format!("{base}/forecast"))
    }

    pub(crate) fn sofia(language: &str) -> Value {
        if language == "bg" {
            return json!({ "results": [
                { "id": 727_011, "name": "София", "latitude": 42.69751, "longitude": 23.32415,
                  "elevation": 562.0, "country_code": "BG", "country": "България",
                  "admin1": "София-град", "timezone": "Europe/Sofia" }
            ] });
        }
        json!({ "results": [
            { "id": 727_011, "name": "Sofia", "latitude": 42.69751, "longitude": 23.32415,
              "elevation": 562.0, "country_code": "BG", "country": "Bulgaria",
              "admin1": "Sofia-Capital", "timezone": "Europe/Sofia", "population": 1_152_556 },
            { "id": 617_367, "name": "Sofia", "latitude": 47.94, "longitude": 27.87,
              "country_code": "MD", "country": "Moldova", "admin1": "Drochia" },
            { "id": 1_056_151, "name": "Sofia", "latitude": -15.5, "longitude": 47.9,
              "country_code": "MG", "country": "Madagascar" }
        ] })
    }

    /// The forecast for Sofia as Open-Meteo gave it on 2026-11-14.
    pub(crate) fn three_days() -> Value {
        json!({
            "latitude": 42.731_186, "longitude": 23.344_542, "utc_offset_seconds": 7200,
            "timezone": "Europe/Sofia", "timezone_abbreviation": "GMT+2", "elevation": 555.0,
            "current": { "time": "2026-11-14T12:45", "interval": 900, "temperature_2m": 7.6,
                         "apparent_temperature": 2.6, "relative_humidity_2m": 63,
                         "precipitation": 0.00, "weather_code": 3, "wind_speed_10m": 20.8,
                         "wind_gusts_10m": 44.3 },
            "daily": { "time": ["2026-11-14", "2026-11-15", "2026-11-16"],
                       "weather_code": [80, 61, 61],
                       "temperature_2m_max": [12.7, 9.3, 10.9],
                       "temperature_2m_min": [4.2, 4.2, 5.2],
                       "precipitation_probability_max": [55, 23, 73],
                       "precipitation_sum": [0.90, 0.70, 4.20],
                       "wind_speed_10m_max": [21.7, 19.4, 12.9],
                       "wind_gusts_10m_max": [45.0, 40.3, 27.4] }
        })
    }

    fn args(arguments: Value) -> Args {
        serde_json::from_value(arguments).unwrap()
    }

    #[tokio::test]
    async fn a_forecast_names_its_place_and_gives_each_day() {
        let seen = Seen::default();
        let weather = fake_open_meteo(sofia, (200, three_days()), seen.clone()).await;
        let forecast = weather
            .forecast(&args(json!({ "place": " Sofia " })))
            .await
            .unwrap();
        assert_eq!(forecast.place, "Sofia, Sofia-Capital, Bulgaria");
        assert_eq!(
            render(&forecast, 2),
            "[2] Open-Meteo\n\
             https://open-meteo.com/\n\
             Weather for Sofia, Sofia-Capital, Bulgaria (555 m), times in Europe/Sofia. \
             Temperatures in °C, wind in km/h, precipitation in mm.\n\
             Now (2026-11-14 12:45): overcast, 8°, feels like 3°, humidity 63%, wind 21, gusts 44\n\
             Sat 2026-11-14: slight rain showers, low 4°, high 13°, precipitation 55% likely, \
             0.9 mm in all, wind up to 22, gusts 45\n\
             Sun 2026-11-15: slight rain, low 4°, high 9°, precipitation 23% likely, 0.7 mm in \
             all, wind up to 19, gusts 40\n\
             Mon 2026-11-16: slight rain, low 5°, high 11°, precipitation 73% likely, 4.2 mm in \
             all, wind up to 13, gusts 27\n\
             Other places with this name: Sofia, Drochia, Moldova; Sofia, Madagascar. For one of \
             them, give the name with its country or region after a comma."
        );

        let seen = seen.lock().unwrap();
        let sent: Vec<(&str, Vec<&str>)> = seen
            .iter()
            .map(|(path, query)| {
                let mut names: Vec<&str> = query.keys().map(String::as_str).collect();
                names.sort_unstable();
                (path.as_str(), names)
            })
            .collect();
        assert_eq!(
            sent,
            [
                ("search", vec!["count", "language", "name"]),
                (
                    "forecast",
                    vec![
                        "current",
                        "daily",
                        "forecast_days",
                        "hourly",
                        "latitude",
                        "longitude",
                        "timezone"
                    ]
                ),
            ],
            "nothing but the place is sent"
        );
        assert_eq!(seen[0].1["name"], "Sofia");
        assert_eq!(seen[0].1["language"], "en");
        let forecast = &seen[1].1;
        for (name, value) in [
            ("latitude", "42.69751"),
            ("longitude", "23.32415"),
            ("forecast_days", "3"),
            ("timezone", "auto"),
            ("current", CURRENT),
            ("daily", DAILY),
            ("hourly", HOURLY),
        ] {
            assert_eq!(
                forecast.get(name).map(String::as_str),
                Some(value),
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn a_cyrillic_name_is_searched_in_bulgarian_and_days_are_kept_to_seven() {
        let seen = Seen::default();
        let weather = fake_open_meteo(sofia, (200, three_days()), seen.clone()).await;
        let forecast = weather
            .forecast(&args(json!({ "place": "София", "days": 10 })))
            .await
            .unwrap();
        assert_eq!(forecast.place, "София, София-град, България");
        assert!(
            forecast
                .text
                .ends_with("\nNo more than 7 days ahead are given."),
            "{}",
            forecast.text
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].1["language"], "bg");
        assert_eq!(seen[1].1["forecast_days"], "7");
    }

    #[tokio::test]
    async fn a_country_or_region_after_a_comma_picks_the_place() {
        let seen = Seen::default();
        let weather = fake_open_meteo(sofia, (200, three_days()), seen.clone()).await;
        for (place, found) in [
            ("Sofia, Moldova", "Sofia, Drochia, Moldova"),
            ("Sofia, mg", "Sofia, Madagascar"),
            ("Sofia, drochia, MD", "Sofia, Drochia, Moldova"),
            ("Sofia, Narnia", "Sofia, Sofia-Capital, Bulgaria"),
        ] {
            let forecast = weather
                .forecast(&args(json!({ "place": place })))
                .await
                .unwrap();
            assert_eq!(forecast.place, found);
        }
        let seen = seen.lock().unwrap();
        assert!(
            seen.iter()
                .filter(|(path, _)| path == "search")
                .all(|(_, query)| query["name"] == "Sofia"),
            "only the name is searched"
        );
        assert_eq!(seen[1].1["latitude"], "47.94");
    }

    #[tokio::test]
    async fn an_unknown_place_asks_for_no_forecast() {
        fn nowhere(_: &str) -> Value {
            json!({ "generationtime_ms": 0.1 })
        }
        let seen = Seen::default();
        let weather = fake_open_meteo(nowhere, (200, three_days()), seen.clone()).await;
        let error = weather
            .forecast(&args(json!({ "place": "Qqqq" })))
            .await
            .unwrap_err();
        assert!(error.starts_with("no place called \"Qqqq\""), "{error}");
        let error = weather
            .forecast(&args(json!({ "place": " , " })))
            .await
            .unwrap_err();
        assert_eq!(error, "give a place, e.g. Sofia");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "search");
    }

    #[tokio::test]
    async fn failures_come_back_as_short_errors() {
        let refused =
            json!({ "error": true, "reason": "Latitude must be in range of -90 to 90°." });
        let weather = fake_open_meteo(sofia, (400, refused), Seen::default()).await;
        let asked = args(json!({ "place": "Sofia" }));
        let error = weather.forecast(&asked).await.unwrap_err();
        assert_eq!(
            error,
            "the forecast said: Latitude must be in range of -90 to 90°."
        );

        let weather = fake_open_meteo(sofia, (200, json!({ "daily": 3 })), Seen::default()).await;
        let error = weather.forecast(&asked).await.unwrap_err();
        assert!(
            error.starts_with("the forecast could not be read"),
            "{error}"
        );

        let weather = fake_open_meteo(sofia, (502, json!("bad gateway")), Seen::default()).await;
        let error = weather.forecast(&asked).await.unwrap_err();
        assert_eq!(error, "the forecast returned 502 Bad Gateway");

        let gone = OpenMeteo::with_endpoints(
            "http://127.0.0.1:9/v1/search".into(),
            "http://127.0.0.1:9/v1/forecast".into(),
        );
        let error = gone.forecast(&asked).await.unwrap_err();
        assert!(error.starts_with("the place search failed"), "{error}");
    }

    #[test]
    fn days_with_gaps_and_cold_are_written_plainly() {
        let report: Report = serde_json::from_value(json!({
            "daily": { "time": ["2027-01-09", "later"],
                       "weather_code": [73, 42],
                       "temperature_2m_max": [-0.4, null],
                       "temperature_2m_min": [-11.6, null],
                       "precipitation_probability_max": [null, null],
                       "precipitation_sum": [0.0, null] }
        }))
        .unwrap();
        assert_eq!(
            describe("Банско, Благоевград, България", &report),
            "Weather for Банско, Благоевград, България. Temperatures in °C, wind in km/h, \
             precipitation in mm.\n\
             Sat 2027-01-09: moderate snowfall, low -12°, high 0°, precipitation 0 mm in all\n\
             later: weather code 42"
        );
    }

    #[test]
    fn rain_still_to_come_today_is_told_apart_from_the_hours_gone() {
        let report: Report = serde_json::from_value(json!({
            "current": { "time": "2026-11-20T13:15", "temperature_2m": 17.2, "weather_code": 0 },
            "daily": { "time": ["2026-11-20"], "weather_code": [61],
                       "precipitation_probability_max": [93] },
            "hourly": { "time": ["2026-11-20T06:00", "2026-11-20T13:00", "2026-11-20T19:00",
                                 "2026-11-20T21:00", "2026-11-21T03:00"],
                        "precipitation_probability": [93, 5, 60, null, 99] }
        }))
        .unwrap();
        assert_eq!(
            describe("Павликени", &report),
            "Weather for Павликени. Temperatures in °C, wind in km/h, precipitation in mm.\n\
             Now (2026-11-20 13:15): clear sky, 17°\n\
             Rest of today: precipitation at most 60% likely, highest at 19:00\n\
             Fri 2026-11-20: slight rain, precipitation 93% likely"
        );
    }

    #[test]
    fn a_region_named_like_its_town_is_said_once() {
        let place = Place {
            name: "Plovdiv".into(),
            latitude: 42.15,
            longitude: 24.75,
            country: Some("Bulgaria".into()),
            country_code: Some("BG".into()),
            admin1: Some("Plovdiv".into()),
        };
        assert_eq!(place.label(), "Plovdiv, Bulgaria");
        assert!(place.is_within(&["bg".into()]));
        assert!(!place.is_within(&[]));
    }
}

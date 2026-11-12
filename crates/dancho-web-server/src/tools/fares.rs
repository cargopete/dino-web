//! Flight fares and hotel prices from Google Flights, Travel Explore and
//! Hotels, through `SerpApi`. Each lookup is one search on the account.

use std::fmt::Write as _;
use std::time::Duration;

use dancho_protocol::ToolCall;
use dancho_protocol::ToolDefinition;
use jiff::civil::Date;
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use super::search::without_tracking;
use crate::db::Source;
use crate::lang::Lang;

pub const FLIGHTS: &str = "flight_prices";
pub const HOTELS: &str = "hotel_prices";
const SERPAPI_URL: &str = "https://serpapi.com/search.json";
const GOOGLE_FLIGHTS: &str = "https://www.google.com/travel/flights";
const GOOGLE_HOTELS: &str = "https://www.google.com/travel/search";
const MAX_FLIGHTS: usize = 6;
const MAX_DESTINATIONS: usize = 8;
const MAX_HOTELS: usize = 6;

pub struct SerpApi {
    client: reqwest::Client,
    key: String,
    endpoint: String,
}

/// What a lookup found: a line on what was asked, then offers, each cited by
/// the page it can be booked or checked on.
#[derive(Debug)]
pub struct Fares {
    pub heading: String,
    pub offers: Vec<Offer>,
}

#[derive(Debug)]
pub struct Offer {
    pub source: Source,
    pub lines: Vec<String>,
}

#[derive(Deserialize)]
struct FlightArgs {
    from: String,
    to: Option<String>,
    outbound_date: Option<String>,
    return_date: Option<String>,
    adults: Option<u8>,
}

#[derive(Deserialize)]
struct HotelArgs {
    query: String,
    check_in_date: String,
    check_out_date: String,
    adults: Option<u8>,
}

/// One flight search, as the heading and the fallback link describe it.
struct Trip {
    from: String,
    to: Option<String>,
    outbound: Option<Date>,
    back: Option<Date>,
    adults: u8,
}

pub fn definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: FLIGHTS.into(),
            description: "Real flight fares from Google Flights for given dates. Use it, not \
                          web_search, for any question about what flights cost: search snippets \
                          only show teasers. Give IATA airport codes, several comma-separated for \
                          a city's airports (LHR,LGW,STN,LTN). Leave out `to` for the cheapest \
                          places to fly to from `from`, with or without dates. Prices are in EUR \
                          and each covers all the adults given together; a round trip's covers \
                          both ways. In the answer say which dates and how many people you \
                          assumed, and give the price found, citing its number. Two fare or hotel \
                          lookups per reply."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "from": { "type": "string", "description": "IATA code(s), e.g. SOF" },
                    "to": { "type": "string", "description": "IATA code(s); leave out for anywhere" },
                    "outbound_date": { "type": "string", "description": "YYYY-MM-DD; needed with `to`" },
                    "return_date": { "type": "string", "description": "YYYY-MM-DD; leave out for one way" },
                    "adults": { "type": "integer", "minimum": 1, "maximum": 9, "description": "default 1" }
                },
                "required": ["from"]
            }),
        },
        ToolDefinition {
            name: HOTELS.into(),
            description: "Real hotel prices from Google Hotels for given dates: nightly and \
                          total price in EUR for the adults given, rating, and the hotel's own \
                          link. Use it, not web_search, for any question about what a stay \
                          costs. In the answer say which dates and how many people you assumed, \
                          and give the price found, citing its number. Two fare or hotel lookups \
                          per reply."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "e.g. hotels in central London, or a hotel's name" },
                    "check_in_date": { "type": "string", "description": "YYYY-MM-DD" },
                    "check_out_date": { "type": "string", "description": "YYYY-MM-DD" },
                    "adults": { "type": "integer", "minimum": 1, "maximum": 9, "description": "default 2" }
                },
                "required": ["query", "check_in_date", "check_out_date"]
            }),
        },
    ]
}

impl SerpApi {
    pub fn new(key: String) -> Self {
        Self::with_endpoint(key, SERPAPI_URL.into())
    }

    pub fn with_endpoint(key: String, endpoint: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            client,
            key,
            endpoint,
        }
    }

    pub async fn run(&self, call: &ToolCall, lang: Lang) -> Result<Fares, String> {
        let bad = |error: serde_json::Error| format!("bad arguments: {error}");
        if call.name == HOTELS {
            let args = serde_json::from_value(call.arguments.clone()).map_err(bad)?;
            self.hotels(args, lang).await
        } else {
            let args = serde_json::from_value(call.arguments.clone()).map_err(bad)?;
            self.flights(args, lang).await
        }
    }

    async fn flights(&self, args: FlightArgs, lang: Lang) -> Result<Fares, String> {
        let trip = Trip {
            from: codes(&args.from).ok_or("give `from` as an IATA code, e.g. SOF")?,
            to: args.to.as_deref().and_then(codes),
            outbound: date(args.outbound_date.as_deref(), "outbound_date")?,
            back: date(args.return_date.as_deref(), "return_date")?,
            adults: adults(args.adults, 1)?,
        };
        if trip.back.is_some() && trip.outbound.is_none() {
            return Err("give outbound_date with return_date".into());
        }
        if let (Some(out), Some(back)) = (trip.outbound, trip.back)
            && back < out
        {
            return Err("return_date is before outbound_date".into());
        }
        let mut params = vec![
            ("departure_id", trip.from.clone()),
            ("adults", trip.adults.to_string()),
        ];
        if let Some(out) = trip.outbound {
            params.push(("outbound_date", out.to_string()));
            params.push(("type", if trip.back.is_some() { "1" } else { "2" }.into()));
        }
        if let Some(back) = trip.back {
            params.push(("return_date", back.to_string()));
        }
        let Some(to) = trip.to.clone() else {
            params.push(("engine", "google_travel_explore".into()));
            return explore_from(&self.get(params, lang).await?, &trip);
        };
        if trip.outbound.is_none() {
            return Err(
                "give outbound_date, YYYY-MM-DD, with `to`; leave out `to` to look \
                        anywhere"
                    .into(),
            );
        }
        params.push(("engine", "google_flights".into()));
        params.push(("arrival_id", to));
        flights_from(&self.get(params, lang).await?, &trip)
    }

    async fn hotels(&self, args: HotelArgs, lang: Lang) -> Result<Fares, String> {
        let query = args.query.trim();
        if query.is_empty() {
            return Err("give a query, e.g. hotels in central London".into());
        }
        let (Some(check_in), Some(check_out)) = (
            date(Some(&args.check_in_date), "check_in_date")?,
            date(Some(&args.check_out_date), "check_out_date")?,
        ) else {
            return Err("give check_in_date and check_out_date as YYYY-MM-DD".into());
        };
        let nights = check_in.until(check_out).map_or(0, |span| span.get_days());
        if nights < 1 {
            return Err("check_out_date must be after check_in_date".into());
        }
        let adults = adults(args.adults, 2)?;
        let params = vec![
            ("engine", "google_hotels".into()),
            ("q", query.to_owned()),
            ("check_in_date", check_in.to_string()),
            ("check_out_date", check_out.to_string()),
            ("adults", adults.to_string()),
        ];
        let body = self.get(params, lang).await?;
        let heading = format!(
            "Google Hotels, {query:?}, {check_in} to {check_out} ({nights} night{}), {adults} \
             adult{}. Prices in EUR; the total is for the whole stay.",
            plural(nights.into()),
            plural(adults.into()),
        );
        hotels_from(&body, heading, query, check_in, check_out)
    }

    async fn get(&self, mut params: Vec<(&str, String)>, lang: Lang) -> Result<Value, String> {
        let hl = match lang {
            Lang::En => "en",
            Lang::Bg => "bg",
        };
        params.extend([
            ("currency", "EUR".into()),
            ("gl", "bg".into()),
            ("hl", hl.into()),
            ("api_key", self.key.clone()),
        ]);
        let url = Url::parse_with_params(&self.endpoint, &params)
            .map_err(|error| format!("bad fare search address: {error}"))?;
        // The key is in the URL, which reqwest's errors would otherwise repeat.
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| format!("the fare search failed: {}", error.without_url()))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| format!("the fare search failed: {}", error.without_url()))?;
        let body: Option<Value> = serde_json::from_str(&text).ok();
        if let Some(error) = body.as_ref().and_then(|b| b["error"].as_str()) {
            return Err(format!("the fare search said: {error}"));
        }
        match body {
            Some(body) if status.is_success() => Ok(body),
            _ => Err(format!("the fare search returned {status}")),
        }
    }
}

/// Upper-case IATA codes, comma-separated, with the spaces dropped.
fn codes(raw: &str) -> Option<String> {
    let codes: Vec<String> = raw
        .split(',')
        .map(|code| code.trim().to_uppercase())
        .filter(|code| !code.is_empty())
        .collect();
    (!codes.is_empty()).then(|| codes.join(","))
}

fn date(raw: Option<&str>, name: &str) -> Result<Option<Date>, String> {
    match raw.map(str::trim).filter(|raw| !raw.is_empty()) {
        None => Ok(None),
        Some(raw) => raw
            .parse()
            .map(Some)
            .map_err(|_| format!("{name} {raw:?} is not YYYY-MM-DD")),
    }
}

fn adults(given: Option<u8>, default: u8) -> Result<u8, String> {
    match given.unwrap_or(default) {
        n @ 1..=9 => Ok(n),
        n => Err(format!("{n} adults is outside 1 to 9")),
    }
}

fn plural(n: i64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn euros(amount: f64) -> String {
    if amount.fract().abs() < 0.005 {
        format!("€{amount:.0}")
    } else {
        format!("€{amount:.2}")
    }
}

fn hours(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn stops(count: usize) -> String {
    match count {
        0 => "nonstop".into(),
        1 => "1 stop".into(),
        n => format!("{n} stops"),
    }
}

/// A Google Flights search for the trip, for when the response gives none.
fn flights_link(from: &str, to: &str, out: Option<Date>, back: Option<Date>) -> String {
    let mut q = format!("Flights to {to} from {from}");
    if let Some(out) = out {
        let _ = write!(q, " on {out}");
    }
    if let Some(back) = back {
        let _ = write!(q, " through {back}");
    }
    Url::parse_with_params(GOOGLE_FLIGHTS, [("q", q)])
        .map_or_else(|_| GOOGLE_FLIGHTS.into(), Into::into)
}

fn search_page(body: &Value, field: &str) -> Option<String> {
    body["search_metadata"][field]
        .as_str()
        .map(without_tracking)
}

#[derive(Deserialize)]
struct FlightOption {
    #[serde(default)]
    flights: Vec<Leg>,
    #[serde(default)]
    layovers: Vec<Layover>,
    total_duration: Option<u32>,
    price: Option<f64>,
}

#[derive(Deserialize)]
struct Leg {
    departure_airport: Airport,
    arrival_airport: Airport,
    airline: Option<String>,
    flight_number: Option<String>,
}

#[derive(Deserialize)]
struct Airport {
    id: Option<String>,
    time: Option<String>,
}

#[derive(Deserialize)]
struct Layover {
    duration: Option<u32>,
    id: Option<String>,
    #[serde(default)]
    overnight: bool,
}

#[derive(Deserialize, Default)]
struct PriceInsights {
    lowest_price: Option<f64>,
    price_level: Option<String>,
    #[serde(default)]
    typical_price_range: Vec<f64>,
}

fn flights_from(body: &Value, trip: &Trip) -> Result<Fares, String> {
    let to = trip.to.as_deref().unwrap_or_default();
    let mut options: Vec<FlightOption> = ["best_flights", "other_flights"]
        .iter()
        .filter_map(|key| Vec::<FlightOption>::deserialize(&body[*key]).ok())
        .flatten()
        .filter(|option| option.price.is_some() && !option.flights.is_empty())
        .collect();
    if options.is_empty() {
        return Err(format!(
            "no priced flights were found from {} to {to} on those dates; try other dates or \
             nearby airports",
            trip.from
        ));
    }
    options.sort_by(|a, b| {
        a.price
            .unwrap_or_default()
            .total_cmp(&b.price.unwrap_or_default())
    });
    let lines = options.iter().take(MAX_FLIGHTS).map(flight_line).collect();
    let mut heading = format!("Google Flights, {} → {to}, ", trip.from);
    match (trip.outbound, trip.back) {
        (Some(out), Some(back)) => {
            let _ = write!(heading, "round trip {out} to {back}");
        }
        (out, _) => {
            let _ = write!(
                heading,
                "one way {}",
                out.map(|d| d.to_string()).unwrap_or_default()
            );
        }
    }
    let _ = write!(
        heading,
        ", {n} adult{s}. Prices in EUR for all {n} adult{s} together{both}; times are the \
         outbound flights'.",
        n = trip.adults,
        s = plural(trip.adults.into()),
        both = if trip.back.is_some() {
            ", both ways"
        } else {
            ""
        },
    );
    let insights = PriceInsights::deserialize(&body["price_insights"]).unwrap_or_default();
    if let Some(lowest) = insights.lowest_price {
        let _ = write!(heading, " Lowest {}", euros(lowest));
        if let Some(level) = &insights.price_level {
            let _ = write!(heading, ", which Google calls {level}");
        }
        if let [low, high] = insights.typical_price_range[..] {
            let _ = write!(heading, " (usually {} to {})", euros(low), euros(high));
        }
        heading.push('.');
    }
    let url = search_page(body, "google_flights_url")
        .unwrap_or_else(|| flights_link(&trip.from, to, trip.outbound, trip.back));
    Ok(Fares {
        heading,
        offers: vec![Offer {
            source: Source {
                title: format!("Google Flights: {} → {to}", trip.from),
                url,
                snippet: String::new(),
                ..Source::default()
            },
            lines,
        }],
    })
}

fn flight_line(option: &FlightOption) -> String {
    let (first, last) = (
        &option.flights[0],
        &option.flights[option.flights.len() - 1],
    );
    let mut airlines: Vec<&str> = Vec::new();
    for airline in option
        .flights
        .iter()
        .filter_map(|leg| leg.airline.as_deref())
    {
        if !airlines.contains(&airline) {
            airlines.push(airline);
        }
    }
    let numbers: Vec<&str> = option
        .flights
        .iter()
        .filter_map(|leg| leg.flight_number.as_deref())
        .collect();
    let departs = first.departure_airport.time.as_deref().unwrap_or("?");
    let arrives = last.arrival_airport.time.as_deref().unwrap_or("?");
    // An arrival on the day it left needs only its time.
    let arrives = match (departs.split_once(' '), arrives.split_once(' ')) {
        (Some((day, _)), Some((same, time))) if day == same => time,
        _ => arrives,
    };
    let mut stops = stops(option.flights.len() - 1);
    let via: Vec<String> = option
        .layovers
        .iter()
        .map(|layover| {
            let mut stop = layover.id.clone().unwrap_or_default();
            if let Some(minutes) = layover.duration {
                let _ = write!(stop, " {}", hours(minutes));
            }
            if layover.overnight {
                stop.push_str(" overnight");
            }
            stop
        })
        .collect();
    if !via.is_empty() {
        let _ = write!(stops, " ({})", via.join(", "));
    }
    let mut line = format!(
        "{} · {} ({}) · {departs} {} → {arrives} {} · {stops}",
        euros(option.price.unwrap_or_default()),
        airlines.join(", "),
        numbers.join(", "),
        first.departure_airport.id.as_deref().unwrap_or("?"),
        last.arrival_airport.id.as_deref().unwrap_or("?"),
    );
    if let Some(minutes) = option.total_duration {
        let _ = write!(line, " · {}", hours(minutes));
    }
    line
}

#[derive(Deserialize)]
struct Place {
    name: Option<String>,
    country: Option<String>,
    destination_airport: Option<Code>,
    start_date: Option<String>,
    end_date: Option<String>,
    flight_price: Option<f64>,
    flight_duration: Option<u32>,
    number_of_stops: Option<usize>,
    airline: Option<String>,
}

#[derive(Deserialize)]
struct Code {
    code: Option<String>,
}

fn explore_from(body: &Value, trip: &Trip) -> Result<Fares, String> {
    let mut found: Vec<(f64, String, Place)> = Vec::<Place>::deserialize(&body["destinations"])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|place| {
            let price = place.flight_price?;
            let code = place.destination_airport.as_ref()?.code.clone()?;
            Some((price, code, place))
        })
        .collect();
    if found.is_empty() {
        return Err(format!(
            "no priced destinations were found from {}",
            trip.from
        ));
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let offers = found
        .into_iter()
        .take(MAX_DESTINATIONS)
        .map(|(price, code, place)| {
            let name = place.name.unwrap_or_else(|| code.clone());
            let mut line = format!("{} · {name}", euros(price));
            if let Some(country) = &place.country {
                let _ = write!(line, ", {country}");
            }
            let _ = write!(line, " ({code})");
            let (out, back) = (
                place.start_date.as_deref().and_then(|d| d.parse().ok()),
                place.end_date.as_deref().and_then(|d| d.parse().ok()),
            );
            match (&place.start_date, &place.end_date) {
                (Some(start), Some(end)) => {
                    let _ = write!(line, " · {start} to {end}");
                }
                (Some(start), None) => {
                    let _ = write!(line, " · {start}");
                }
                _ => {}
            }
            if let Some(airline) = &place.airline {
                let _ = write!(line, " · {airline}");
            }
            if let Some(count) = place.number_of_stops {
                let _ = write!(line, " · {}", stops(count));
            }
            if let Some(minutes) = place.flight_duration {
                let _ = write!(line, " · {}", hours(minutes));
            }
            Offer {
                source: Source {
                    title: format!("Google Flights: {} → {code} ({name})", trip.from),
                    url: flights_link(&trip.from, &code, out.or(trip.outbound), back.or(trip.back)),
                    snippet: String::new(),
                    ..Source::default()
                },
                lines: vec![line],
            }
        })
        .collect();
    let dates = match (trip.outbound, trip.back) {
        (Some(out), Some(back)) => format!("round trip {out} to {back}"),
        (Some(out), None) => format!("one way {out}"),
        _ => "dates chosen by Google, shown on each line".into(),
    };
    Ok(Fares {
        heading: format!(
            "Cheapest places to fly to from {} (Google Travel Explore), {dates}, {n} adult{s}. \
             Prices in EUR for all {n} adult{s} together; check one with {FLIGHTS} and `to` for \
             its flights.",
            trip.from,
            n = trip.adults,
            s = plural(trip.adults.into()),
        ),
        offers,
    })
}

#[derive(Deserialize)]
struct Property {
    name: String,
    link: Option<String>,
    rate_per_night: Option<Rate>,
    total_rate: Option<Rate>,
    hotel_class: Option<String>,
    overall_rating: Option<f64>,
    reviews: Option<u32>,
}

#[derive(Deserialize)]
struct Rate {
    extracted_lowest: Option<f64>,
}

fn hotels_from(
    body: &Value,
    heading: String,
    query: &str,
    check_in: Date,
    check_out: Date,
) -> Result<Fares, String> {
    let mut properties = Vec::<Property>::deserialize(&body["properties"]).unwrap_or_default();
    // A query naming one hotel can come back as that hotel alone, not a list.
    if properties.is_empty()
        && let Ok(one) = Property::deserialize(body)
    {
        properties.push(one);
    }
    let search = search_page(body, "google_hotels_url").unwrap_or_else(|| {
        Url::parse_with_params(
            GOOGLE_HOTELS,
            [("q", format!("{query} {check_in} to {check_out}"))],
        )
        .map_or_else(|_| GOOGLE_HOTELS.into(), Into::into)
    });
    let offers: Vec<Offer> = properties
        .into_iter()
        .filter_map(|hotel| {
            let night = hotel.rate_per_night.and_then(|r| r.extracted_lowest);
            let total = hotel.total_rate.and_then(|r| r.extracted_lowest);
            let mut line = match (night, total) {
                (Some(night), Some(total)) => {
                    format!("{} a night, {} in all", euros(night), euros(total))
                }
                (Some(night), None) => format!("{} a night", euros(night)),
                (None, Some(total)) => format!("{} in all", euros(total)),
                (None, None) => return None,
            };
            if let Some(class) = &hotel.hotel_class {
                let _ = write!(line, " · {class}");
            }
            if let Some(rating) = hotel.overall_rating {
                let _ = write!(line, " · rated {rating}");
                if let Some(reviews) = hotel.reviews {
                    let _ = write!(line, " ({reviews} reviews)");
                }
            }
            Some(Offer {
                source: Source {
                    url: hotel
                        .link
                        .as_deref()
                        .map_or_else(|| search.clone(), without_tracking),
                    title: hotel.name,
                    snippet: String::new(),
                    ..Source::default()
                },
                lines: vec![line],
            })
        })
        .take(MAX_HOTELS)
        .collect();
    if offers.is_empty() {
        return Err(format!(
            "no priced stays were found for {query:?} on those dates; try a broader query"
        ));
    }
    Ok(Fares { heading, offers })
}

/// The offers under their citation numbers, which `numbers` gives in order.
pub fn render(fares: &Fares, numbers: &[usize]) -> String {
    let mut out = fares.heading.clone();
    for (offer, number) in fares.offers.iter().zip(numbers) {
        let _ = write!(
            out,
            "\n\n[{number}] {}\n{}\n{}",
            offer.source.title,
            offer.source.url,
            offer.lines.join("\n")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::Mutex;

    use super::*;

    fn fixture(name: &str) -> Value {
        let text = match name {
            "flights" => include_str!("fixtures/serpapi_flights.json"),
            "hotels" => include_str!("fixtures/serpapi_hotels.json"),
            _ => include_str!("fixtures/serpapi_explore.json"),
        };
        serde_json::from_str(text).unwrap()
    }

    fn trip(to: Option<&str>, out: Option<&str>, back: Option<&str>, adults: u8) -> Trip {
        Trip {
            from: "SOF".into(),
            to: to.map(Into::into),
            outbound: out.map(|d| d.parse().unwrap()),
            back: back.map(|d| d.parse().unwrap()),
            adults,
        }
    }

    #[test]
    fn flights_are_listed_cheapest_first_with_their_legs() {
        let trip = trip(Some("LHR"), Some("2026-12-04"), Some("2026-12-08"), 3);
        let fares = flights_from(&fixture("flights"), &trip).unwrap();
        let text = render(&fares, &[4]);
        let lines: Vec<&str> = fares.offers[0].lines.iter().map(String::as_str).collect();
        assert_eq!(
            lines,
            [
                "€597 · Austrian (OS 798, OS 451) · 2026-12-04 21:30 SOF → 2026-12-05 08:40 LHR \
                 · 1 stop (VIE 8 h 55 min overnight) · 13 h 10 min",
                "€612 · British Airways (BA 891) · 2026-12-04 07:55 SOF → 09:50 LHR · nonstop \
                 · 3 h 55 min",
                "€744 · Lufthansa (LH 1427, LH 2474) · 2026-12-04 06:00 SOF → 09:10 LHR · 1 stop \
                 (MUC 1 h 10 min) · 5 h 10 min",
            ]
        );
        assert!(
            text.starts_with(
                "Google Flights, SOF → LHR, round trip 2026-12-04 to 2026-12-08, 3 adults. \
                 Prices in EUR for all 3 adults together, both ways"
            ),
            "{text}"
        );
        assert!(
            text.contains("Lowest €597, which Google calls typical (usually €540 to €780)."),
            "{text}"
        );
        assert!(text.contains("\n\n[4] Google Flights: SOF → LHR\nhttps://www.google.com/travel/flights?hl=en&gl=bg&curr=EUR&tfs="));
        assert!(!text.contains("utm_source"), "{text}");
        assert!(
            !text.contains("Bulgaria Air"),
            "an unpriced option is left out"
        );
    }

    #[test]
    fn without_a_search_page_the_link_is_a_google_flights_query() {
        let trip = trip(Some("LHR"), Some("2026-12-04"), None, 1);
        let body = json!({ "best_flights": fixture("flights")["best_flights"] });
        let fares = flights_from(&body, &trip).unwrap();
        assert_eq!(
            fares.offers[0].source.url,
            "https://www.google.com/travel/flights?q=Flights+to+LHR+from+SOF+on+2026-12-04"
        );
        assert!(
            fares
                .heading
                .contains("one way 2026-12-04, 1 adult. Prices in EUR for all 1 adult together;")
        );
        assert!(
            flights_from(&json!({}), &trip)
                .unwrap_err()
                .contains("no priced flights")
        );
    }

    #[test]
    fn anywhere_lists_destinations_each_with_its_own_link() {
        let fares = explore_from(&fixture("explore"), &trip(None, None, None, 2)).unwrap();
        let text = render(&fares, &[1, 2, 3]);
        assert!(text.contains("dates chosen by Google"), "{text}");
        assert!(text.contains(
            "[1] Google Flights: SOF → CIA (Рим)\n\
             https://www.google.com/travel/flights?q=Flights+to+CIA+from+SOF+on+2026-11-24+through+2026-12-01\n\
             €31 · Рим, Италия (CIA) · 2026-11-24 to 2026-12-01 · Ryanair · nonstop · 1 h 50 min"
        ), "{text}");
        assert!(text.contains("€268 · Дубай, Обединени арабски емирства (DXB) · 2026-11-28 · flydubai · 1 stop · 7 h"), "{text}");
        assert_eq!(fares.offers.len(), 3, "the unpriced place is left out");
    }

    #[test]
    fn hotels_cite_their_own_site_or_the_search() {
        let fares = hotels_from(
            &fixture("hotels"),
            "Hotels.".into(),
            "hotels in central London",
            "2026-12-04".parse().unwrap(),
            "2026-12-08".parse().unwrap(),
        )
        .unwrap();
        assert_eq!(fares.offers.len(), 2, "the unpriced rental is left out");
        let z = &fares.offers[0];
        assert_eq!(z.source.title, "The Z Hotel Covent Garden");
        assert_eq!(
            z.source.url,
            "https://www.thezhotels.com/hotels/covent-garden/"
        );
        assert_eq!(
            z.lines,
            ["€142 a night, €566 in all · 3-star hotel · rated 4.3 (2114 reviews)"]
        );
        let inn = &fares.offers[1];
        assert!(
            inn.source
                .url
                .starts_with("https://www.google.com/travel/search?q=hotels+in+central+London")
        );
        assert!(!inn.source.url.contains("utm_source"));
        assert_eq!(
            inn.lines,
            ["€119.50 a night, €478 in all · 3-star hotel · rated 4.4 (9871 reviews)"]
        );
    }

    #[test]
    fn a_single_hotel_answer_is_read_too() {
        let body = json!({
            "type": "hotel",
            "name": "Hotel Moskva",
            "link": "https://hotelmoskva.rs/",
            "rate_per_night": { "lowest": "€120", "extracted_lowest": 120 },
            "total_rate": { "lowest": "€240", "extracted_lowest": 240 }
        });
        let day = |d: &str| d.parse().unwrap();
        let fares = hotels_from(
            &body,
            String::new(),
            "Hotel Moskva",
            day("2026-12-04"),
            day("2026-12-06"),
        )
        .unwrap();
        assert_eq!(fares.offers[0].lines, ["€120 a night, €240 in all"]);
    }

    async fn fake_serpapi(reply: Value, seen: Arc<Mutex<Vec<HashMap<String, String>>>>) -> String {
        let app = axum::Router::new().route(
            "/search.json",
            axum::routing::get(
                move |axum::extract::Query(query): axum::extract::Query<
                    HashMap<String, String>,
                >| {
                    let reply = reply.clone();
                    seen.lock().unwrap().push(query);
                    async move { axum::Json(reply) }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/search.json", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        endpoint
    }

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments,
        }
    }

    #[tokio::test]
    async fn one_search_each_in_euro_from_bulgaria_in_the_chat_language() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let endpoint = fake_serpapi(fixture("flights"), seen.clone()).await;
        let serpapi = SerpApi::with_endpoint("serp-key".into(), endpoint);
        let args = json!({ "from": " sof", "to": "lhr", "outbound_date": "2026-12-04",
                           "return_date": "2026-12-08", "adults": 3 });
        serpapi.run(&call(FLIGHTS, args), Lang::Bg).await.unwrap();
        serpapi
            .run(&call(FLIGHTS, json!({ "from": "SOF" })), Lang::En)
            .await
            .unwrap_err();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let flights = &seen[0];
        for (name, value) in [
            ("engine", "google_flights"),
            ("departure_id", "SOF"),
            ("arrival_id", "LHR"),
            ("outbound_date", "2026-12-04"),
            ("return_date", "2026-12-08"),
            ("type", "1"),
            ("adults", "3"),
            ("currency", "EUR"),
            ("gl", "bg"),
            ("hl", "bg"),
            ("api_key", "serp-key"),
        ] {
            assert_eq!(flights.get(name).map(String::as_str), Some(value), "{name}");
        }
        assert_eq!(seen[1]["engine"], "google_travel_explore");
        assert_eq!(seen[1]["hl"], "en");
        assert!(!seen[1].contains_key("type"));
    }

    #[tokio::test]
    async fn arguments_are_checked_before_a_search_is_spent() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let endpoint = fake_serpapi(json!({}), seen.clone()).await;
        let serpapi = SerpApi::with_endpoint("k".into(), endpoint);
        for (name, args, why) in [
            (
                FLIGHTS,
                json!({ "from": "SOF", "to": "LHR" }),
                "give outbound_date",
            ),
            (
                FLIGHTS,
                json!({ "from": "SOF", "to": "LHR", "outbound_date": "4 Dec" }),
                "not YYYY-MM-DD",
            ),
            (
                FLIGHTS,
                json!({ "from": "SOF", "outbound_date": "2026-12-08", "return_date": "2026-12-04" }),
                "before",
            ),
            (
                FLIGHTS,
                json!({ "from": "SOF", "adults": 12 }),
                "outside 1 to 9",
            ),
            (
                HOTELS,
                json!({ "query": "Rome", "check_in_date": "2026-12-04", "check_out_date": "2026-12-04" }),
                "after",
            ),
            (HOTELS, json!({ "query": "Rome" }), "bad arguments"),
        ] {
            let error = serpapi.run(&call(name, args), Lang::En).await.unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn serpapi_errors_are_passed_on_without_the_key() {
        let endpoint = fake_serpapi(
            json!({ "error": "Google Hotels hasn't returned any results for this query." }),
            Arc::default(),
        )
        .await;
        let serpapi = SerpApi::with_endpoint("secret-key".into(), endpoint);
        let args =
            json!({ "query": "x", "check_in_date": "2026-12-04", "check_out_date": "2026-12-05" });
        let error = serpapi
            .run(&call(HOTELS, args.clone()), Lang::En)
            .await
            .unwrap_err();
        assert!(error.contains("hasn't returned any results"), "{error}");

        let gone =
            SerpApi::with_endpoint("secret-key".into(), "http://127.0.0.1:9/search.json".into());
        let error = gone.run(&call(HOTELS, args), Lang::En).await.unwrap_err();
        assert!(error.starts_with("the fare search failed"), "{error}");
        assert!(!error.contains("secret-key"), "{error}");
    }
}

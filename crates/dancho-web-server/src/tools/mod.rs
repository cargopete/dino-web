pub mod bgmamma;
pub mod clock;
pub mod fares;
pub mod fetch;
pub mod news;
mod readable;
mod render;
pub mod search;
pub mod transit;
pub mod weather;

use dancho_protocol::ToolCall;
use dancho_protocol::ToolDefinition;
use dancho_protocol::ToolOutput;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::db::Source;
use crate::lang::Lang;
use search::SearchResults;
use search::Serper;

pub const SEARCH: &str = "web_search";
pub const FETCH: &str = "web_fetch";

pub struct Tools {
    serper: Option<Serper>,
    transit: Option<transit::Transit>,
    serpapi: Option<fares::SerpApi>,
    weather: weather::OpenMeteo,
    news: news::Feeds,
    extractor: Option<crate::docs::Extractor>,
    forum: bgmamma::Forum,
}

/// What a call produced, before it is numbered against the reply's sources.
pub enum Raw {
    Search(SearchResults),
    Page(fetch::Page),
    /// Passages from a project's files, cited like pages.
    Passages(Vec<Passage>),
    /// Fares and hotel prices, each cited by the page that offers it.
    Fares(fares::Fares),
    /// Times from the Sofia timetable, which is not a citable page.
    Timetable(String),
    /// A forecast, cited by the service it came from.
    Weather(weather::Forecast),
    /// The time now, from the server's own clock.
    Clock(String),
    Failed(String),
}

#[derive(Clone)]
pub struct Passage {
    pub source: Source,
    pub text: String,
    /// From 0 to 1, after keyword and embedding fusion and the rerank.
    pub score: f32,
}

/// A finished call: what the model reads, and what the browser is told.
pub struct Done {
    pub output: ToolOutput,
    pub summary: String,
    pub new_sources: Vec<Source>,
}

#[derive(Deserialize)]
struct SearchArgs {
    query: String,
    num: Option<u8>,
}

#[derive(Deserialize)]
struct FetchArgs {
    url: String,
}

impl Tools {
    pub fn new(serper: Option<Serper>) -> Self {
        Self {
            serper,
            transit: None,
            serpapi: None,
            weather: weather::OpenMeteo::default(),
            news: news::Feeds::default(),
            extractor: None,
            forum: bgmamma::Forum::default(),
        }
    }

    /// Reads the forum through `forum` instead of the site itself.
    #[cfg(test)]
    pub fn with_forum(mut self, forum: bgmamma::Forum) -> Self {
        self.forum = forum;
        self
    }

    /// The БГ-мама pass, beside whatever the model searches for itself.
    pub async fn bg_mamma(&self, question: &str, budget: bgmamma::Budget) -> bgmamma::Found {
        self.forum
            .pass(self.serper.as_ref(), question, budget)
            .await
    }

    /// Lets `web_fetch` read PDFs and spreadsheets, with the reader uploads use.
    pub fn with_extractor(mut self, extractor: crate::docs::Extractor) -> Self {
        self.extractor = Some(extractor);
        self
    }

    async fn read_file(&self, url: String, bytes: &[u8], media_type: &str) -> Raw {
        let what = if media_type == "application/pdf" {
            "PDF"
        } else {
            "spreadsheet"
        };
        let Some(extractor) = &self.extractor else {
            return Raw::Failed(format!("{media_type} is not a text page"));
        };
        let path = std::env::temp_dir().join(format!(
            "dancho-fetch-{}.{}",
            uuid::Uuid::now_v7(),
            crate::docs::extension(media_type)
        ));
        if let Err(error) = tokio::fs::write(&path, bytes).await {
            return Raw::Failed(format!("the {what} could not be kept for reading: {error}"));
        }
        // A sheet is cut by columns below, so it is read whole first.
        let limit = if what == "PDF" {
            readable::MAX_CHARS
        } else {
            usize::MAX
        };
        let read = extractor.text_up_to(&path, media_type, limit).await;
        let _ = tokio::fs::remove_file(&path).await;
        match read {
            Ok((text, _)) if text.trim().is_empty() => Raw::Failed(format!(
                "the {what} has no text to read, perhaps a scan; use the snippet or another source"
            )),
            Ok((text, _)) => Raw::Page(fetch::Page {
                url,
                title: None,
                text: if what == "PDF" {
                    text
                } else {
                    readable::cap(latest_columns(&text))
                },
                image: None,
            }),
            Err(error) => Raw::Failed(format!("the {what} could not be read: {error}")),
        }
    }

    #[must_use]
    pub fn with_transit(mut self, transit: transit::Transit) -> Self {
        self.transit = Some(transit);
        self
    }

    #[must_use]
    pub fn with_serpapi(mut self, serpapi: fares::SerpApi) -> Self {
        self.serpapi = Some(serpapi);
        self
    }

    #[cfg(test)]
    #[must_use]
    pub fn with_weather(mut self, weather: weather::OpenMeteo) -> Self {
        self.weather = weather;
        self
    }

    /// Searches left on the Serper account, when it says.
    pub async fn balance(&self) -> Option<i64> {
        self.serper.as_ref()?.balance().await
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut tools = Vec::new();
        if self.serper.is_some() {
            tools.push(ToolDefinition {
                name: SEARCH.into(),
                description: "Search Google. Use it for anything current, local, niche or \
                              checkable: news, prices, schedules, people, products, facts \
                              that may have changed. Results are numbered for citation."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "The search query." },
                        "num": { "type": "integer", "minimum": 1, "maximum": 10,
                                 "description": "How many results, default 6." }
                    },
                    "required": ["query"]
                }),
            });
        }
        tools.push(ToolDefinition {
            name: FETCH.into(),
            description: "Read one web page as text, when a search snippet is not enough \
                          or the user gives a link. A PDF or a spreadsheet (.xlsx, .xls, .ods) \
                          is read too: when a page only links to the data, as statistics \
                          offices' pages do, read the linked file rather than the page. A wide \
                          sheet shows its latest columns."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": { "url": { "type": "string", "description": "An http(s) URL." } },
                "required": ["url"]
            }),
        });
        tools.push(weather::definition());
        tools.push(clock::definition());
        tools.push(news::definition());
        if self.transit.is_some() {
            tools.push(ToolDefinition {
                name: transit::TRANSIT.into(),
                description: "Sofia's public transport timetable (bus, tram, trolleybus, \
                              metro), from Sofia Traffic's own data. Give a line for its \
                              stops in order in each direction and its first and last \
                              departures; a stop, by name or number, for the next departures \
                              from it; or both, for that line from that stop. Use it instead \
                              of search or memory for any route, stop or time in Sofia."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "line": { "type": "string", "description": "e.g. 309, 7А, M2" },
                        "stop": { "type": "string", "description": "a stop's name, e.g. Сердика; its number, e.g. 0328, only when the person or this tool gave it, never a guess" },
                        "date": { "type": "string", "description": "YYYY-MM-DD; today when left out" }
                    }
                }),
            });
        }
        if self.serpapi.is_some() {
            tools.extend(fares::definitions());
        }
        tools
    }

    /// What the browser shows while the call runs.
    pub fn describe(call: &ToolCall) -> Value {
        match call.name.as_str() {
            SEARCH => json!({ "query": call.arguments.get("query") }),
            FETCH => json!({ "url": call.arguments.get("url") }),
            // The browser reads the document itself once it is written.
            "write_document" | "edit_document" => {
                json!({ "title": call.arguments.get("title"), "id": call.arguments.get("id") })
            }
            _ => call.arguments.clone(),
        }
    }

    pub async fn run(&self, call: &ToolCall, lang: Lang) -> Raw {
        match call.name.as_str() {
            SEARCH => {
                let Some(serper) = &self.serper else {
                    return Raw::Failed("web search is not configured".into());
                };
                match serde_json::from_value::<SearchArgs>(call.arguments.clone()) {
                    Ok(args) => {
                        let num = args.num.unwrap_or(6).clamp(1, 10);
                        serper
                            .search_loosely(&args.query, num, lang.search_locale())
                            .await
                            .map_or_else(Raw::Failed, Raw::Search)
                    }
                    Err(error) => Raw::Failed(format!("bad arguments: {error}")),
                }
            }
            FETCH => match serde_json::from_value::<FetchArgs>(call.arguments.clone()) {
                Ok(args) => match fetch::fetch(&args.url, lang.accept_language()).await {
                    Ok(fetch::Fetched::Page(page)) => Raw::Page(page),
                    Ok(fetch::Fetched::File {
                        url,
                        bytes,
                        media_type,
                        ..
                    }) => self.read_file(url, &bytes, media_type).await,
                    Err(error) => Raw::Failed(error),
                },
                Err(error) => Raw::Failed(format!("bad arguments: {error}")),
            },
            transit::TRANSIT => {
                let Some(transit) = &self.transit else {
                    return Raw::Failed("the timetable is not available".into());
                };
                match serde_json::from_value::<transit::Args>(call.arguments.clone()) {
                    Ok(args) => transit
                        .answer(&args, time::OffsetDateTime::now_utc())
                        .await
                        .map_or_else(Raw::Failed, Raw::Timetable),
                    Err(error) => Raw::Failed(format!("bad arguments: {error}")),
                }
            }
            clock::CLOCK => match serde_json::from_value::<clock::Args>(call.arguments.clone()) {
                Ok(args) => {
                    clock::now(&args, jiff::Timestamp::now()).map_or_else(Raw::Failed, Raw::Clock)
                }
                Err(error) => Raw::Failed(format!("bad arguments: {error}")),
            },
            news::NEWS => self
                .news
                .headlines()
                .await
                .map_or_else(Raw::Failed, Raw::Search),
            weather::WEATHER => {
                match serde_json::from_value::<weather::Args>(call.arguments.clone()) {
                    Ok(args) => self
                        .weather
                        .forecast(&args)
                        .await
                        .map_or_else(Raw::Failed, Raw::Weather),
                    Err(error) => Raw::Failed(format!("bad arguments: {error}")),
                }
            }
            fares::FLIGHTS | fares::HOTELS => {
                let Some(serpapi) = &self.serpapi else {
                    return Raw::Failed("fare search is not configured".into());
                };
                serpapi
                    .run(call, lang)
                    .await
                    .map_or_else(Raw::Failed, Raw::Fares)
            }
            other => Raw::Failed(format!("there is no tool called {other}")),
        }
    }
}

/// Numbers results against `sources`, adding the new ones. A URL already
/// cited keeps its number.
pub fn finish(raw: Raw, sources: &mut Vec<Source>, lang: Lang) -> Done {
    match raw {
        Raw::Search(mut results) => {
            let first = sources.len() + 1;
            let mut new_sources = Vec::new();
            // A topic the БГ-мама pass already read is cited there, by its posts.
            let read_topics: Vec<u64> = sources
                .iter()
                .filter(|s| s.origin == crate::db::Origin::Bgmamma)
                .filter_map(|s| bgmamma::topic_id(&s.url))
                .collect();
            results.organic.retain(|hit| {
                !sources.iter().any(|s| s.url == hit.url)
                    && !bgmamma::topic_id(&hit.url).is_some_and(|id| read_topics.contains(&id))
            });
            for hit in &results.organic {
                new_sources.push(hit.clone());
            }
            sources.extend(new_sources.iter().cloned());
            let count = new_sources.len();
            Done {
                output: ToolOutput::success(search::render(&results, first)),
                summary: lang.results(count),
                new_sources,
            }
        }
        Raw::Page(mut page) => {
            page.url = search::without_tracking(&page.url);
            let existing = sources.iter().position(|s| s.url == page.url);
            let (number, new_sources) = if let Some(index) = existing {
                sources[index].read = true;
                (index + 1, Vec::new())
            } else {
                let source = Source {
                    title: page.title.clone().unwrap_or_else(|| host(&page.url)),
                    url: page.url.clone(),
                    snippet: String::new(),
                    image: page.image.clone(),
                    read: true,
                    ..Source::default()
                };
                sources.push(source.clone());
                (sources.len(), vec![source])
            };
            Done {
                output: ToolOutput::success(format!(
                    "[{number}] {}\n{}\n\n{}",
                    page.title.as_deref().unwrap_or(""),
                    page.url,
                    page.text
                )),
                summary: lang.read(&host(&page.url)),
                new_sources,
            }
        }
        Raw::Passages(passages) => passages_done(passages, sources, lang),
        Raw::Fares(found) => {
            let mut new_sources = Vec::new();
            let numbers: Vec<usize> = found
                .offers
                .iter()
                .map(|offer| cite(&offer.source, sources, &mut new_sources))
                .collect();
            Done {
                output: ToolOutput::success(fares::render(&found, &numbers)),
                summary: lang.offers(found.offers.iter().map(|offer| offer.lines.len()).sum()),
                new_sources,
            }
        }
        Raw::Timetable(text) => Done {
            output: ToolOutput::success(text),
            summary: lang.timetable(),
            new_sources: Vec::new(),
        },
        Raw::Clock(text) => Done {
            output: ToolOutput::success(text),
            summary: lang.clock(),
            new_sources: Vec::new(),
        },
        Raw::Weather(forecast) => forecast_done(forecast, sources),
        Raw::Failed(message) => Done {
            summary: message.clone(),
            output: ToolOutput::error(message),
            new_sources: Vec::new(),
        },
    }
}

fn passages_done(passages: Vec<Passage>, sources: &mut Vec<Source>, lang: Lang) -> Done {
    if passages.is_empty() {
        return Done {
            output: ToolOutput::success(
                "Nothing in the project's files matched. Try other words, or the question in the \
                 language of the file.",
            ),
            summary: lang.passages(0),
            new_sources: Vec::new(),
        };
    }
    let mut new_sources = Vec::new();
    let mut output = Vec::with_capacity(passages.len());
    let count = passages.len();
    for Passage {
        source,
        text,
        score,
    } in passages
    {
        let number = cite(&source, sources, &mut new_sources);
        output.push(format!(
            "[{number}] {}\n{}\n{text}\n[relevance {score:.2}]",
            source.title, source.url
        ));
    }
    Done {
        output: ToolOutput::success(output.join("\n\n")),
        summary: lang.passages(count),
        new_sources,
    }
}

fn forecast_done(forecast: weather::Forecast, sources: &mut Vec<Source>) -> Done {
    let mut new_sources = Vec::new();
    let number = cite(&forecast.source, sources, &mut new_sources);
    Done {
        output: ToolOutput::success(weather::render(&forecast, number)),
        summary: forecast.place,
        new_sources,
    }
}

/// The source's number, adding it when it is not cited yet. What is cited
/// this way was given to the model whole, so it counts as read.
pub(crate) fn cite(
    source: &Source,
    sources: &mut Vec<Source>,
    new_sources: &mut Vec<Source>,
) -> usize {
    if let Some(index) = sources.iter().position(|s| s.url == source.url) {
        sources[index].read = true;
        return index + 1;
    }
    let source = Source {
        read: true,
        ..source.clone()
    };
    sources.push(source.clone());
    new_sources.push(source);
    sources.len()
}

fn host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned())
}

/// Columns kept of a wide sheet: its first, which name the rows, and its last,
/// which in a series are the latest dates. A bnb.bg series runs 86 columns
/// from 2005, and its households row is row 91, past any cap taken whole.
const LEADING_COLUMNS: usize = 3;
const LATEST_COLUMNS: usize = 16;

/// A sheet read by extract.py, each row cut to its first and latest columns.
fn latest_columns(text: &str) -> String {
    let keep = LEADING_COLUMNS + LATEST_COLUMNS;
    let mut widest = 0;
    let rows: Vec<String> = text
        .lines()
        .map(|line| {
            let cells: Vec<&str> = line.split(" | ").collect();
            // The row number comes first, so a row's columns start one cell in.
            if cells.len() <= keep + 1 {
                return line.to_owned();
            }
            widest = widest.max(cells.len() - 1);
            let mut kept = cells[..=LEADING_COLUMNS].to_vec();
            kept.push("…");
            kept.extend_from_slice(&cells[cells.len() - LATEST_COLUMNS..]);
            kept.join(" | ")
        })
        .collect();
    if widest == 0 {
        return text.to_owned();
    }
    format!(
        "[A wide sheet: each row shows its first {LEADING_COLUMNS} and latest {LATEST_COLUMNS} \
         of {widest} columns; the ones between are left out, so earlier dates are not here.]\n{}",
        rows.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(url: &str) -> Source {
        Source {
            title: url.into(),
            url: url.into(),
            snippet: String::new(),
            ..Source::default()
        }
    }

    #[test]
    fn a_second_search_continues_the_numbering_and_skips_repeats() {
        let mut sources = vec![source("https://a.example/")];
        let done = finish(
            Raw::Search(SearchResults {
                organic: vec![source("https://a.example/"), source("https://b.example/")],
                ..SearchResults::default()
            }),
            &mut sources,
            Lang::En,
        );
        assert_eq!(sources.len(), 2);
        assert_eq!(done.new_sources, vec![source("https://b.example/")]);
        assert!(done.output.content.contains("[2] https://b.example/"));
        assert!(!done.output.content.contains("[1]"));
    }

    #[test]
    fn a_page_already_cited_keeps_its_number() {
        let mut sources = vec![source("https://a.example/"), source("https://b.example/")];
        let done = finish(
            Raw::Page(fetch::Page {
                url: "https://b.example/".into(),
                title: Some("B".into()),
                text: "body".into(),
                image: None,
            }),
            &mut sources,
            Lang::En,
        );
        assert!(done.output.content.starts_with("[2] B"));
        assert!(done.new_sources.is_empty());
        assert_eq!(sources.len(), 2);
    }

    #[test]
    fn a_wide_sheet_keeps_its_labels_and_latest_columns() {
        let dates: Vec<String> = (2005..2027).map(|y| y.to_string()).collect();
        let text = format!(
            "[sheet 1: DEP]\n1 | Deposits by kind\n2 |  |  | {}\n91 | Households | EUR | {}",
            dates.join(" | "),
            (0..22)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(" | ")
        );
        let cut = latest_columns(&text);
        assert!(
            cut.starts_with(
                "[A wide sheet: each row shows its first 3 and latest 16 of 24 columns"
            ),
            "{cut}"
        );
        assert!(cut.contains("\n1 | Deposits by kind\n"));
        assert!(
            cut.contains("91 | Households | EUR | 0 | … | 6 | 7 |"),
            "{cut}"
        );
        assert!(cut.ends_with("| 21"));
        assert!(cut.contains("2 |  |  | 2005 | … | 2011 |") && cut.contains("| 2026\n"));
        assert_eq!(latest_columns("1 | a | b"), "1 | a | b");
    }

    #[tokio::test]
    async fn a_fetched_pdf_is_read_with_the_upload_reader() {
        let dir = std::env::temp_dir().join(format!("dancho-pdf-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("extract.sh");
        std::fs::write(
            &script,
            "if grep -q scan \"$1\"; then exit 0; fi; printf 'Use 1 g per 10 L.'\n",
        )
        .unwrap();
        let reader = crate::docs::Extractor::parse(&format!("sh {}", script.display())).unwrap();
        let tools = Tools::new(None).with_extractor(reader);
        let url = "https://example.edu/fs-52-w.pdf".to_owned();
        let pdf = "application/pdf";
        let Raw::Page(page) = tools.read_file(url.clone(), b"%PDF-1.4 dose", pdf).await else {
            panic!("the PDF is read");
        };
        assert_eq!(
            (page.url.as_str(), page.text.as_str()),
            (url.as_str(), "Use 1 g per 10 L.")
        );
        let Raw::Failed(why) = tools.read_file(url.clone(), b"%PDF-1.4 scan", pdf).await else {
            panic!("a scan has no text");
        };
        assert!(why.contains("no text"), "{why}");
        let Raw::Failed(why) = Tools::new(None).read_file(url, b"%PDF", pdf).await else {
            panic!("no reader, no PDF");
        };
        assert!(why.contains("not a text page"), "{why}");
    }
}

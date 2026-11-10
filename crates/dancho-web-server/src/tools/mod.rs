pub mod fetch;
mod readable;
pub mod search;
pub mod transit;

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
}

/// What a call produced, before it is numbered against the reply's sources.
pub enum Raw {
    Search(SearchResults),
    Page(fetch::Page),
    /// Passages from a project's files, cited like pages.
    Passages(Vec<Passage>),
    /// Times from the Sofia timetable, which is not a citable page.
    Timetable(String),
    Failed(String),
}

pub struct Passage {
    pub source: Source,
    pub text: String,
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
        }
    }

    #[must_use]
    pub fn with_transit(mut self, transit: transit::Transit) -> Self {
        self.transit = Some(transit);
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
                          or the user gives a link."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": { "url": { "type": "string", "description": "An http(s) URL." } },
                "required": ["url"]
            }),
        });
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
        tools
    }

    /// What the browser shows while the call runs.
    pub fn describe(call: &ToolCall) -> Value {
        match call.name.as_str() {
            SEARCH => json!({ "query": call.arguments.get("query") }),
            FETCH => json!({ "url": call.arguments.get("url") }),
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
                            .search(&args.query, num, lang.search_locale())
                            .await
                            .map_or_else(Raw::Failed, Raw::Search)
                    }
                    Err(error) => Raw::Failed(format!("bad arguments: {error}")),
                }
            }
            FETCH => match serde_json::from_value::<FetchArgs>(call.arguments.clone()) {
                Ok(args) => fetch::fetch(&args.url)
                    .await
                    .map_or_else(Raw::Failed, Raw::Page),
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
            results
                .organic
                .retain(|hit| !sources.iter().any(|s| s.url == hit.url));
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
                (index + 1, Vec::new())
            } else {
                let source = Source {
                    title: page.title.clone().unwrap_or_else(|| host(&page.url)),
                    url: page.url.clone(),
                    snippet: String::new(),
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
        Raw::Passages(passages) if passages.is_empty() => Done {
            output: ToolOutput::success(
                "Nothing in the project's files matched. Try other words, such as the ones the \
                 file itself would use.",
            ),
            summary: lang.passages(0),
            new_sources: Vec::new(),
        },
        Raw::Passages(passages) => {
            let mut new_sources = Vec::new();
            let mut output = Vec::with_capacity(passages.len());
            let count = passages.len();
            for Passage { source, text } in passages {
                let number = if let Some(index) = sources.iter().position(|s| s.url == source.url) {
                    index + 1
                } else {
                    sources.push(source.clone());
                    new_sources.push(source.clone());
                    sources.len()
                };
                output.push(format!(
                    "[{number}] {}\n{}\n{text}",
                    source.title, source.url
                ));
            }
            Done {
                output: ToolOutput::success(output.join("\n\n")),
                summary: lang.passages(count),
                new_sources,
            }
        }
        Raw::Timetable(text) => Done {
            output: ToolOutput::success(text),
            summary: lang.timetable(),
            new_sources: Vec::new(),
        },
        Raw::Failed(message) => Done {
            summary: message.clone(),
            output: ToolOutput::error(message),
            new_sources: Vec::new(),
        },
    }
}

fn host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(url: &str) -> Source {
        Source {
            title: url.into(),
            url: url.into(),
            snippet: String::new(),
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
            }),
            &mut sources,
            Lang::En,
        );
        assert!(done.output.content.starts_with("[2] B"));
        assert!(done.new_sources.is_empty());
        assert_eq!(sources.len(), 2);
    }
}

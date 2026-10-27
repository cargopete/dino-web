use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::db::Source;

const SERPER_URL: &str = "https://google.serper.dev/search";

pub struct Serper {
    client: reqwest::Client,
    key: String,
    endpoint: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub answer: Option<String>,
    pub knowledge: Option<String>,
    pub organic: Vec<Source>,
}

impl Serper {
    pub fn new(key: String) -> Self {
        Self::with_endpoint(key, SERPER_URL.into())
    }

    pub fn with_endpoint(key: String, endpoint: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            client,
            key,
            endpoint,
        }
    }

    /// Serper's own account endpoint, beside the search one.
    pub async fn balance(&self) -> Option<i64> {
        let account = self.endpoint.trim_end_matches("/search").to_owned() + "/account";
        let response = self
            .client
            .get(account)
            .header("X-API-KEY", &self.key)
            .send()
            .await
            .ok()?;
        let body: serde_json::Value = response.error_for_status().ok()?.json().await.ok()?;
        body["balance"].as_i64()
    }

    pub async fn search(
        &self,
        query: &str,
        num: u8,
        locale: Option<(&str, &str)>,
    ) -> Result<SearchResults, String> {
        let mut body = json!({ "q": query, "num": num });
        if let Some((country, language)) = locale {
            body["gl"] = country.into();
            body["hl"] = language.into();
        }
        let response = self
            .client
            .post(&self.endpoint)
            .header("X-API-KEY", &self.key)
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("search request failed: {error}"))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(format!(
                "search returned {status}: {}",
                truncate(&body, 300)
            ));
        }
        let body: SerperResponse = response
            .json()
            .await
            .map_err(|error| format!("search response was not understood: {error}"))?;
        Ok(body.into())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SerperResponse {
    #[serde(default)]
    organic: Vec<Organic>,
    answer_box: Option<AnswerBox>,
    knowledge_graph: Option<KnowledgeGraph>,
}

#[derive(Deserialize)]
struct Organic {
    title: String,
    link: String,
    #[serde(default)]
    snippet: String,
}

#[derive(Deserialize)]
struct AnswerBox {
    answer: Option<String>,
    snippet: Option<String>,
}

#[derive(Deserialize)]
struct KnowledgeGraph {
    title: Option<String>,
    description: Option<String>,
}

impl From<SerperResponse> for SearchResults {
    fn from(response: SerperResponse) -> Self {
        Self {
            answer: response
                .answer_box
                .and_then(|answer| answer.answer.or(answer.snippet)),
            knowledge: response.knowledge_graph.and_then(|graph| {
                match (graph.title, graph.description) {
                    (Some(title), Some(description)) => Some(format!("{title}: {description}")),
                    (None, Some(description)) => Some(description),
                    _ => None,
                }
            }),
            organic: response
                .organic
                .into_iter()
                .map(|hit| Source {
                    title: hit.title,
                    url: hit.link,
                    snippet: hit.snippet,
                })
                .collect(),
        }
    }
}

/// Numbers the results from `first`, so citations stay unique across several
/// searches in one reply.
pub fn render(results: &SearchResults, first: usize) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    if let Some(answer) = &results.answer {
        let _ = write!(out, "Answer box: {answer}\n\n");
    }
    if let Some(knowledge) = &results.knowledge {
        let _ = write!(out, "Knowledge panel: {knowledge}\n\n");
    }
    if results.organic.is_empty() {
        out.push_str("No web results.");
    }
    for (offset, hit) in results.organic.iter().enumerate() {
        let number = first + offset;
        let _ = write!(
            out,
            "[{number}] {}\n{}\n{}\n\n",
            hit.title, hit.url, hit.snippet
        );
    }
    out.trim_end().to_owned()
}

fn truncate(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_numbers_from_the_running_count() {
        let body: SerperResponse = serde_json::from_value(json!({
            "answerBox": { "snippet": "About 8,849 m" },
            "knowledgeGraph": { "title": "Everest", "description": "Earth's highest mountain" },
            "organic": [
                { "title": "A", "link": "https://a.example/", "snippet": "first" },
                { "title": "B", "link": "https://b.example/" }
            ]
        }))
        .unwrap();
        let results = SearchResults::from(body);
        assert_eq!(results.organic.len(), 2);
        assert_eq!(results.organic[1].snippet, "");

        let text = render(&results, 4);
        assert!(text.starts_with("Answer box: About 8,849 m"));
        assert!(text.contains("Knowledge panel: Everest: Earth's highest mountain"));
        assert!(text.contains("[4] A\nhttps://a.example/\nfirst"));
        assert!(text.contains("[5] B\nhttps://b.example/"));
    }

    #[test]
    fn says_so_when_there_is_nothing() {
        assert_eq!(render(&SearchResults::default(), 1), "No web results.");
    }
}

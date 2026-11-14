use std::time::Duration;

use reqwest::Url;
use reqwest::redirect;
use serde::Deserialize;
use serde_json::json;

use crate::db::Source;

const SERPER_URL: &str = "https://google.serper.dev/search";

pub struct Serper {
    client: reqwest::Client,
    /// Asks Google where a news result's redirect goes, without going there.
    redirects: reqwest::Client,
    key: String,
    endpoint: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub answer: Option<String>,
    pub knowledge: Option<String>,
    pub organic: Vec<Source>,
    /// The query these are for, when the one asked found nothing and was loosened.
    pub loosened: Option<String>,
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
        let redirects = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            client,
            redirects,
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

    /// One search in eight came back empty, each time with `site:` or a quoted
    /// phrase. Such a query is tried once more without them.
    pub async fn search_loosely(
        &self,
        query: &str,
        num: u8,
        locale: Option<(&str, &str)>,
    ) -> Result<SearchResults, String> {
        let found = self.search(query, num, locale).await?;
        let Some(loose) = loosened(query).filter(|_| found.is_empty()) else {
            return Ok(found);
        };
        let mut found = self.search(&loose, num, locale).await?;
        found.loosened = Some(loose);
        Ok(found)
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
            // The free plan rejects quoted phrases and operators like `site:`
            // with a 400. Tell the model to rephrase rather than give up.
            if status == reqwest::StatusCode::BAD_REQUEST
                && body.contains("Query pattern not allowed")
            {
                return Err(
                    "this search plan does not allow quoted phrases or operators \
                            such as site:. Search again with plain keywords instead."
                        .into(),
                );
            }
            return Err(format!(
                "search returned {status}: {}",
                truncate(&body, 300)
            ));
        }
        let body: SerperResponse = response
            .json()
            .await
            .map_err(|error| format!("search response was not understood: {error}"))?;
        let mut results = SearchResults::from(body);
        results.organic = self.unwrap_redirects(results.organic).await;
        Ok(results)
    }

    /// Puts the article in place of each Google redirect, and drops the
    /// redirects that will not say where they lead.
    async fn unwrap_redirects(&self, hits: Vec<Source>) -> Vec<Source> {
        let resolved = futures_util::future::join_all(hits.into_iter().map(|mut hit| async {
            let Some(redirect) = Url::parse(&hit.url).ok().filter(is_google_redirect) else {
                hit.url = without_tracking(&hit.url);
                return Some(hit);
            };
            let target = match spelled_out(&redirect) {
                Some(target) => target,
                None => self.follow(redirect).await?,
            };
            hit.url = without_tracking(target.as_str());
            Some(hit)
        }))
        .await;
        resolved.into_iter().flatten().collect()
    }

    async fn follow(&self, redirect: Url) -> Option<Url> {
        let response = self.redirects.get(redirect.clone()).send().await.ok()?;
        if !response.status().is_redirection() {
            return None;
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)?
            .to_str()
            .ok()?;
        redirect.join(location).ok().filter(is_article)
    }
}

impl SearchResults {
    fn is_empty(&self) -> bool {
        self.organic.is_empty() && self.answer.is_none() && self.knowledge.is_none()
    }
}

/// The query without its quotes and with each `site:` left as a plain word.
/// None when it had neither.
fn loosened(query: &str) -> Option<String> {
    let loose = query
        .replace(['"', '“', '”', '„'], " ")
        .split_whitespace()
        .map(|word| word.strip_prefix("site:").unwrap_or(word))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let same = query.split_whitespace().collect::<Vec<_>>().join(" ") == loose;
    (!same && !loose.is_empty()).then_some(loose)
}

/// The URL without the parameters that only say where a click came from,
/// such as Google's `srsltid` and `utm_source`.
pub fn without_tracking(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    let tracking = |name: &str| {
        name.starts_with("utm_")
            || name.to_ascii_lowercase().starts_with("wt.")
            || matches!(
                name,
                "srsltid"
                    | "gclid"
                    | "gbraid"
                    | "wbraid"
                    | "gad_source"
                    | "fbclid"
                    | "yclid"
                    | "mc_cid"
                    | "mc_eid"
                    | "_ga"
                    | "at_medium"
                    | "at_campaign"
            )
    };
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !tracking(name))
        .map(|(n, v)| (n.into_owned(), v.into_owned()))
        .collect();
    if url.query_pairs().count() == kept.len() {
        return raw.to_owned();
    }
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    url.into()
}

/// Serper passes on some results, news mostly, as `google.com/goto?url=` or
/// `/url?q=` links, which name Google rather than the source.
fn is_google_redirect(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| host == "google.com" || host == "www.google.com")
        && matches!(url.path(), "/goto" | "/url")
}

fn is_article(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && !is_google_redirect(url)
}

/// The target, when the redirect carries it as a plain URL and not a token.
fn spelled_out(redirect: &Url) -> Option<Url> {
    redirect
        .query_pairs()
        .filter(|(name, _)| name == "url" || name == "q")
        .find_map(|(_, value)| Url::parse(&value).ok().filter(is_article))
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
                    ..Source::default()
                })
                .collect(),
            loosened: None,
        }
    }
}

/// Numbers the results from `first`, so citations stay unique across several
/// searches in one reply.
pub fn render(results: &SearchResults, first: usize) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    if let Some(loose) = &results.loosened {
        let _ = write!(
            out,
            "Nothing matched the query as written, so these are for: {loose}\n\n"
        );
    }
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

    #[tokio::test]
    async fn google_redirects_become_the_article_or_go() {
        let google = axum::Router::new().route(
            "/goto",
            axum::routing::get(
                |axum::extract::Query(query): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    match query["url"].as_str() {
                        "CAESleads" => (
                            axum::http::StatusCode::FOUND,
                            [("location", "https://news.example/story")],
                        ),
                        _ => (
                            axum::http::StatusCode::BAD_REQUEST,
                            [("location", "https://wrong.example/")],
                        ),
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, google).await.unwrap() });
        let serper = axum::Router::new().route(
            "/search",
            axum::routing::post(move || async move {
                let goto = |token: &str| format!("http://www.google.com:{}/goto?url={token}", addr.port());
                axum::Json(json!({ "organic": [
                    { "title": "Plain", "link": "https://plain.example/" },
                    { "title": "Spelled", "link": "https://www.google.com/url?q=https%3A%2F%2Fspelled.example%2Fa%3Fb%3D1&sa=U" },
                    { "title": "Leads", "link": goto("CAESleads") },
                    { "title": "Opaque", "link": goto("CAESopaque") }
                ] }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/search", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, serper).await.unwrap() });

        let mut search = Serper::with_endpoint("key".into(), endpoint);
        search.redirects = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .resolve("www.google.com", addr)
            .build()
            .unwrap();
        let results = search.search("news", 4, None).await.unwrap();
        let urls: Vec<&str> = results.organic.iter().map(|hit| hit.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://plain.example/",
                "https://spelled.example/a?b=1",
                "https://news.example/story"
            ]
        );
    }

    #[tokio::test]
    async fn an_empty_search_is_tried_again_without_quotes_and_site() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let asked = seen.clone();
        let serper = axum::Router::new().route(
            "/search",
            axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                let asked = asked.clone();
                async move {
                    let query = body["q"].as_str().unwrap().to_owned();
                    let found = if query.contains('"') || query.contains("site:") {
                        json!([])
                    } else {
                        json!([{ "title": "Review", "link": "https://www.bnb.bg/review" }])
                    };
                    asked.lock().unwrap().push(query);
                    axum::Json(json!({ "organic": found }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/search", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, serper).await.unwrap() });
        let search = Serper::with_endpoint("key".into(), endpoint);

        let query = "site:bnb.bg \"Икономически преглед, 1/2026\" депозити";
        let results = search.search_loosely(query, 6, None).await.unwrap();
        let loose = "bnb.bg Икономически преглед, 1/2026 депозити";
        assert_eq!(*seen.lock().unwrap(), [query, loose]);
        assert_eq!(results.loosened.as_deref(), Some(loose));
        assert!(render(&results, 1).starts_with(
            "Nothing matched the query as written, so these are for: bnb.bg Икономически"
        ));

        // A plain query that finds nothing has nothing to loosen.
        seen.lock().unwrap().clear();
        assert_eq!(loosened("плодни дръвчета цени"), None);
        let results = search.search_loosely("\"\"", 6, None).await.unwrap();
        assert_eq!(results.loosened, None);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn tracking_parameters_are_dropped() {
        assert_eq!(
            without_tracking("https://dvoratbg.com/product/gherkins-paris/?srsltid=AYCX9vKU"),
            "https://dvoratbg.com/product/gherkins-paris/"
        );
        assert_eq!(
            without_tracking("https://a.example/p?id=7&utm_source=x&utm_medium=y#top"),
            "https://a.example/p?id=7#top"
        );
        assert_eq!(
            without_tracking("https://www.travelodge.co.uk/hotels/355/aldgate?WT.tsrc=GHA_Organic"),
            "https://www.travelodge.co.uk/hotels/355/aldgate"
        );
        let plain = "https://a.example/search?q=a+b&page=2";
        assert_eq!(without_tracking(plain), plain);
        assert_eq!(without_tracking("not a url"), "not a url");
    }

    #[test]
    fn says_so_when_there_is_nothing() {
        assert_eq!(render(&SearchResults::default(), 1), "No web results.");
    }

    #[tokio::test]
    async fn a_free_plan_operator_rejection_asks_for_plain_keywords() {
        let serper = axum::Router::new().route(
            "/search",
            axum::routing::post(|| async {
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(json!({
                        "message": "Query pattern not allowed for free accounts.",
                        "statusCode": 400
                    })),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/search", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, serper).await.unwrap() });

        let search = Serper::with_endpoint("key".into(), endpoint);
        let error = search
            .search("\"sportino.eu\" отзиви", 6, None)
            .await
            .err()
            .unwrap();
        assert!(error.contains("plain keywords"), "{error}");
        assert!(!error.contains("400"), "{error}");
    }
}

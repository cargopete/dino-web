//! Today's headlines from the outlets' own feeds, read once for everyone.
//!
//! The start screen's news question used to cost four searches and up to four
//! page reads each time, half of them refused. A feed is public, small and
//! says nothing about who asked.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use dancho_protocol::ToolDefinition;
use serde_json::json;

use super::search::SearchResults;
use super::search::without_tracking;
use crate::db::Source;

pub const NEWS: &str = "news";
/// Newest first in every feed, so the first few are the day's.
const PER_FEED: usize = 8;
const SUMMARY_CHARS: usize = 240;
/// A second person asking within this long reads what the first one fetched.
const FRESH: Duration = Duration::from_mins(15);
const FEEDS: [(&str, &str); 5] = [
    ("БНТ", "https://bntnews.bg/bg/rss/news.xml"),
    ("Nova", "https://nova.bg/rss/latest"),
    ("bTV", "https://btvnovinite.bg/lbin/v3/rss.php"),
    ("Дарик", "https://dariknews.bg/rss.php"),
    ("BBC", "https://feeds.bbci.co.uk/news/world/rss.xml"),
];

pub struct Feeds {
    client: reqwest::Client,
    outlets: Vec<(String, String)>,
    /// Each feed's headlines and when they were read, by its address.
    kept: Mutex<HashMap<String, (Instant, Vec<Source>)>>,
}

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: NEWS.into(),
        description: "Today's headlines, newest first, from Bulgarian outlets (БНТ, Nova, bTV, \
                      Дарик) and the BBC's world news, each with its link and a line of summary. \
                      Use it first, instead of web_search, when asked what is in the news or for \
                      the day's top stories. A headline's line is all you know of a story until \
                      you read its article with web_fetch."
            .into(),
        input_schema: json!({ "type": "object", "properties": {} }),
    }
}

impl Default for Feeds {
    fn default() -> Self {
        let feeds = FEEDS.map(|(outlet, url)| (outlet.to_owned(), url.to_owned()));
        Self::with_feeds(feeds.into())
    }
}

impl Feeds {
    pub fn with_feeds(outlets: Vec<(String, String)>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and a name builds");
        Self {
            client,
            outlets,
            kept: Mutex::default(),
        }
    }

    /// The headlines as search results, so they are numbered and cited alike.
    /// A feed that fails gives what it gave last, or is left out; only all of
    /// them giving nothing is an error.
    pub async fn headlines(&self) -> Result<SearchResults, String> {
        let read = self
            .outlets
            .iter()
            .map(|(outlet, url)| self.fresh(outlet, url));
        let organic: Vec<Source> = futures_util::future::join_all(read)
            .await
            .into_iter()
            .flatten()
            .collect();
        if organic.is_empty() {
            return Err("none of the news feeds answered; search for the news instead".into());
        }
        Ok(SearchResults {
            organic,
            ..SearchResults::default()
        })
    }

    /// Kept by feed, so one that failed is asked again the next time and the
    /// others are not.
    async fn fresh(&self, outlet: &str, url: &str) -> Vec<Source> {
        let kept = self.kept.lock().expect("kept headlines").get(url).cloned();
        if let Some((at, headlines)) = &kept
            && at.elapsed() < FRESH
        {
            return headlines.clone();
        }
        let headlines = self.read(outlet, url).await;
        if headlines.is_empty() {
            return kept.map(|(_, stale)| stale).unwrap_or_default();
        }
        let now = (Instant::now(), headlines.clone());
        self.kept
            .lock()
            .expect("kept headlines")
            .insert(url.to_owned(), now);
        headlines
    }

    async fn read(&self, outlet: &str, url: &str) -> Vec<Source> {
        let Ok(response) = self.client.get(url).send().await else {
            return Vec::new();
        };
        let Ok(xml) = response.error_for_status().map(reqwest::Response::text) else {
            return Vec::new();
        };
        items(&xml.await.unwrap_or_default(), outlet)
    }
}

/// The first items of an RSS feed. Read by hand: an HTML parser takes `<link>`
/// for an empty tag and loses the address.
fn items(xml: &str, outlet: &str) -> Vec<Source> {
    xml.split("<item")
        .skip(1)
        .filter_map(|rest| {
            let item = rest.split("</item>").next()?;
            let title = field(item, "title")?;
            let url = field(item, "link").filter(|link| link.starts_with("http"))?;
            let when = field(item, "pubDate").unwrap_or_default();
            let summary: String = field(item, "description")
                .unwrap_or_default()
                .chars()
                .take(SUMMARY_CHARS)
                .collect();
            Some(Source {
                title: format!("{outlet}: {title}"),
                url: without_tracking(&url),
                snippet: [when, summary]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                ..Source::default()
            })
        })
        .take(PER_FEED)
        .collect()
}

/// The text of `<tag>` in an item, without CDATA wrapping, markup or entities.
fn field(item: &str, tag: &str) -> Option<String> {
    let open = item.find(&format!("<{tag}"))?;
    let start = open + item[open..].find('>')? + 1;
    let end = start + item[start..].find(&format!("</{tag}>"))?;
    let raw = item[start..end]
        .trim()
        .trim_start_matches("<![CDATA[")
        .trim_end_matches("]]>");
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in unescape(raw).chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    use super::*;

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>Feed</title><link>https://example.bg/</link>
<item>
  <title><![CDATA[Рейтингът на България е &quot;потвърден&quot;]]></title>
  <link>https://example.bg/news/1?at_medium=RSS&amp;at_campaign=rss</link>
  <description><![CDATA[<p>Агенцията   запази оценката.</p>]]> </description>
  <pubDate>Sat, 14 Nov 2026 12:56:00 +0200</pubDate>
</item>
<item><title>No address</title><link></link></item>
<item><title>Second</title><link>https://example.bg/news/2</link></item>
</channel></rss>"#;

    #[test]
    fn items_are_read_with_cdata_markup_and_entities_removed() {
        let found = items(FEED, "БНТ");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].title, "БНТ: Рейтингът на България е \"потвърден\"");
        assert_eq!(found[0].url, "https://example.bg/news/1");
        assert_eq!(
            found[0].snippet,
            "Sat, 14 Nov 2026 12:56:00 +0200 · Агенцията запази оценката."
        );
        assert!(!found[0].read);
        assert_eq!(found[1].title, "БНТ: Second");
    }

    #[tokio::test]
    async fn feeds_are_read_once_and_a_dead_one_is_left_out() {
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        let missed = Arc::new(AtomicUsize::new(0));
        let lost = missed.clone();
        let app = axum::Router::new()
            .route(
                "/feed",
                axum::routing::get(move || {
                    counted.fetch_add(1, Ordering::SeqCst);
                    async { FEED }
                }),
            )
            .route(
                "/missing",
                axum::routing::get(move || {
                    lost.fetch_add(1, Ordering::SeqCst);
                    async { axum::http::StatusCode::BAD_GATEWAY }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let feeds = Feeds::with_feeds(vec![
            ("БНТ".into(), format!("{base}/feed")),
            ("Gone".into(), format!("{base}/missing")),
        ]);

        let first = feeds.headlines().await.unwrap();
        assert_eq!(first.organic.len(), 2);
        let again = feeds.headlines().await.unwrap();
        assert_eq!(again.organic, first.organic);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "the feed that answered is kept"
        );
        assert_eq!(
            missed.load(Ordering::SeqCst),
            2,
            "the one that failed is asked again"
        );

        let none = Feeds::with_feeds(vec![("Gone".into(), format!("{base}/nowhere"))]);
        assert!(
            none.headlines()
                .await
                .unwrap_err()
                .contains("search for the news")
        );
    }
}

//! The БГ-мама pass: topics on bg-mamma.com that match a question, read page by
//! page, and the posts that bear on it, kept apart from the ordinary sources.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use reqwest::Url;
use scraper::ElementRef;
use scraper::Html;
use scraper::Node;
use scraper::Selector;

use super::search::Serper;

pub const NAME: &str = "bg_mamma";
const SITE: &str = "https://www.bg-mamma.com";
/// Names Dancho and where to reach whoever runs it; robots.txt shuts out a list of
/// scrapers by name, and this is none of them.
pub const USER_AGENT: &str = concat!(
    "dancho-web/",
    env!("CARGO_PKG_VERSION"),
    " (+https://dino-web.online)"
);
const AGENT_TOKEN: &str = "dancho-web";

const PER_PAGE: u32 = 15;
const MAX_PAGES_PER_TOPIC: u32 = 5;
const MAX_POSTS: usize = 40;
const MAX_POST_CHARS: usize = 1_500;
/// Shorter than this, a post is a thank-you or a "+1".
const SHORT_POST: usize = 40;
const CACHE_FOR: Duration = Duration::from_hours(6);
const ONE_REQUEST: Duration = Duration::from_secs(10);

pub struct Post {
    pub topic: u64,
    pub id: u64,
    pub handle: String,
    pub date: String,
    pub text: String,
}

impl Post {
    pub fn permalink(&self) -> String {
        format!("{SITE}/?topic={}.msg{}#msg{}", self.topic, self.id, self.id)
    }

    /// The handle, or «потребител» when the post is about a child's or someone
    /// else's health: the citation should not tie that to a person.
    pub fn shown_handle(&self) -> &str {
        if about_others_health(&self.text) {
            "потребител"
        } else {
            &self.handle
        }
    }
}

#[derive(Clone)]
struct Page {
    title: String,
    posts: Vec<Parsed>,
    next: Option<u32>,
}

#[derive(Clone)]
struct Parsed {
    id: u64,
    handle: String,
    date: String,
    text: String,
}

/// How much the pass may take.
#[derive(Clone, Copy)]
pub struct Budget {
    pub topics: usize,
    pub time: Duration,
}

pub enum Outcome {
    Read,
    /// Nothing on the forum matched the question.
    Nothing,
    /// The site would not be read: down, refusing, or robots.txt says no.
    Unavailable,
}

pub struct Found {
    pub outcome: Outcome,
    pub posts: Vec<Post>,
    /// Each topic read, by id, with its title.
    pub topics: Vec<(u64, String)>,
    pub pages: usize,
    pub query: String,
    pub took: Duration,
}

impl Found {
    pub fn title(&self, topic: u64) -> &str {
        self.topics
            .iter()
            .find(|(id, _)| *id == topic)
            .map_or("", |(_, title)| title)
    }
}

pub type Fetch = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>> + Send + Sync,
>;

pub struct Forum {
    fetch: Fetch,
    gap: Duration,
    pages: Mutex<HashMap<(u64, u32), (Instant, Page)>>,
    robots: Mutex<Option<(Instant, bool)>>,
}

impl Default for Forum {
    fn default() -> Self {
        Self::with_fetch(
            Arc::new(|url: String| {
                Box::pin(async move { super::fetch::fetch_html(&url, USER_AGENT).await })
            }),
            Duration::from_secs(1),
        )
    }
}

impl Forum {
    /// `gap` is the pause between two requests to the site.
    pub fn with_fetch(fetch: Fetch, gap: Duration) -> Self {
        Self {
            fetch,
            gap,
            pages: Mutex::default(),
            robots: Mutex::default(),
        }
    }

    pub async fn pass(
        &self,
        serper: Option<&Serper>,
        question: &str,
        query: Option<&str>,
        budget: Budget,
    ) -> Found {
        let started = Instant::now();
        let deadline = started + budget.time;
        let query = discovery_query(question, query);
        let mut found = Found {
            outcome: Outcome::Nothing,
            posts: Vec::new(),
            topics: Vec::new(),
            pages: 0,
            query: query.clone(),
            took: Duration::ZERO,
        };
        let mut last = None;
        if !self.allowed(&mut last).await {
            found.outcome = Outcome::Unavailable;
            found.took = started.elapsed();
            return found;
        }
        let topics = match serper {
            Some(serper) => discover(serper, &query, question, budget.topics).await,
            None => Vec::new(),
        };
        let mut read: Vec<(u64, Vec<Parsed>)> = Vec::new();
        let mut failed = 0;
        // Breadth first: the first page of every topic before a second page of any.
        let mut frontier: VecDeque<(u64, u32)> = topics.iter().map(|&id| (id, 0)).collect();
        while let Some((topic, start)) = frontier.pop_front() {
            if Instant::now() + self.gap >= deadline {
                break;
            }
            let page = match self.page(topic, start, deadline, &mut last).await {
                Ok(page) => page,
                Err(error) => {
                    tracing::info!(topic, start, "bg-mamma page not read: {error}");
                    failed += 1;
                    continue;
                }
            };
            found.pages += 1;
            if start == 0 {
                found.topics.push((topic, page.title.clone()));
            }
            if let Some(next) = page
                .next
                .filter(|&next| next / PER_PAGE < MAX_PAGES_PER_TOPIC)
            {
                frontier.push_back((topic, next));
            }
            match read.iter_mut().find(|(id, _)| *id == topic) {
                Some((_, posts)) => posts.extend(page.posts),
                None => read.push((topic, page.posts)),
            }
        }
        found.posts = select(read, question);
        found.outcome = if !found.posts.is_empty() {
            Outcome::Read
        } else if failed > 0 && found.pages == 0 {
            Outcome::Unavailable
        } else {
            Outcome::Nothing
        };
        found.took = started.elapsed();
        found
    }

    async fn allowed(&self, last: &mut Option<Instant>) -> bool {
        if let Some((at, allowed)) = *self.robots.lock().expect("robots lock")
            && at.elapsed() < CACHE_FOR
        {
            return allowed;
        }
        let allowed = match self
            .polite(&format!("{SITE}/robots.txt"), last, ONE_REQUEST)
            .await
        {
            Ok(text) => robots_allows(&text, AGENT_TOKEN, "/?topic="),
            // No robots.txt to be had is no permission withdrawn, but the site
            // is probably down; the pages themselves will say.
            Err(_) => true,
        };
        *self.robots.lock().expect("robots lock") = Some((Instant::now(), allowed));
        allowed
    }

    async fn page(
        &self,
        topic: u64,
        start: u32,
        deadline: Instant,
        last: &mut Option<Instant>,
    ) -> Result<Page, String> {
        if let Some((at, page)) = self.pages.lock().expect("pages lock").get(&(topic, start))
            && at.elapsed() < CACHE_FOR
        {
            return Ok(page.clone());
        }
        let left = deadline
            .saturating_duration_since(Instant::now())
            .min(ONE_REQUEST);
        let html = self.polite(&page_url(topic, start), last, left).await?;
        let page = parse(&html, topic);
        if page.posts.is_empty() {
            return Err("no posts on the page: a login wall, a challenge or an empty topic".into());
        }
        let mut pages = self.pages.lock().expect("pages lock");
        pages.retain(|_, (at, _)| at.elapsed() < CACHE_FOR);
        pages.insert((topic, start), (Instant::now(), page.clone()));
        Ok(page)
    }

    /// One request, no sooner than `gap` after the last.
    async fn polite(
        &self,
        url: &str,
        last: &mut Option<Instant>,
        limit: Duration,
    ) -> Result<String, String> {
        if let Some(at) = *last {
            tokio::time::sleep(self.gap.saturating_sub(at.elapsed())).await;
        }
        *last = Some(Instant::now());
        tokio::time::timeout(limit, (self.fetch)(url.to_owned()))
            .await
            .map_err(|_| format!("no answer in {} s", limit.as_secs()))?
    }
}

/// The `site:` search: a short query the model wrote when there is one, else
/// the first words of the question as asked.
fn discovery_query(question: &str, query: Option<&str>) -> String {
    let own: Vec<&str> = query.map_or_else(Vec::new, |q| {
        q.split_whitespace().take(QUERY_WORDS).collect()
    });
    let words = if own.is_empty() {
        question.split_whitespace().take(24).collect()
    } else {
        own
    };
    format!("site:bg-mamma.com {}", words.join(" "))
}

/// The most words of a model-written query that are used.
pub const QUERY_WORDS: usize = 12;

/// Topic ids from a `site:` search, and from a plain one should the plan refuse
/// operators or find nothing.
async fn discover(serper: &Serper, query: &str, question: &str, limit: usize) -> Vec<u64> {
    let mut ids: Vec<u64> = Vec::new();
    let plain = format!(
        "{} bg-mamma форум",
        question
            .split_whitespace()
            .take(24)
            .collect::<Vec<_>>()
            .join(" ")
    );
    for query in [query, plain.as_str()] {
        if let Ok(results) = serper.search(query, 10, Some(("bg", "bg"))).await {
            for id in results.organic.iter().filter_map(|hit| topic_id(&hit.url)) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        if !ids.is_empty() {
            break;
        }
    }
    ids.truncate(limit);
    ids
}

/// The topic a bg-mamma.com address belongs to, however it is spelled: a later
/// page, a post anchor, `;all`, the mobile site or the `bg-mam.ma` short link.
pub fn topic_id(url: &str) -> Option<u64> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    if host == "bg-mam.ma" {
        let mut parts = url.path_segments()?;
        return (parts.next()? == "p")
            .then(|| parts.next()?.parse().ok())
            .flatten();
    }
    if !matches!(host, "www.bg-mamma.com" | "bg-mamma.com" | "m.bg-mamma.com") {
        return None;
    }
    let (_, value) = url.query_pairs().find(|(key, _)| key == "topic")?;
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Where a page of a topic starts, in posts: `?topic=1.15` is the second page.
pub fn page_start(url: &str) -> u32 {
    let Ok(url) = Url::parse(url) else { return 0 };
    let Some((_, value)) = url.query_pairs().find(|(key, _)| key == "topic") else {
        return 0;
    };
    value
        .split_once('.')
        .and_then(|(_, rest)| rest.split(';').next()?.parse().ok())
        .unwrap_or(0)
}

pub fn page_url(topic: u64, start: u32) -> String {
    if start == 0 {
        format!("{SITE}/?topic={topic}")
    } else {
        format!("{SITE}/?topic={topic}.{start}")
    }
}

fn css(selector: &str) -> Selector {
    Selector::parse(selector).expect("a fixed selector parses")
}

fn parse(html: &str, topic: u64) -> Page {
    let document = Html::parse_document(html);
    let title = document
        .select(&css("title"))
        .next()
        .map(|t| t.text().collect::<String>())
        .and_then(|t| t.split(" | ").next().map(|t| t.trim().to_owned()))
        .unwrap_or_default();
    let next = document
        .select(&css(r#"link[rel="next"]"#))
        .next()
        .and_then(|link| link.value().attr("href"))
        .filter(|href| topic_id(href) == Some(topic))
        .map(page_start)
        .filter(|&start| start > 0);
    let (handle, date, body) = (
        css(".post-user-name strong"),
        css(".post-date span[title]"),
        css(".post-content-inner"),
    );
    let posts = document
        .select(&css("div.topic-post[data-post-id]"))
        .filter_map(|post| {
            let id = post.value().attr("data-post-id")?.parse().ok()?;
            let text = post.select(&body).next().map(plain_text)?;
            Some(Parsed {
                id,
                handle: post
                    .select(&handle)
                    .next()?
                    .text()
                    .collect::<String>()
                    .trim()
                    .to_owned(),
                date: post
                    .select(&date)
                    .next()
                    .and_then(|d| d.value().attr("title"))
                    .map(day)
                    .unwrap_or_default(),
                text,
            })
        })
        .filter(|post| !post.text.is_empty())
        .collect();
    Page { title, posts, next }
}

/// "Понеделник, 23 ноември 2026 в 15:50 ч." as "23 ноември 2026".
fn day(title: &str) -> String {
    let date = title.split_once(", ").map_or(title, |(_, rest)| rest);
    date.split(" в ").next().unwrap_or(date).trim().to_owned()
}

/// A post's own words, with its line breaks, and without what it quotes.
fn plain_text(element: ElementRef<'_>) -> String {
    fn walk(node: ego_tree::NodeRef<'_, Node>, out: &mut String) {
        match node.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(element) => {
                let quoted = element.name() == "blockquote"
                    || element
                        .classes()
                        .any(|c| matches!(c, "quoteheader" | "quotefooter"));
                if matches!(element.name(), "script" | "style") || quoted {
                    return;
                }
                if element.name() == "br" {
                    out.push('\n');
                }
                for child in node.children() {
                    walk(child, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    walk(*element, &mut out);
    let lines: Vec<String> = out
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_owned()
}

/// At most [`MAX_POSTS`] posts: each topic's opening post, which says what the
/// thread is about, then those sharing most words with the question, then the rest.
fn select(read: Vec<(u64, Vec<Parsed>)>, question: &str) -> Vec<Post> {
    let stems = stems(question);
    let mut scored: Vec<((bool, usize, bool), Post)> = Vec::new();
    for (topic, posts) in read {
        for (i, parsed) in posts.into_iter().enumerate() {
            let text = cut(&redact(&parsed.text), MAX_POST_CHARS);
            let words = stems_of(&text);
            let score = stems.iter().filter(|stem| words.contains(stem)).count();
            let post = Post {
                topic,
                id: parsed.id,
                handle: parsed.handle,
                date: parsed.date,
                text,
            };
            let said = post.text.chars().count() >= SHORT_POST;
            scored.push(((i == 0, score, said), post));
        }
    }
    scored.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    scored
        .into_iter()
        .take(MAX_POSTS)
        .map(|(_, post)| post)
        .collect()
}

/// Bulgarian has no stemmer here; a word's first five letters do well enough
/// for matching a question against forum posts.
fn stems(text: &str) -> Vec<String> {
    let mut stems = stems_of(text);
    stems.sort();
    stems.dedup();
    stems
}

fn stems_of(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4)
        .map(|word| word.to_lowercase().chars().take(5).collect())
        .collect()
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

const HEALTH: &[&str] = &[
    "здрав",
    "болест",
    "болн",
    "болк",
    "лекар",
    "педиат",
    "темпер",
    "ваксин",
    "диагн",
    "лечен",
    "лекарс",
    "алерг",
    "аутиз",
    "зависим",
    "психи",
    "терап",
    "операц",
    "болниц",
    "симпт",
    "инфек",
    "антиби",
    "сироп",
    "кашл",
    "хрема",
    "обрив",
];
const OTHERS: &[&str] = &[
    "дете",
    "детет",
    "деца",
    "децат",
    "бебе",
    "бебет",
    "синът",
    "сина",
    "син ",
    "дъщер",
    "малкия",
    "малката",
    "мъжа",
    "мъжът",
    "съпруг",
    "баща",
    "свекър",
    "свекъ",
    "сестра",
    "брат",
    "баба",
    "дядо",
];

fn about_others_health(text: &str) -> bool {
    let text = text.to_lowercase();
    HEALTH.iter().any(|w| text.contains(w)) && OTHERS.iter().any(|w| text.contains(w))
}

/// Takes out what no answer should repeat: an ЕГН, a phone number, an email
/// address, a street address.
pub fn redact(text: &str) -> String {
    let words: Vec<String> = text
        .split(' ')
        .map(|word| {
            if word.contains('@') && word.contains('.') {
                "[имейл]".to_owned()
            } else {
                word.to_owned()
            }
        })
        .collect();
    streets(&numbers(&words.join(" ")))
}

/// Ten digits together are an ЕГН; nine to twelve starting with 0 or + a phone,
/// however spaced. Dates, prices and years are shorter.
fn numbers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == '+' && chars.get(i + 1).is_some_and(char::is_ascii_digit));
        if !starts || (i > 0 && chars[i - 1].is_alphanumeric()) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut end = i + usize::from(chars[i] == '+');
        let mut digits = 0;
        let mut joined = true;
        while end < chars.len() {
            if chars[end].is_ascii_digit() {
                digits += 1;
                end += 1;
            } else if matches!(chars[end], ' ' | '-' | '/' | '.' | '(' | ')')
                && chars.get(end + 1).is_some_and(char::is_ascii_digit)
            {
                joined = false;
                end += 1;
            } else {
                break;
            }
        }
        let phone = (chars[i] == '+' || chars[i] == '0') && (9..=12).contains(&digits);
        if (joined && digits == 10) || phone {
            out.push_str("[номер]");
        } else {
            out.extend(&chars[i..end]);
        }
        i = end;
    }
    out
}

/// "ул. Витоша 12" and the like, up to the house number.
fn streets(text: &str) -> String {
    let mut out = text.to_owned();
    for marker in ["ул. ", "бул. ", "улица ", "ж.к. ", "бл. "] {
        while let Some(at) = out.find(marker) {
            let rest = &out[at + marker.len()..];
            let window: String = rest.chars().take(40).collect();
            let Some(digit) = window.find(|c: char| c.is_ascii_digit()) else {
                out.replace_range(at..at + marker.len(), "[адрес] ");
                continue;
            };
            let tail = &window[digit..];
            let number = tail
                .find(|c: char| {
                    !c.is_ascii_digit() && !matches!(c, 'а' | 'б' | 'в' | 'А' | 'Б' | 'В')
                })
                .unwrap_or(tail.len());
            out.replace_range(at..at + marker.len() + digit + number, "[адрес]");
        }
    }
    out
}

/// A robots.txt group: its user agents, and its rules as (allow, path).
type Group = (Vec<String>, Vec<(bool, String)>);

/// Whether robots.txt lets `agent` read `path`. The longest matching rule
/// wins, as Google reads it; an agent without a group of its own takes `*`'s.
pub fn robots_allows(robots: &str, agent: &str, path: &str) -> bool {
    let mut groups: Vec<Group> = Vec::new();
    let mut in_rules = false;
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "user-agent" => {
                if in_rules || groups.is_empty() {
                    groups.push((Vec::new(), Vec::new()));
                    in_rules = false;
                }
                groups
                    .last_mut()
                    .expect("a group")
                    .0
                    .push(value.to_ascii_lowercase());
            }
            "allow" | "disallow" if !groups.is_empty() => {
                in_rules = true;
                if !value.is_empty() {
                    groups
                        .last_mut()
                        .expect("a group")
                        .1
                        .push((key == "allow", value.to_owned()));
                }
            }
            _ => {}
        }
    }
    let agent = agent.to_ascii_lowercase();
    let mine = groups.iter().find(|(agents, _)| agents.contains(&agent));
    let Some((_, rules)) = mine.or_else(|| {
        groups
            .iter()
            .find(|(agents, _)| agents.iter().any(|a| a == "*"))
    }) else {
        return true;
    };
    rules
        .iter()
        .filter(|(_, rule)| path.starts_with(rule.trim_end_matches(['*', '$'])))
        .max_by_key(|(allow, rule)| (rule.len(), *allow))
        .is_none_or(|(allow, _)| *allow)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(bytes: &[u8]) -> String {
        encoding_rs::WINDOWS_1251.decode(bytes).0.into_owned()
    }

    fn first_page() -> String {
        fixture(include_bytes!("fixtures/bgmamma_topic.html"))
    }

    fn second_page() -> String {
        fixture(include_bytes!("fixtures/bgmamma_topic_15.html"))
    }

    #[test]
    fn the_models_query_is_used_and_the_question_is_the_fallback() {
        assert_eq!(
            discovery_query("Кога домати трябва?", Some("  домати засаждане  ")),
            "site:bg-mamma.com домати засаждане"
        );
        for none in [None, Some(""), Some("  \n ")] {
            assert_eq!(
                discovery_query("  неща които  помагат ", none),
                "site:bg-mamma.com неща които помагат"
            );
        }
        let long = (1..=40)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        let got = discovery_query("въпрос", Some(&long));
        assert_eq!(got.split_whitespace().count(), 1 + QUERY_WORDS);
        assert!(got.ends_with("w12"));
    }

    #[test]
    fn every_spelling_of_a_topic_is_one_topic() {
        for url in [
            "https://www.bg-mamma.com/?topic=1927773",
            "https://www.bg-mamma.com/?topic=1927773.15",
            "https://www.bg-mamma.com/?topic=1927773.msg51770795#msg51770795",
            "https://www.bg-mamma.com/?topic=1927773;all",
            "https://bg-mamma.com/?topic=1927773.0",
            "https://m.bg-mamma.com/?topic=1927773.30",
            "https://bg-mam.ma/p/1927773/51770795",
        ] {
            assert_eq!(topic_id(url), Some(1_927_773), "{url}");
        }
        assert_eq!(topic_id("https://www.bg-mamma.com/?board=375"), None);
        assert_eq!(topic_id("https://example.com/?topic=1"), None);
        assert_eq!(page_start("https://www.bg-mamma.com/?topic=1927773.15"), 15);
        assert_eq!(
            page_start("https://www.bg-mamma.com/?topic=1927773.msg51770795"),
            0
        );
        assert_eq!(page_start("https://www.bg-mamma.com/?topic=1927773"), 0);
        assert_eq!(
            page_url(1_927_773, 0),
            "https://www.bg-mamma.com/?topic=1927773"
        );
        assert_eq!(
            page_url(1_927_773, 30),
            "https://www.bg-mamma.com/?topic=1927773.30"
        );
    }

    #[test]
    fn a_topic_page_gives_its_posts_and_the_next_page() {
        let page = parse(&first_page(), 900_001);
        assert_eq!(page.title, "Бебето не спи през нощта");
        assert_eq!(page.posts.len(), 15);
        assert_eq!(page.next, Some(15));
        let first = &page.posts[0];
        assert_eq!((first.id, first.handle.as_str()), (51_770_000, "Слънчо"));
        assert_eq!(first.date, "23 ноември 2026");
        assert!(
            first.text.starts_with("Бебето ми на 6 месеца"),
            "{}",
            first.text
        );
        assert!(first.text.contains('\n'), "line breaks are kept");
        let quoting = &page.posts[5];
        assert!(!quoting.text.contains("цитиран текст"), "{}", quoting.text);

        let last = parse(&second_page(), 900_001);
        assert_eq!(last.posts.len(), 3);
        assert_eq!(last.next, None);
        assert_eq!(
            Post {
                topic: 900_001,
                id: 51_770_015,
                handle: String::new(),
                date: String::new(),
                text: String::new()
            }
            .permalink(),
            "https://www.bg-mamma.com/?topic=900001.msg51770015#msg51770015"
        );
    }

    #[test]
    fn a_page_without_posts_is_not_a_topic() {
        let page = parse(
            "<html><title>Вход | BG-Mamma</title><form action=\"/?action=login\"></form></html>",
            1,
        );
        assert!(page.posts.is_empty());
    }

    #[test]
    fn numbers_and_addresses_are_taken_out() {
        let text = "Звънни ми на 0888 123 456 или +359 88 812 3456, пиши на gergana@example.com, \
                    живея на ул. Витоша 12, ЕГН 2412310000. Беше на 23.11.2026, струва 1 500 лв.";
        let clean = redact(text);
        for gone in ["0888", "+359", "gergana", "Витоша 12", "2412310000"] {
            assert!(!clean.contains(gone), "{gone}: {clean}");
        }
        for kept in ["23.11.2026", "1 500 лв", "[номер]", "[адрес]", "[имейл]"] {
            assert!(clean.contains(kept), "{kept}: {clean}");
        }
    }

    #[test]
    fn a_post_about_a_childs_health_is_not_tied_to_its_author() {
        let post = |text: &str| Post {
            topic: 1,
            id: 1,
            handle: "Rosi".into(),
            date: String::new(),
            text: text.into(),
        };
        assert_eq!(
            post("Педиатърът каза, че детето има температура.").shown_handle(),
            "потребител"
        );
        assert_eq!(
            post("При нас помогна ранен час за лягане.").shown_handle(),
            "Rosi"
        );
        assert_eq!(
            post("Бебето спи добре в собствено легло.").shown_handle(),
            "Rosi"
        );
    }

    #[test]
    fn robots_txt_is_read_by_groups() {
        let site = include_str!("fixtures/bgmamma_robots.txt");
        assert!(robots_allows(site, AGENT_TOKEN, "/?topic=1"));
        assert!(
            !robots_allows(site, "wget", "/?topic=1"),
            "a named scraper is shut out"
        );
        assert!(!robots_allows(
            "User-agent: *\nDisallow: /\n",
            AGENT_TOKEN,
            "/?topic=1"
        ));
        assert!(!robots_allows(
            "User-agent: *\nDisallow: /?topic=\n",
            AGENT_TOKEN,
            "/?topic=1"
        ));
        assert!(robots_allows(
            "User-agent: *\nDisallow: /?action=\n",
            AGENT_TOKEN,
            "/?topic=1"
        ));
        assert!(robots_allows("", AGENT_TOKEN, "/?topic=1"));
    }

    #[test]
    fn the_opening_post_and_the_best_matches_are_kept() {
        let page = parse(&first_page(), 900_001);
        let posts = select(
            vec![(900_001, page.posts)],
            "Как да оправим съня на бебето?",
        );
        assert_eq!(posts[0].id, 51_770_000, "the opening post leads");
        assert_eq!(
            posts[1].id, 51_770_001,
            "then the post that shares the question's words"
        );
        assert_eq!(posts.len(), 15);
        assert!(
            posts.iter().all(|p| !p.text.contains("0888")),
            "redacted before the model sees it"
        );
    }

    fn served(pages: Arc<Mutex<Vec<String>>>, robots: &'static str) -> Fetch {
        Arc::new(move |url: String| {
            pages.lock().unwrap().push(url.clone());
            Box::pin(async move {
                if url.ends_with("/robots.txt") {
                    Ok(robots.to_owned())
                } else if url.ends_with("?topic=900001") {
                    Ok(first_page())
                } else if url.ends_with("?topic=900001.15") {
                    Ok(second_page())
                } else {
                    Err("the page returned 403 Forbidden".into())
                }
            })
        })
    }

    #[tokio::test]
    async fn a_topic_is_read_to_its_last_page_and_kept_for_next_time() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let forum = Forum::with_fetch(
            served(asked.clone(), "User-agent: *\nAllow: /\n"),
            Duration::ZERO,
        );
        let budget = Budget {
            topics: 5,
            time: Duration::from_secs(5),
        };
        let mut last = None;
        let first = forum
            .page(900_001, 0, Instant::now() + budget.time, &mut last)
            .await
            .unwrap();
        let second = forum
            .page(900_001, 15, Instant::now() + budget.time, &mut last)
            .await
            .unwrap();
        assert_eq!(first.posts.len() + second.posts.len(), 18);
        forum
            .page(900_001, 0, Instant::now() + budget.time, &mut last)
            .await
            .unwrap();
        assert_eq!(
            asked.lock().unwrap().len(),
            2,
            "the second read of a page is cached"
        );
    }

    #[tokio::test]
    async fn a_robots_txt_that_says_no_stops_the_pass() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let forum = Forum::with_fetch(
            served(asked.clone(), "User-agent: *\nDisallow: /\n"),
            Duration::ZERO,
        );
        let found = forum
            .pass(
                None,
                "сън",
                None,
                Budget {
                    topics: 5,
                    time: Duration::from_secs(5),
                },
            )
            .await;
        assert!(matches!(found.outcome, Outcome::Unavailable));
        assert_eq!(
            *asked.lock().unwrap(),
            ["https://www.bg-mamma.com/robots.txt"]
        );
    }
}

//! Reranks a project search's shortlist with a small model, Claude's or DeepSeek's, which reads
//! the search and each passage with its file and section and grades the ones
//! that answer it. Fused order stands when it is slow, fails or answers oddly.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::bail;
use serde_json::Value;
use serde_json::json;

pub const MODEL: &str = crate::vision::ANTHROPIC_MODEL;
const BASE: &str = "https://api.anthropic.com";
/// How many fused candidates are graded.
pub const POOL: usize = 40;
const TIMEOUT: Duration = Duration::from_secs(4);
const PASSAGE_CHARS: usize = 1_200;
const MAX_TOKENS: u32 = 1_000;
/// The highest grade the model gives.
const TOP_GRADE: u64 = 3;

/// Which reranker project search uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Anthropic,
    DeepSeek,
    Qwen,
}

impl Choice {
    /// `setting` is `DANCHO_WEB_RERANK`: `anthropic`, `deepseek`, `qwen` or `off`.
    /// Unset, Qwen's reranker is kept where Qwen embeds, else Claude's where
    /// there is an Anthropic key, else DeepSeek's.
    pub fn choose(
        setting: Option<&str>,
        anthropic: bool,
        deepseek: bool,
        qwen: bool,
    ) -> anyhow::Result<Option<Self>> {
        match setting.map(|s| s.trim().to_lowercase()).as_deref() {
            None | Some("") => Ok(if qwen {
                Some(Self::Qwen)
            } else if anthropic {
                Some(Self::Anthropic)
            } else if deepseek {
                Some(Self::DeepSeek)
            } else {
                None
            }),
            Some("off") => Ok(None),
            Some("anthropic") if anthropic => Ok(Some(Self::Anthropic)),
            Some("anthropic") => bail!("DANCHO_WEB_RERANK=anthropic needs ANTHROPIC_API_KEY"),
            Some("deepseek") if deepseek => Ok(Some(Self::DeepSeek)),
            Some("deepseek") => bail!("DANCHO_WEB_RERANK=deepseek needs DEEPSEEK_API_KEY"),
            Some("qwen") if qwen => Ok(Some(Self::Qwen)),
            Some("qwen") => bail!("DANCHO_WEB_RERANK=qwen needs Qwen embeddings (QWEN_API_KEY)"),
            Some(other) => {
                bail!("DANCHO_WEB_RERANK={other} is not anthropic, deepseek, qwen or off")
            }
        }
    }
}

/// One passage put to the reranker.
pub struct Candidate<'a> {
    pub id: i64,
    pub file: &'a str,
    pub page: Option<i64>,
    pub text: &'a str,
}

/// Grades from 0 to 1 by passage, for those the model found relevant.
pub type Grades = HashMap<i64, f32>;

#[cfg(test)]
type ScriptFn = std::sync::Arc<dyn Fn(&str) -> anyhow::Result<String> + Send + Sync>;

enum Transport {
    Http {
        client: reqwest::Client,
        base: String,
        key: String,
    },
    /// Answers with what the function makes of the prompt, after `delay`.
    #[cfg(test)]
    Script { delay: Duration, reply: ScriptFn },
}

pub struct Reranker {
    model: String,
    /// DeepSeek takes Anthropic's format but not its `json_schema` output.
    schema_in_prompt: bool,
    timeout: Duration,
    transport: Transport,
}

/// What one reply's searches had graded, and what that took. A search repeated
/// in the same reply is not graded twice.
#[derive(Default)]
pub struct Reply {
    cache: Mutex<HashMap<u64, Grades>>,
    log: Mutex<Vec<Graded>>,
}

/// One call to the reranker, for the trace.
#[derive(Debug, Clone, PartialEq)]
pub struct Graded {
    pub passages: usize,
    pub took: Duration,
    pub usd: f64,
    /// Why the fused order was kept, when it was.
    pub failed: Option<String>,
}

impl Reply {
    /// The calls made since the last time this was asked.
    pub fn take(&self) -> Vec<Graded> {
        std::mem::take(&mut *self.log.lock().expect("the rerank log lock"))
    }
}

impl Graded {
    pub fn note(&self, model: &str) -> String {
        let ms = crate::trace::millis(self.took);
        match &self.failed {
            None => format!(
                "rerank on {model}: {} passages in {ms} ms, about ${:.4}",
                self.passages, self.usd
            ),
            Some(why) => format!("rerank skipped after {ms} ms ({why}); fused order kept"),
        }
    }
}

impl Reranker {
    pub fn anthropic(key: String) -> Self {
        Self::http(BASE, key)
    }

    pub fn deepseek(key: String) -> Self {
        Self {
            model: crate::models::DEEPSEEK.to_owned(),
            schema_in_prompt: true,
            ..Self::http(crate::vision::DEEPSEEK_BASE, key)
        }
    }

    pub(crate) fn http(base: &str, key: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT * 3)
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and an agent builds");
        Self {
            model: MODEL.to_owned(),
            schema_in_prompt: false,
            timeout: TIMEOUT,
            transport: Transport::Http {
                client,
                base: base.trim_end_matches('/').to_owned(),
                key,
            },
        }
    }

    /// A stand-in for tests: `reply` gets the prompt and returns the model's text.
    #[cfg(test)]
    pub(crate) fn scripted(
        delay: Duration,
        reply: impl Fn(&str) -> anyhow::Result<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            model: "script".into(),
            schema_in_prompt: false,
            timeout: TIMEOUT,
            transport: Transport::Script {
                delay,
                reply: std::sync::Arc::new(reply),
            },
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Grades for `candidates`, or `None` when the fused order should stand.
    pub async fn grade(
        &self,
        queries: &[String],
        candidates: &[Candidate<'_>],
        reply: Option<&Reply>,
    ) -> Option<Grades> {
        if candidates.is_empty() {
            return None;
        }
        let key = cache_key(queries, candidates);
        if let Some(reply) = reply
            && let Some(grades) = reply.cache.lock().expect("the rerank cache lock").get(&key)
        {
            return Some(grades.clone());
        }
        let started = Instant::now();
        let prompt = prompt(queries, candidates);
        let result = match tokio::time::timeout(self.timeout, self.ask(&prompt)).await {
            Ok(Ok((text, usd))) => parse(&text, candidates).map(|grades| (grades, usd)),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(anyhow::anyhow!("timed out")),
        };
        let took = started.elapsed();
        let (grades, record) = match result {
            Ok((grades, usd)) => (
                Some(grades),
                Graded {
                    passages: candidates.len(),
                    took,
                    usd,
                    failed: None,
                },
            ),
            Err(error) => {
                tracing::warn!("project search kept the fused order: {error:#}");
                (
                    None,
                    Graded {
                        passages: candidates.len(),
                        took,
                        usd: 0.0,
                        failed: Some(format!("{error:#}")),
                    },
                )
            }
        };
        tracing::debug!(?record, "project search reranked");
        if let Some(reply) = reply {
            if let Some(grades) = &grades {
                reply
                    .cache
                    .lock()
                    .expect("the rerank cache lock")
                    .insert(key, grades.clone());
            }
            reply.log.lock().expect("the rerank log lock").push(record);
        }
        grades
    }

    async fn ask(&self, prompt: &str) -> anyhow::Result<(String, f64)> {
        let (client, base, key) = match &self.transport {
            Transport::Http { client, base, key } => (client, base, key),
            #[cfg(test)]
            Transport::Script { delay, reply } => {
                tokio::time::sleep(*delay).await;
                return reply(prompt).map(|text| (text, 0.0));
            }
        };
        let prompt = if self.schema_in_prompt {
            crate::vision::with_schema(prompt, &schema())
        } else {
            prompt.to_owned()
        };
        let body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "thinking": { "type": "disabled" },
            "output_config": {
                "effort": "low",
                "format": { "type": "json_schema", "schema": schema() }
            },
            "system": SYSTEM,
            "messages": [{ "role": "user", "content": prompt }]
        });
        let response = client
            .post(format!("{base}/v1/messages"))
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .context("the reranker could not be reached")?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .context("the reranker replied oddly")?;
        if !status.is_success() {
            let message = reply["error"]["message"].as_str().unwrap_or("no message");
            bail!("the reranker refused ({status}): {message}");
        }
        let text: String = reply["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect();
        let usage = &reply["usage"];
        let (input, output) = crate::vision::price(&self.model);
        #[allow(clippy::cast_precision_loss)]
        let usd = (usage["input_tokens"].as_u64().unwrap_or(0) as f64 * input
            + usage["output_tokens"].as_u64().unwrap_or(0) as f64 * output)
            / 1_000_000.0;
        Ok((text, usd))
    }
}

const SYSTEM: &str = "You rank passages from a person's files for a search they ran. \
The search and the passages may be in different languages, such as a Bulgarian search over an \
English textbook; judge meaning, not shared words.\n\
Grade each passage that bears on the search:\n\
3: it holds the answer itself: the definition, theorem, rule, formula, worked example, table \
value or fact asked for.\n\
2: it holds part of the answer, or what the answer directly rests on.\n\
1: it is on the topic but does not answer: a passing mention, an exercise list, a summary, a \
table of contents or an index.\n\
Leave out passages that do not bear on it. List at most 15 graded passages, best first, the \
passage that answers most directly at the top. When several wordings of one search are given, they ask \
the same thing.";

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ranking": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "grade": { "type": "integer" }
                    },
                    "required": ["id", "grade"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["ranking"],
        "additionalProperties": false
    })
}

fn prompt(queries: &[String], candidates: &[Candidate<'_>]) -> String {
    let mut out = String::from("Search:\n");
    for query in queries {
        let _ = writeln!(out, "- {query}");
    }
    out.push_str("\nPassages:\n");
    for (n, candidate) in candidates.iter().enumerate() {
        let page = candidate
            .page
            .map(|page| format!(", page {page}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "\n<passage id=\"P{}\" file=\"{}{page}\">\n{}\n</passage>",
            n + 1,
            candidate.file,
            compact(candidate.text)
        );
    }
    out
}

/// The passage on as few lines as keep its section path and paragraphs, cut short.
fn compact(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
        if out.len() >= PASSAGE_CHARS {
            break;
        }
    }
    if out.len() > PASSAGE_CHARS {
        let mut end = PASSAGE_CHARS;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// Grades by passage: the grade over the top grade, less a little for each
/// place down the model's list, so its order breaks ties within a grade.
fn parse(text: &str, candidates: &[Candidate<'_>]) -> anyhow::Result<Grades> {
    let found: Value = serde_json::from_str(crate::vision::strip_fence(text))
        .context("the reranker did not answer in JSON")?;
    let ranking = found["ranking"]
        .as_array()
        .context("the reranker gave no ranking")?;
    let mut grades = Grades::new();
    #[allow(clippy::cast_precision_loss)]
    let places = ranking.len().max(1) as f32;
    for (place, row) in ranking.iter().enumerate() {
        let (Some(id), Some(grade)) = (row["id"].as_str(), row["grade"].as_u64()) else {
            bail!("the reranker gave a row without an id and a grade");
        };
        // An id it made up costs that row, not the ranking.
        let Some(candidate) = id
            .trim()
            .trim_matches(['[', ']'])
            .trim_start_matches(['P', 'p'])
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| candidates.get(n))
        else {
            tracing::debug!(id, "the reranker named no passage given");
            continue;
        };
        if grade == 0 || grades.contains_key(&candidate.id) {
            continue;
        }
        #[allow(clippy::cast_precision_loss)]
        let score = (grade.min(TOP_GRADE) as f32 - 0.5 * place as f32 / places) / TOP_GRADE as f32;
        grades.insert(candidate.id, score.max(0.0));
    }
    Ok(grades)
}

fn cache_key(queries: &[String], candidates: &[Candidate<'_>]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    queries.hash(&mut hasher);
    for candidate in candidates {
        candidate.id.hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates() -> Vec<Candidate<'static>> {
        vec![
            Candidate {
                id: 10,
                file: "a.pdf",
                page: Some(1),
                text: "§ 1 Limits\nA limit is   what\n\nf approaches.",
            },
            Candidate {
                id: 20,
                file: "b.pdf",
                page: None,
                text: "Index",
            },
        ]
    }

    #[test]
    fn the_key_on_hand_picks_the_reranker() {
        assert_eq!(
            Choice::choose(None, true, true, false).unwrap(),
            Some(Choice::Anthropic)
        );
        assert_eq!(
            Choice::choose(None, true, true, true).unwrap(),
            Some(Choice::Qwen)
        );
        assert_eq!(
            Choice::choose(None, false, true, false).unwrap(),
            Some(Choice::DeepSeek)
        );
        assert_eq!(Choice::choose(None, false, false, false).unwrap(), None);
        assert_eq!(Choice::choose(Some("off"), true, true, true).unwrap(), None);
        assert_eq!(
            Choice::choose(Some("anthropic"), true, false, true).unwrap(),
            Some(Choice::Anthropic)
        );
        assert!(Choice::choose(Some("anthropic"), false, true, true).is_err());
        assert!(Choice::choose(Some("deepseek"), true, false, true).is_err());
        assert!(Choice::choose(Some("qwen"), true, true, false).is_err());
        assert!(Choice::choose(Some("cohere"), true, true, true).is_err());
    }

    #[test]
    fn the_prompt_numbers_passages_with_their_file_and_page() {
        let prompt = prompt(&["what is a limit".into()], &candidates());
        assert!(prompt.contains("- what is a limit\n"));
        assert!(prompt.contains(
            "<passage id=\"P1\" file=\"a.pdf, page 1\">\n§ 1 Limits\nA limit is what\nf approaches.\n</passage>"
        ));
        assert!(prompt.contains("<passage id=\"P2\" file=\"b.pdf\">\nIndex\n</passage>"));
    }

    #[test]
    fn grades_follow_the_grade_then_the_models_order() {
        let grades = parse(
            r#"{"ranking":[{"id":"P2","grade":3},{"id":"P1","grade":3}]}"#,
            &candidates(),
        )
        .unwrap();
        assert!(grades[&20] > grades[&10]);
        assert!(grades[&10] > 2.0 / 3.0);
        let grades = parse(
            r#"{"ranking":[{"id":"P1","grade":1},{"id":"P2","grade":0}]}"#,
            &candidates(),
        )
        .unwrap();
        assert_eq!(grades.len(), 1);
        let grades = parse(
            r#"{"ranking":[{"id":"P9","grade":3},{"id":"P1","grade":2}]}"#,
            &candidates(),
        )
        .unwrap();
        assert_eq!(grades.keys().collect::<Vec<_>>(), [&10]);
        assert!(parse(r#"{"ranking":[{"id":3,"grade":2}]}"#, &candidates()).is_err());
        assert!(parse("the first one", &candidates()).is_err());
        let fenced = "```json\n{\"ranking\":[{\"id\":\"[1]\",\"grade\":3}]}\n```";
        assert_eq!(
            parse(fenced, &candidates())
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            [&10]
        );
    }

    #[test]
    fn a_long_passage_is_cut_on_a_character() {
        let text = "ж".repeat(PASSAGE_CHARS);
        let cut = compact(&text);
        assert!(cut.ends_with('…'));
        assert!(cut.len() <= PASSAGE_CHARS + '…'.len_utf8());
    }
}

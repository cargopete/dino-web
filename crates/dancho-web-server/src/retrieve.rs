//! Hybrid search over one project's passages.
//!
//! Keyword lists (a phrase, a proximity query, AND, then OR) and a vector list
//! are fused with reciprocal rank, then the top of that list is reranked: by
//! Claude (`crate::rerank`) or by Qwen's reranker, as `DANCHO_WEB_RERANK` says.
//! Vectors come from Alibaba's `qwen3.7-text-embedding` on the Qwen key:
//! Bulgarian is one of its languages, so a question and a passage need not
//! share a word. At $0.07 per million tokens a 1.5-million-character book
//! costs a few cents to embed. Reranking uses `qwen3-rerank` at $0.10 per
//! million tokens, a fraction of a cent per search. Without the Qwen key,
//! Google's `gemini-embedding-001` on the Gemini key embeds instead, with no
//! reranker. With neither key, the keyword lists still run.

use std::collections::HashMap;
#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use rust_stemmers::Algorithm;
use rust_stemmers::Stemmer;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;

/// What a passage is embedded with on the Qwen key, unless `DANCHO_WEB_EMBED_MODEL` says otherwise.
pub const DEFAULT_MODEL: &str = "qwen3.7-text-embedding";
/// The recommended size: enough for cross-language retrieval, small to store.
pub const DEFAULT_DIMS: usize = 1024;
/// Dimensions either embedding model on the Qwen key can return.
pub const ALLOWED_DIMS: &[usize] = &[64, 128, 256, 512, 768, 1024, 1536, 2048, 2560];
pub const GEMINI_MODEL: &str = "gemini-embedding-001";
pub const GEMINI_DIMS: usize = 768;
const GEMINI_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

const RERANK_MODEL: &str = "qwen3-rerank";
const EMBED_PATH: &str = "services/embeddings/text-embedding/text-embedding";
const RERANK_PATH: &str = "services/rerank/text-rerank/text-rerank";
/// Both Qwen models accept at least this many texts per request.
const QWEN_BATCH: usize = 10;
const GEMINI_BATCH: usize = 100;
/// Between Gemini requests while embedding, to stay under the per-minute quota.
const GEMINI_PACE: Duration = Duration::from_millis(700);
/// Gemini puts unrelated text near 0.55 and an answer near 0.75; its cosines
/// are rescaled from this baseline so one floor and one score fit both models.
const GEMINI_BASELINE: f32 = 0.5;
const ATTEMPTS_DOCUMENT: u32 = 6;
const ATTEMPTS_QUERY: u32 = 2;
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const LEXICAL_LIMIT: i64 = 40;
const VECTOR_LIMIT: usize = 40;
const RERANK_POOL: usize = 24;
/// How many passages a search returns.
pub const MAX_HITS: usize = 8;
const RRF_K: f32 = 60.0;
const NEAR_TOKENS: usize = 15;
/// Below this cosine a passage is not a vector hit. Unrelated 1024-d vectors
/// sit near zero; a real match, including across languages, sits well above.
const MIN_COSINE: f32 = 0.12;
const KEEP_RATIO: f32 = 0.55;
const MIN_SCORE: f32 = 0.2;
/// While another file has a passage worth keeping, one file takes at most
/// this many of the `MAX_HITS` slots.
const MAX_PER_FILE: usize = 6;
/// A reranked passage's score is mostly its grade.
const GRADE_WEIGHT: f32 = 0.85;
/// The least a passage the model graded 2 of 3, holding part of the answer, gets.
const WORTHY_GRADE: f32 = 0.5;

const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "from",
    "that",
    "this",
    "what",
    "which",
    "when",
    "where",
    "who",
    "how",
    "why",
    "are",
    "was",
    "were",
    "did",
    "does",
    "not",
    "but",
    "you",
    "your",
    "have",
    "has",
    "had",
    "been",
    "into",
    "over",
    "than",
    "then",
    "about",
    "какво",
    "какви",
    "какъв",
    "каква",
    "кога",
    "къде",
    "кой",
    "коя",
    "кое",
    "кои",
    "това",
    "тази",
    "този",
    "тези",
    "как",
    "защо",
    "има",
    "след",
    "при",
    "със",
    "във",
    "които",
    "който",
    "която",
    "което",
];

/// Whether the text is a passage being stored or the question being asked.
/// The model embeds the two differently, which is what retrieval wants.
#[derive(Clone, Copy)]
pub enum Kind {
    Document,
    Query,
}

/// Which service embeds project passages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Qwen,
    Gemini,
}

impl Backend {
    /// `setting` is `DANCHO_WEB_EMBED`: `qwen`, `gemini` or `off`. Unset, Qwen
    /// wins when its key is there, then Gemini, then nothing.
    pub fn choose(setting: Option<&str>, qwen: bool, gemini: bool) -> anyhow::Result<Option<Self>> {
        match setting.map(|s| s.trim().to_lowercase()).as_deref() {
            None | Some("") => Ok(if qwen {
                Some(Self::Qwen)
            } else if gemini {
                Some(Self::Gemini)
            } else {
                None
            }),
            Some("off") => Ok(None),
            Some("qwen") if qwen => Ok(Some(Self::Qwen)),
            Some("qwen") => bail!("DANCHO_WEB_EMBED=qwen needs QWEN_API_KEY"),
            Some("gemini") if gemini => Ok(Some(Self::Gemini)),
            Some("gemini") => bail!("DANCHO_WEB_EMBED=gemini needs GEMINI_API_KEY"),
            Some(other) => bail!("DANCHO_WEB_EMBED={other} is not qwen, gemini or off"),
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Qwen => DEFAULT_MODEL,
            Self::Gemini => GEMINI_MODEL,
        }
    }

    pub fn default_dims(self) -> usize {
        match self {
            Self::Qwen => DEFAULT_DIMS,
            Self::Gemini => GEMINI_DIMS,
        }
    }

    pub fn allows_dims(self, dims: usize) -> bool {
        match self {
            Self::Qwen => ALLOWED_DIMS.contains(&dims),
            Self::Gemini => (128..=3072).contains(&dims),
        }
    }
}

#[cfg(test)]
type ScriptFn = Arc<dyn Fn(&str) -> Vec<f32> + Send + Sync>;

enum Transport {
    Http(Http),
    #[cfg(test)]
    Script(ScriptFn),
}

struct Http {
    client: reqwest::Client,
    key: String,
    service: Service,
    backoff: Duration,
}

enum Service {
    Qwen {
        embed_url: String,
        rerank_url: String,
    },
    Gemini {
        url: String,
    },
}

/// Embeds passages and, when it is the Qwen client, reranks a shortlist.
pub struct Embeddings {
    model: String,
    dims: usize,
    batch: usize,
    pace: Duration,
    baseline: f32,
    /// Off when another reranker, or none, was chosen.
    rerank: bool,
    transport: Transport,
}

/// What a search runs with.
#[derive(Clone, Copy, Default)]
pub struct Search<'a> {
    pub embeddings: Option<&'a Embeddings>,
    pub reranker: Option<&'a crate::rerank::Reranker>,
    /// The reply the search is for, which keeps its grades and their cost.
    pub reply: Option<&'a crate::rerank::Reply>,
}

impl<'a> From<Option<&'a Embeddings>> for Search<'a> {
    fn from(embeddings: Option<&'a Embeddings>) -> Self {
        Self {
            embeddings,
            ..Self::default()
        }
    }
}

/// What `search_project` was asked for.
pub struct Ask {
    pub queries: Vec<String>,
    pub file: Option<String>,
    pub page: Option<i64>,
    pub page_to: Option<i64>,
    /// Only passages whose section path names this, such as "4.3" or a chapter title.
    pub section: Option<String>,
}

/// One passage after fusion and reranking, best first.
#[derive(Debug)]
pub struct Hit {
    pub rowid: i64,
    pub score: f32,
}

struct Term {
    raw: String,
    stem: String,
    prefix: bool,
}

struct Scope {
    project: String,
    file_id: Option<String>,
    page: Option<i64>,
    page_to: Option<i64>,
    section: Option<String>,
}

/// One keyword ranking and one vector ranking per query, so neither side
/// outvotes the other in the fusion.
struct Lists {
    lexical: Vec<Vec<i64>>,
    vector: Vec<Vec<i64>>,
    cosine: HashMap<i64, f32>,
}

impl Embeddings {
    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    /// What `project_vectors.model` holds for this embedder. The size is part
    /// of it, so a vector is only ever compared with one of its own kind.
    pub fn key(&self) -> String {
        format!("{}@{}", self.model, self.dims)
    }

    pub fn reranks(&self) -> bool {
        self.rerank
            && matches!(
                &self.transport,
                Transport::Http(Http {
                    service: Service::Qwen { .. },
                    ..
                })
            )
    }

    #[must_use]
    pub fn without_rerank(mut self) -> Self {
        self.rerank = false;
        self
    }

    /// `None` when no backend was chosen: search stays keyword-only.
    pub fn from_config(
        backend: Option<Backend>,
        qwen_key: Option<String>,
        gemini_key: Option<String>,
        api_base: &str,
        model: &str,
        dims: usize,
    ) -> Option<Self> {
        match backend? {
            Backend::Qwen => qwen_key.map(|key| Self::qwen(key, api_base, model, dims)),
            Backend::Gemini => {
                gemini_key.map(|key| Self::gemini(key, GEMINI_API_BASE, model, dims))
            }
        }
    }

    pub(crate) fn qwen(key: String, api_base: &str, model: &str, dims: usize) -> Self {
        let service = Service::Qwen {
            embed_url: service_url(api_base, EMBED_PATH),
            rerank_url: service_url(api_base, RERANK_PATH),
        };
        Self::http(model, dims, key, service)
    }

    pub(crate) fn gemini(key: String, api_base: &str, model: &str, dims: usize) -> Self {
        let base = api_base.trim_end_matches('/');
        let service = Service::Gemini {
            url: format!("{base}/models/{model}:batchEmbedContents"),
        };
        Self {
            batch: GEMINI_BATCH,
            pace: GEMINI_PACE,
            baseline: GEMINI_BASELINE,
            ..Self::http(model, dims, key, service)
        }
    }

    fn http(model: &str, dims: usize, key: String, service: Service) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            model: model.to_owned(),
            dims,
            batch: QWEN_BATCH,
            pace: Duration::ZERO,
            baseline: 0.0,
            rerank: true,
            transport: Transport::Http(Http {
                client,
                key,
                service,
                backoff: Duration::from_millis(500),
            }),
        }
    }

    /// A stand-in embedder for tests. It does not rerank.
    #[cfg(test)]
    pub(crate) fn scripted(
        dims: usize,
        f: impl Fn(&str) -> Vec<f32> + Send + Sync + 'static,
    ) -> Self {
        Self::scripted_as("script", dims, f)
    }

    #[cfg(test)]
    pub(crate) fn scripted_as(
        model: &str,
        dims: usize,
        f: impl Fn(&str) -> Vec<f32> + Send + Sync + 'static,
    ) -> Self {
        Self {
            model: model.into(),
            dims,
            batch: QWEN_BATCH,
            pace: Duration::ZERO,
            baseline: 0.0,
            rerank: true,
            transport: Transport::Script(Arc::new(f)),
        }
    }

    #[cfg(test)]
    fn with_baseline(mut self, baseline: f32) -> Self {
        self.baseline = baseline;
        self
    }

    #[cfg(test)]
    fn without_pause(mut self) -> Self {
        self.pace = Duration::ZERO;
        if let Transport::Http(http) = &mut self.transport {
            http.backoff = Duration::from_millis(5);
        }
        self
    }

    /// The cosine on a scale where unrelated text sits near zero.
    fn calibrated(&self, cosine: f32) -> f32 {
        (cosine - self.baseline) / (1.0 - self.baseline)
    }

    async fn embed(&self, texts: &[String], kind: Kind) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(self.batch) {
            let vectors = match &self.transport {
                Transport::Http(http) => http.embed(chunk, kind, &self.model, self.dims).await?,
                #[cfg(test)]
                Transport::Script(f) => chunk.iter().map(|text| normalize(f(text))).collect(),
            };
            if vectors.len() != chunk.len() {
                bail!(
                    "the embedding model returned {} vectors for {} texts",
                    vectors.len(),
                    chunk.len()
                );
            }
            for vector in vectors {
                if vector.len() != self.dims {
                    bail!(
                        "an embedding has {} dimensions, not {}",
                        vector.len(),
                        self.dims
                    );
                }
                out.push(vector);
            }
        }
        Ok(out)
    }

    /// Scores aligned with `docs`, or `None` when this embedder has no reranker.
    async fn rerank(&self, query: &str, docs: &[String]) -> anyhow::Result<Option<Vec<f32>>> {
        if !self.rerank {
            return Ok(None);
        }
        match &self.transport {
            Transport::Http(http) => http.rerank(query, docs).await,
            #[cfg(test)]
            Transport::Script(_) => Ok(None),
        }
    }
}

impl Http {
    async fn embed(
        &self,
        texts: &[String],
        kind: Kind,
        model: &str,
        dims: usize,
    ) -> anyhow::Result<Vec<Vec<f32>>> {
        // A backfill can wait out a quota; a question being asked cannot.
        let attempts = match kind {
            Kind::Document => ATTEMPTS_DOCUMENT,
            Kind::Query => ATTEMPTS_QUERY,
        };
        match &self.service {
            Service::Qwen { embed_url, .. } => {
                let text_type = match kind {
                    Kind::Document => "document",
                    Kind::Query => "query",
                };
                let body = self
                    .post(
                        embed_url,
                        json!({
                            "model": model,
                            "input": { "texts": texts },
                            "parameters": { "dimension": dims, "text_type": text_type, "output_type": "dense" }
                        }),
                        attempts,
                    )
                    .await?;
                parse_embeddings(&body, texts.len(), dims)
            }
            Service::Gemini { url } => {
                let task = match kind {
                    Kind::Document => "RETRIEVAL_DOCUMENT",
                    Kind::Query => "RETRIEVAL_QUERY",
                };
                let requests: Vec<Value> = texts
                    .iter()
                    .map(|text| {
                        json!({
                            "model": format!("models/{model}"),
                            "content": { "parts": [{ "text": text }] },
                            "taskType": task,
                            "outputDimensionality": dims,
                        })
                    })
                    .collect();
                let body = self
                    .post(url, json!({ "requests": requests }), attempts)
                    .await?;
                parse_gemini(&body, texts.len(), dims)
            }
        }
    }

    async fn rerank(&self, query: &str, docs: &[String]) -> anyhow::Result<Option<Vec<f32>>> {
        let Service::Qwen { rerank_url, .. } = &self.service else {
            return Ok(None);
        };
        let body = self
            .post(
                rerank_url,
                json!({
                    "model": RERANK_MODEL,
                    "input": { "query": { "text": query }, "documents": docs },
                    "parameters": {
                        "top_n": docs.len(),
                        "return_documents": false,
                        "instruct": "Given a question about a textbook, rank the passages that answer it. The question and the passage may be in different languages."
                    }
                }),
                3,
            )
            .await?;
        parse_rerank(&body, docs.len()).map(Some)
    }

    async fn post(&self, url: &str, body: Value, attempts: u32) -> anyhow::Result<Value> {
        let mut last = String::new();
        let mut wait = Duration::ZERO;
        for attempt in 0..attempts {
            if attempt > 0 {
                tokio::time::sleep(wait).await;
            }
            wait = (self.backoff * 2_u32.pow(attempt.min(6))).min(MAX_BACKOFF);
            let request = self.client.post(url).json(&body);
            let request = match self.service {
                Service::Qwen { .. } => request.bearer_auth(&self.key),
                Service::Gemini { .. } => request.header("x-goog-api-key", &self.key),
            };
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    last = error.to_string();
                    continue;
                }
            };
            let status = response.status();
            if status.is_success() {
                return response
                    .json()
                    .await
                    .context("reading an embedding response");
            }
            let asked = retry_after(response.headers());
            let text = response.text().await.unwrap_or_default();
            last = format!("{status}: {}", brief(&text));
            if status.as_u16() == 429 {
                if let Some(asked) = asked.or_else(|| gemini_retry_delay(&text)) {
                    wait = wait.max(asked.min(MAX_BACKOFF));
                }
            } else if !status.is_server_error() {
                break;
            }
        }
        bail!("{last}");
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let seconds: u64 = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds))
}

/// Gemini's 429 names its wait in the body, as `"retryDelay": "37s"`.
fn gemini_retry_delay(body: &str) -> Option<Duration> {
    let body: Value = serde_json::from_str(body).ok()?;
    body["error"]["details"]
        .as_array()?
        .iter()
        .find_map(|detail| detail["retryDelay"].as_str())
        .and_then(|delay| delay.strip_suffix('s'))
        .and_then(|seconds| seconds.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(Duration::from_secs_f64)
}

/// Passages of `file` that this model has not embedded yet. Vectors from any
/// other model or size are dropped first.
pub async fn index_file(
    pool: &SqlitePool,
    embeddings: &Embeddings,
    project: &str,
    file: &str,
) -> anyhow::Result<usize> {
    let key = embeddings.key();
    sqlx::query("DELETE FROM project_vectors WHERE project_id = ? AND file_id = ? AND model <> ?")
        .bind(project)
        .bind(file)
        .bind(&key)
        .execute(pool)
        .await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT p.rowid, p.text FROM project_passages p \
         WHERE p.project_id = ? AND p.file_id = ? AND NOT EXISTS ( \
           SELECT 1 FROM project_vectors v WHERE v.passage_rowid = p.rowid AND v.model = ?)",
    )
    .bind(project)
    .bind(file)
    .bind(&key)
    .fetch_all(pool)
    .await?;
    let mut stored = 0;
    for (n, chunk) in rows.chunks(embeddings.batch).enumerate() {
        if n > 0 {
            tokio::time::sleep(embeddings.pace).await;
        }
        let texts: Vec<String> = chunk.iter().map(|(_, text)| text.clone()).collect();
        let vectors = embeddings.embed(&texts, Kind::Document).await?;
        for ((rowid, _), vector) in chunk.iter().zip(vectors) {
            sqlx::query(
                "INSERT OR REPLACE INTO project_vectors \
                 (passage_rowid, project_id, file_id, model, embedding) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(rowid)
            .bind(project)
            .bind(file)
            .bind(&key)
            .bind(encode(&vector))
            .execute(pool)
            .await?;
            stored += 1;
        }
    }
    Ok(stored)
}

/// Embeds every passage still missing this model's vector: files added before
/// embeddings existed, or under another model. Run once at startup; it does
/// not block serving. A file that fails stays on the keyword index.
pub async fn index_pending(pool: &SqlitePool, embeddings: &Embeddings) -> anyhow::Result<usize> {
    let files: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT p.project_id, p.file_id FROM project_passages p \
         JOIN project_files pf ON pf.project_id = p.project_id AND pf.file_id = p.file_id \
         WHERE pf.status = 'ready' AND NOT EXISTS ( \
           SELECT 1 FROM project_vectors v WHERE v.passage_rowid = p.rowid AND v.model = ?)",
    )
    .bind(embeddings.key())
    .fetch_all(pool)
    .await?;
    let mut stored = 0;
    for (n, (project, file)) in files.into_iter().enumerate() {
        if n > 0 {
            tokio::time::sleep(embeddings.pace).await;
        }
        match index_file(pool, embeddings, &project, &file).await {
            Ok(count) => stored += count,
            Err(error) => {
                tracing::warn!(%project, %file, "a project file was not embedded: {error:#}");
            }
        }
    }
    Ok(stored)
}

/// The best passages for `ask`, best first.
pub async fn rank(
    pool: &SqlitePool,
    search: Search<'_>,
    project: &str,
    ask: &Ask,
) -> anyhow::Result<Vec<Hit>> {
    let queries = cleaned(&ask.queries);
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    let scope = scope(pool, project, ask).await?;
    let lists = candidates(pool, search.embeddings, &scope, &queries).await?;
    let fused = fuse(lists.lexical.iter().chain(&lists.vector));
    let mut order = ranked(&fused);
    order.truncate(if search.reranker.is_some() {
        crate::rerank::POOL
    } else {
        RERANK_POOL
    });
    // A passage that shares no word with the query can only come from the
    // vector side; its best few always reach the final scoring.
    for id in lists
        .vector
        .iter()
        .flat_map(|list| list.iter().take(MAX_HITS))
    {
        if !order.contains(id) {
            order.push(*id);
        }
    }
    if order.is_empty() {
        return Ok(Vec::new());
    }
    finish(pool, search, &queries, &order, &fused, &lists.cosine).await
}

/// `query` plus up to two further wordings, in order, without duplicates.
#[must_use]
pub fn queries_from(arguments: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(query) = arguments.get("query").and_then(Value::as_str) {
        push_query(&mut out, query);
    }
    if let Some(list) = arguments.get("queries").and_then(Value::as_array) {
        for item in list {
            if let Some(query) = item.as_str() {
                push_query(&mut out, query);
            }
        }
    }
    out
}

fn push_query(out: &mut Vec<String>, query: &str) {
    let query = query.trim();
    if query.is_empty() || out.len() >= 3 || out.iter().any(|have| same_words(have, query)) {
        return;
    }
    out.push(query.to_owned());
}

fn same_words(left: &str, right: &str) -> bool {
    left.chars()
        .flat_map(char::to_lowercase)
        .eq(right.chars().flat_map(char::to_lowercase))
}

async fn scope(pool: &SqlitePool, project: &str, ask: &Ask) -> anyhow::Result<Scope> {
    let file_id = match ask
        .file
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(name) => Some(find_file(pool, project, name).await?),
        None => None,
    };
    let (mut page, mut page_to) = (ask.page, ask.page_to);
    // Page numbers are the ones printed in the book; a page filter without a
    // file cannot say whose numbering it means.
    if let Some(file) = &file_id {
        for end in [&mut page, &mut page_to] {
            if let Some(printed) = *end {
                *end = Some(crate::projects::page_at(pool, project, file, printed).await?);
            }
        }
    }
    let (page, page_to) = match (page, page_to) {
        (Some(from), Some(to)) if to < from => (Some(to), Some(from)),
        (Some(page), None) => (Some(page), Some(page)),
        other => other,
    };
    Ok(Scope {
        project: project.to_owned(),
        file_id,
        page,
        page_to,
        section: ask
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

async fn find_file(pool: &SqlitePool, project: &str, name: &str) -> anyhow::Result<String> {
    let files: Vec<(String, String)> = sqlx::query_as(
        "SELECT file_id, name FROM project_files WHERE project_id = ? AND enabled = 1 \
         ORDER BY added_at, name",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let wanted = name.to_lowercase();
    let found = files
        .iter()
        .find(|(_, file)| file.to_lowercase() == wanted)
        .or_else(|| {
            files
                .iter()
                .find(|(_, file)| file.to_lowercase().contains(&wanted))
        });
    found.map(|(id, _)| id.clone()).with_context(|| {
        let names: Vec<&str> = files.iter().map(|(_, file)| file.as_str()).collect();
        format!(
            "there is no file \"{name}\"; the project holds: {}",
            names.join(", ")
        )
    })
}

async fn candidates(
    pool: &SqlitePool,
    embeddings: Option<&Embeddings>,
    scope: &Scope,
    queries: &[String],
) -> anyhow::Result<Lists> {
    let mut lexical = Vec::new();
    for query in queries {
        let mut variants = Vec::new();
        for matching in lexical_queries(query) {
            match lexical_ids(pool, scope, &matching).await {
                Ok(ids) if !ids.is_empty() => variants.push(ids),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, %matching, "a keyword query failed"),
            }
        }
        if !variants.is_empty() {
            lexical.push(ranked(&fuse(&variants)));
        }
    }
    let (vector, cosine) = match embeddings {
        Some(embeddings) => vectors(pool, embeddings, scope, queries).await?,
        None => (Vec::new(), HashMap::new()),
    };
    Ok(Lists {
        lexical,
        vector,
        cosine,
    })
}

async fn lexical_ids(pool: &SqlitePool, scope: &Scope, matching: &str) -> anyhow::Result<Vec<i64>> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT project_passages.rowid FROM project_passages \
         JOIN project_files pf ON pf.project_id = project_passages.project_id \
           AND pf.file_id = project_passages.file_id \
         WHERE project_passages MATCH ? AND project_passages.project_id = ? \
           AND pf.status = 'ready' AND pf.enabled = 1 \
           AND (? IS NULL OR project_passages.file_id = ?) \
           AND (? IS NULL OR project_passages.page >= ?) \
           AND (? IS NULL OR project_passages.page <= ?) \
           AND (? IS NULL OR (instr(project_passages.text, '§ ') BETWEEN 1 AND 7 \
             AND instr(substr(project_passages.text, instr(project_passages.text, '§ '), \
               instr(substr(project_passages.text, instr(project_passages.text, '§ ')) || char(10), \
               char(10))), ?) > 0)) \
         ORDER BY rank LIMIT ?",
    )
    .bind(matching)
    .bind(&scope.project)
    .bind(&scope.file_id)
    .bind(&scope.file_id)
    .bind(scope.page)
    .bind(scope.page)
    .bind(scope.page_to)
    .bind(scope.page_to)
    .bind(&scope.section)
    .bind(&scope.section)
    .bind(LEXICAL_LIMIT)
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().map(|(id,)| id).collect())
}

async fn vectors(
    pool: &SqlitePool,
    embeddings: &Embeddings,
    scope: &Scope,
    queries: &[String],
) -> anyhow::Result<(Vec<Vec<i64>>, HashMap<i64, f32>)> {
    let query_vectors = match embeddings.embed(queries, Kind::Query).await {
        Ok(vectors) => vectors,
        Err(error) => {
            tracing::warn!(%error, "project search has no query embedding");
            return Ok((Vec::new(), HashMap::new()));
        }
    };
    let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT v.passage_rowid, v.embedding FROM project_vectors v \
         JOIN project_passages p ON p.rowid = v.passage_rowid \
         JOIN project_files pf ON pf.project_id = v.project_id AND pf.file_id = v.file_id \
         WHERE v.project_id = ? AND v.model = ? AND pf.status = 'ready' AND pf.enabled = 1 \
           AND (? IS NULL OR v.file_id = ?) \
           AND (? IS NULL OR p.page >= ?) \
           AND (? IS NULL OR p.page <= ?) \
           AND (? IS NULL OR (instr(p.text, '§ ') BETWEEN 1 AND 7 \
             AND instr(substr(p.text, instr(p.text, '§ '), \
               instr(substr(p.text, instr(p.text, '§ ')) || char(10), char(10))), ?) > 0))",
    )
    .bind(&scope.project)
    .bind(embeddings.key())
    .bind(&scope.file_id)
    .bind(&scope.file_id)
    .bind(scope.page)
    .bind(scope.page)
    .bind(scope.page_to)
    .bind(scope.page_to)
    .fetch_all(pool)
    .await?;
    let mut scored = vec![Vec::new(); query_vectors.len()];
    for (id, blob) in rows {
        let Some(vector) = decode(&blob) else {
            continue;
        };
        if vector.len() != embeddings.dims() {
            continue;
        }
        for (list, query) in scored.iter_mut().zip(&query_vectors) {
            let cosine = embeddings.calibrated(dot(query, &vector));
            if cosine >= MIN_COSINE {
                list.push((id, cosine));
            }
        }
    }
    let mut best: HashMap<i64, f32> = HashMap::new();
    let mut lists = Vec::new();
    for mut list in scored {
        list.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        list.truncate(VECTOR_LIMIT);
        for &(id, cosine) in &list {
            let have = best.entry(id).or_insert(cosine);
            *have = have.max(cosine);
        }
        if !list.is_empty() {
            lists.push(list.into_iter().map(|(id, _)| id).collect());
        }
    }
    Ok((lists, best))
}

fn ranked(scores: &HashMap<i64, f32>) -> Vec<i64> {
    let mut order: Vec<i64> = scores.keys().copied().collect();
    order.sort_by(|a, b| scores[b].total_cmp(&scores[a]).then_with(|| a.cmp(b)));
    order
}

fn fuse<'a>(lists: impl IntoIterator<Item = &'a Vec<i64>>) -> HashMap<i64, f32> {
    let mut scores = HashMap::new();
    for list in lists {
        for (place, id) in list.iter().enumerate() {
            let rank = place + 1;
            #[allow(clippy::cast_precision_loss)]
            let add = 1.0 / (RRF_K + rank as f32);
            *scores.entry(*id).or_insert(0.0) += add;
        }
    }
    scores
}

async fn finish(
    pool: &SqlitePool,
    search: Search<'_>,
    queries: &[String],
    order: &[i64],
    fused: &HashMap<i64, f32>,
    cosine: &HashMap<i64, f32>,
) -> anyhow::Result<Vec<Hit>> {
    let passages = texts_of(pool, order).await?;
    let texts: HashMap<i64, String> = passages
        .iter()
        .map(|(id, row)| (*id, row.text.clone()))
        .collect();
    let best_rrf = order
        .iter()
        .filter_map(|id| fused.get(id).copied())
        .fold(0.0, f32::max);
    let term_sets: Vec<Vec<Term>> = queries.iter().map(|query| terms(query)).collect();
    let api = api_scores(search.embeddings, queries, order, &texts).await;
    let mut hits: Vec<(Hit, f32)> = order
        .iter()
        .filter_map(|id| {
            let text = texts.get(id)?;
            let rrf = if best_rrf > 0.0 {
                fused.get(id).copied().unwrap_or(0.0) / best_rrf
            } else {
                0.0
            };
            let semantic = api
                .get(id)
                .copied()
                .unwrap_or_else(|| cosine.get(id).copied().unwrap_or(0.0).max(0.0));
            let lexical = lexical_score(&term_sets, text);
            let hit = Hit {
                rowid: *id,
                score: 0.5 * semantic + 0.2 * lexical + 0.3 * rrf,
            };
            Some((hit, semantic))
        })
        .collect();
    hits.sort_by(|a, b| {
        b.0.score
            .total_cmp(&a.0.score)
            .then(a.0.rowid.cmp(&b.0.rowid))
    });
    let grades = match search.reranker {
        Some(reranker) => {
            let candidates: Vec<crate::rerank::Candidate> = hits
                .iter()
                .take(crate::rerank::POOL)
                .filter_map(|(hit, _)| {
                    let row = passages.get(&hit.rowid)?;
                    Some(crate::rerank::Candidate {
                        id: hit.rowid,
                        file: &row.name,
                        page: row.page,
                        text: &row.text,
                    })
                })
                .collect();
            reranker.grade(queries, &candidates, search.reply).await
        }
        None => None,
    };
    let best = hits.first().map_or(0.0, |(hit, _)| hit.score);
    let best_semantic = hits
        .iter()
        .map(|(_, semantic)| *semantic)
        .fold(0.0, f32::max);
    let floor = MIN_SCORE.max(KEEP_RATIO * best);
    // Keyword evidence exists only in the query's language, so a passage in
    // another language is kept on its semantic score alone.
    let kept = |hit: &Hit, semantic: f32| {
        hit.score >= floor || (best_semantic > 0.0 && semantic >= KEEP_RATIO * best_semantic)
    };
    let file_of = |hit: &Hit| passages.get(&hit.rowid).map(|row| row.file_id.as_str());
    let Some(grades) = grades else {
        hits.retain(|(hit, semantic)| kept(hit, *semantic));
        return Ok(diverse(
            hits.into_iter().map(|(hit, _)| hit).collect(),
            file_of,
            |_| true,
        ));
    };
    let worthy = |hit: &Hit| grades.get(&hit.rowid).is_some_and(|g| *g >= WORTHY_GRADE);
    Ok(diverse(graded(hits, &grades, kept), file_of, worthy))
}

/// What the model graded, by grade; then what the fused order kept, below
/// every graded passage, to fill spare places.
fn graded(
    hits: Vec<(Hit, f32)>,
    grades: &crate::rerank::Grades,
    kept: impl Fn(&Hit, f32) -> bool,
) -> Vec<Hit> {
    let (mut out, mut rest) = (Vec::new(), Vec::new());
    for (mut hit, semantic) in hits {
        if let Some(grade) = grades.get(&hit.rowid) {
            hit.score = GRADE_WEIGHT * grade + (1.0 - GRADE_WEIGHT) * hit.score;
            out.push(hit);
        } else if kept(&hit, semantic) {
            rest.push(hit);
        }
    }
    let lowest = out.iter().map(|hit| hit.score).fold(1.0, f32::min);
    for hit in &mut rest {
        hit.score = hit.score.clamp(0.0, 1.0) * lowest * 0.99;
    }
    out.extend(rest);
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rowid.cmp(&b.rowid)));
    out
}

/// The best `MAX_HITS`, with no file holding more than `MAX_PER_FILE` while
/// another file has a `worthy` passage waiting. Only such a passage displaces
/// one: a weak one from another file pushed out answers of the first (#273).
fn diverse<'a>(
    mut hits: Vec<Hit>,
    file_of: impl Fn(&Hit) -> Option<&'a str>,
    worthy: impl Fn(&Hit) -> bool,
) -> Vec<Hit> {
    let waiting = hits.split_off(MAX_HITS.min(hits.len()));
    let mut chosen = hits;
    for hit in waiting.into_iter().filter(|hit| worthy(hit)) {
        let mut taken: HashMap<Option<&str>, usize> = HashMap::new();
        for chosen in &chosen {
            *taken.entry(file_of(chosen)).or_default() += 1;
        }
        let own = file_of(&hit);
        let Some(crowded) = taken
            .into_iter()
            .find(|(file, count)| *count > MAX_PER_FILE && *file != own)
            .map(|(file, _)| file)
        else {
            continue;
        };
        if let Some(last) = chosen.iter().rposition(|c| file_of(c) == crowded) {
            chosen.remove(last);
            chosen.push(hit);
        }
    }
    chosen.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rowid.cmp(&b.rowid)));
    chosen
}

struct Row {
    file_id: String,
    name: String,
    page: Option<i64>,
    text: String,
}

/// Each passage's file, page and text.
async fn texts_of(pool: &SqlitePool, ids: &[i64]) -> anyhow::Result<HashMap<i64, Row>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(i64, String, String, Option<i64>, String)> = sqlx::query_as(
        "SELECT p.rowid, p.file_id, pf.name, p.page, p.text FROM project_passages p \
         JOIN project_files pf ON pf.project_id = p.project_id AND pf.file_id = p.file_id \
         WHERE p.rowid IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, file_id, name, page, text)| {
            let row = Row {
                file_id,
                name,
                page,
                text,
            };
            (id, row)
        })
        .collect())
}

async fn api_scores(
    embeddings: Option<&Embeddings>,
    queries: &[String],
    order: &[i64],
    texts: &HashMap<i64, String>,
) -> HashMap<i64, f32> {
    let Some(embeddings) = embeddings else {
        return HashMap::new();
    };
    let docs: Vec<String> = order
        .iter()
        .filter_map(|id| texts.get(id).cloned())
        .collect();
    if docs.len() != order.len() {
        return HashMap::new();
    }
    let query = queries.join("\n");
    let scores = match embeddings.rerank(&query, &docs).await {
        Ok(Some(scores)) => scores,
        Ok(None) => return HashMap::new(),
        Err(error) => {
            tracing::warn!(%error, "project search skipped the reranker");
            return HashMap::new();
        }
    };
    let scores = scale(&scores);
    order.iter().copied().zip(scores).collect()
}

fn scale(scores: &[f32]) -> Vec<f32> {
    let max = scores.iter().copied().fold(0.0, f32::max);
    if max <= 1.0 {
        return scores.to_vec();
    }
    scores.iter().map(|score| score / max).collect()
}

fn lexical_queries(query: &str) -> Vec<String> {
    let terms = terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let atoms: Vec<String> = terms.iter().map(fts_atom).collect();
    let mut queries = Vec::new();
    if atoms.len() >= 2 {
        if atoms.len() <= 6 {
            let phrase = terms
                .iter()
                .map(|term| term.raw.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            queries.push(format!("\"{phrase}\""));
        }
        queries.push(format!("NEAR({}, {NEAR_TOKENS})", atoms.join(" ")));
        queries.push(atoms.join(" "));
    }
    queries.push(atoms.join(" OR "));
    queries
}

fn terms(query: &str) -> Vec<Term> {
    let mut out = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let len = word.chars().count();
        let number = !word.is_empty() && word.chars().all(|c| c.is_ascii_digit());
        if (len < 3 && !number) || STOPWORDS.contains(&word.as_str()) {
            continue;
        }
        let term = term_for(&word, len, number);
        if out.iter().any(|have: &Term| have.stem == term.stem) {
            continue;
        }
        out.push(term);
        if out.len() == 12 {
            break;
        }
    }
    out
}

/// Every content word of `text` as the stem search matches it by, uncapped.
pub(crate) fn stems(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let len = word.chars().count();
        let number = !word.is_empty() && word.chars().all(|c| c.is_ascii_digit());
        if (len < 3 && !number) || STOPWORDS.contains(&word.as_str()) {
            continue;
        }
        let stem = term_for(&word, len, number).stem;
        if !out.contains(&stem) {
            out.push(stem);
        }
    }
    out
}

fn term_for(word: &str, len: usize, number: bool) -> Term {
    if number {
        return Term {
            raw: word.to_owned(),
            stem: word.to_owned(),
            prefix: len > 1,
        };
    }
    if word.chars().all(|c| c.is_ascii_alphabetic()) && len >= 4 {
        return Term {
            raw: word.to_owned(),
            stem: english_stem(word),
            prefix: true,
        };
    }
    if len >= 5 {
        let stem: String = word.chars().take((len - 2).max(4)).collect();
        return Term {
            raw: word.to_owned(),
            stem,
            prefix: true,
        };
    }
    Term {
        raw: word.to_owned(),
        stem: word.to_owned(),
        prefix: len >= 4,
    }
}

fn english_stem(word: &str) -> String {
    let snowball = Stemmer::create(Algorithm::English);
    let cut = snowball.stem(word);
    if word.starts_with(cut.as_ref()) && cut.chars().count() >= 3 {
        cut.into_owned()
    } else {
        simple_suffix(word)
    }
}

fn simple_suffix(word: &str) -> String {
    let stripped = word
        .strip_suffix("ing")
        .or_else(|| word.strip_suffix("ed"))
        .or_else(|| word.strip_suffix("es"))
        .or_else(|| {
            (!word.ends_with("ss"))
                .then(|| word.strip_suffix('s'))
                .flatten()
        })
        .filter(|rest| rest.chars().count() >= 3);
    let Some(stripped) = stripped else {
        return word.to_owned();
    };
    let mut chars: Vec<char> = stripped.chars().collect();
    let n = chars.len();
    if n >= 3 && chars[n - 1] == chars[n - 2] && chars[n - 1].is_ascii_alphabetic() {
        chars.pop();
    }
    chars.into_iter().collect()
}

fn fts_atom(term: &Term) -> String {
    let stem = term.stem.replace('"', "\"\"");
    if term.prefix {
        format!("\"{stem}\"*")
    } else {
        format!("\"{stem}\"")
    }
}

#[allow(clippy::cast_precision_loss)]
fn lexical_score(term_sets: &[Vec<Term>], passage: &str) -> f32 {
    let words = words(passage);
    let mut best = 0.0_f32;
    for set in term_sets {
        if set.is_empty() {
            continue;
        }
        let hits = set
            .iter()
            .filter(|term| word_has(&words, &term.stem))
            .count();
        let coverage = hits as f32 / set.len() as f32;
        let proximity = if hits >= 2 && close(&words, set) {
            1.0
        } else {
            0.0
        };
        best = best.max(0.75 * coverage + 0.25 * proximity);
    }
    best
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn word_has(words: &[String], stem: &str) -> bool {
    words.iter().any(|word| word.starts_with(stem))
}

fn close(words: &[String], terms: &[Term]) -> bool {
    let places: Vec<Vec<usize>> = terms
        .iter()
        .map(|term| {
            words
                .iter()
                .enumerate()
                .filter_map(|(place, word)| word.starts_with(&term.stem).then_some(place))
                .collect()
        })
        .collect();
    for (i, left) in places.iter().enumerate() {
        for right in places.iter().skip(i + 1) {
            for a in left {
                for b in right {
                    if a.abs_diff(*b) <= 8 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn cleaned(queries: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for query in queries {
        push_query(&mut out, query);
    }
    out
}

fn service_url(api_base: &str, path: &str) -> String {
    let base = api_base.trim_end_matches('/');
    let origin = base.find("://").map_or(base, |scheme| {
        base[scheme + 3..]
            .find('/')
            .map_or(base, |end| &base[..scheme + 3 + end])
    });
    format!("{origin}/api/v1/{path}")
}

fn encode(vector: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        out.extend(value.to_le_bytes());
    }
    out
}

fn decode(blob: &[u8]) -> Option<Vec<f32>> {
    let (chunks, rest) = blob.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    Some(chunks.iter().copied().map(f32::from_le_bytes).collect())
}

fn normalize(mut vector: Vec<f32>) -> Vec<f32> {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut vector {
            *value /= norm;
        }
    }
    vector
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

fn brief(text: &str) -> &str {
    let mut end = 300.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim()
}

fn parse_embeddings(body: &Value, count: usize, dims: usize) -> anyhow::Result<Vec<Vec<f32>>> {
    let rows = body["output"]["embeddings"]
        .as_array()
        .or_else(|| body["data"].as_array())
        .context("the embedding response has no vectors")?;
    let mut out = vec![None; count];
    for row in rows {
        let index = row["text_index"]
            .as_u64()
            .or_else(|| row["index"].as_u64())
            .unwrap_or(0);
        let index = usize::try_from(index).context("an embedding index")?;
        let values = row["embedding"]
            .as_array()
            .context("an embedding was not a list")?;
        if values.len() != dims {
            bail!("an embedding has {} dimensions, not {dims}", values.len());
        }
        let vector = normalize(values.iter().map(as_f32).collect());
        if index >= count {
            bail!("an embedding index {index} is past the {count} texts");
        }
        out[index] = Some(vector);
    }
    out.into_iter()
        .enumerate()
        .map(|(index, vector)| vector.with_context(|| format!("no embedding for text {index}")))
        .collect()
}

fn parse_gemini(body: &Value, count: usize, dims: usize) -> anyhow::Result<Vec<Vec<f32>>> {
    let rows = body["embeddings"]
        .as_array()
        .context("the embedding response has no vectors")?;
    if rows.len() != count {
        bail!(
            "the embedding model returned {} vectors for {count} texts",
            rows.len()
        );
    }
    rows.iter()
        .map(|row| {
            let values = row["values"]
                .as_array()
                .context("an embedding was not a list")?;
            if values.len() != dims {
                bail!("an embedding has {} dimensions, not {dims}", values.len());
            }
            Ok(normalize(values.iter().map(as_f32).collect()))
        })
        .collect()
}

fn parse_rerank(body: &Value, count: usize) -> anyhow::Result<Vec<f32>> {
    let rows = body["output"]["results"]
        .as_array()
        .context("the rerank response has no results")?;
    let mut scores = vec![0.0; count];
    for row in rows {
        let index = usize::try_from(row["index"].as_u64().context("a rerank index")?)
            .context("a rerank index")?;
        if index >= count {
            bail!("a rerank index {index} is past the {count} passages");
        }
        scores[index] = as_f32(&row["relevance_score"]);
    }
    Ok(scores)
}

#[allow(clippy::cast_possible_truncation)]
fn as_f32(value: &Value) -> f32 {
    value.as_f64().unwrap_or(0.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_keep_a_bulgarian_stem_and_an_english_one() {
        assert_eq!(
            lexical_queries("Какво пише в договора за наема?"),
            [
                "\"пише договора наема\"",
                "NEAR(\"пише\"* \"догово\"* \"наем\"*, 15)",
                "\"пише\"* \"догово\"* \"наем\"*",
                "\"пише\"* OR \"догово\"* OR \"наем\"*",
            ]
        );
        assert_eq!(
            lexical_queries("rent in 2025, the 5 rooms"),
            [
                "\"rent 2025 5 rooms\"",
                "NEAR(\"rent\"* \"2025\"* \"5\" \"room\"*, 15)",
                "\"rent\"* \"2025\"* \"5\" \"room\"*",
                "\"rent\"* OR \"2025\"* OR \"5\" OR \"room\"*",
            ]
        );
        assert_eq!(lexical_queries("contract"), ["\"contract\"*"]);
        assert_eq!(
            lexical_queries("\"; DROP TABLE x --"),
            [
                "\"drop table\"",
                "NEAR(\"drop\"* \"tabl\"*, 15)",
                "\"drop\"* \"tabl\"*",
                "\"drop\"* OR \"tabl\"*",
            ]
        );
        assert!(lexical_queries("а и в").is_empty());
        assert!(
            lexical_queries("contrary contrast")
                .iter()
                .all(|q| !q.contains("contra\""))
        );
    }

    #[test]
    fn three_wordings_are_kept_and_the_rest_dropped() {
        let args = json!({
            "query": " Защо падна ",
            "queries": ["защо падна", "why it fell", "collapse", "a fourth"]
        });
        assert_eq!(
            queries_from(&args),
            ["Защо падна", "why it fell", "collapse"]
        );
        assert!(queries_from(&json!({})).is_empty());
    }

    #[test]
    fn embedding_urls_follow_the_api_host() {
        assert_eq!(
            service_url(
                "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
                EMBED_PATH
            ),
            "https://dashscope-intl.aliyuncs.com/api/v1/services/embeddings/text-embedding/text-embedding"
        );
        assert_eq!(
            service_url("http://127.0.0.1:9/compatible-mode/v1/", RERANK_PATH),
            "http://127.0.0.1:9/api/v1/services/rerank/text-rerank/text-rerank"
        );
    }

    #[test]
    fn vectors_round_trip_and_a_unit_vector_has_cosine_one() {
        let vector = normalize(vec![3.0, 4.0]);
        let back = decode(&encode(&vector)).unwrap();
        assert!((dot(&vector, &back) - 1.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn qwen_embed_and_rerank_speak_dashscope() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let app = axum::Router::new()
            .route(
                "/api/v1/services/embeddings/text-embedding/text-embedding",
                axum::routing::post({
                    let seen = seen.clone();
                    move |axum::Json(body): axum::Json<Value>| {
                        let seen = seen.clone();
                        async move {
                            assert_eq!(body["model"], "qwen3.7-text-embedding");
                            assert_eq!(body["parameters"]["dimension"], 4);
                            assert_eq!(body["parameters"]["output_type"], "dense");
                            seen.lock().unwrap().push(body.clone());
                            let n = body["input"]["texts"].as_array().unwrap().len();
                            let embeddings: Vec<_> = (0..n)
                                .map(|i| json!({ "text_index": i, "embedding": [1.0, 0.0, 0.0, 0.0] }))
                                .collect();
                            axum::Json(json!({ "output": { "embeddings": embeddings }, "usage": { "total_tokens": 3 } }))
                        }
                    }
                }),
            )
            .route(
                "/api/v1/services/rerank/text-rerank/text-rerank",
                axum::routing::post({
                    let seen = seen.clone();
                    move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                        let seen = seen.clone();
                        async move {
                            assert_eq!(headers["authorization"], "Bearer test-key");
                            assert_eq!(body["model"], "qwen3-rerank");
                            assert_eq!(body["input"]["query"]["text"], "why it fell");
                            seen.lock().unwrap().push(body);
                            axum::Json(json!({
                                "output": { "results": [
                                    { "index": 1, "relevance_score": 0.91 },
                                    { "index": 0, "relevance_score": 0.2 }
                                ] }
                            }))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let embeddings = Embeddings::qwen(
            "test-key".into(),
            &format!("http://{addr}/compatible-mode/v1"),
            DEFAULT_MODEL,
            4,
        );
        let vectors = embeddings
            .embed(&["hello".into()], Kind::Document)
            .await
            .unwrap();
        assert_eq!(vectors.len(), 1);
        assert!((dot(&vectors[0], &vectors[0]) - 1.0).abs() < 1e-5);
        embeddings
            .embed(&["why".into()], Kind::Query)
            .await
            .unwrap();
        let scores = embeddings
            .rerank("why it fell", &["no".into(), "yes".into()])
            .await
            .unwrap()
            .unwrap();
        assert!((scores[1] - 0.91).abs() < 1e-6, "{scores:?}");
        let posted = seen.lock().unwrap().clone();
        assert_eq!(posted[0]["parameters"]["text_type"], "document");
        assert_eq!(posted[1]["parameters"]["text_type"], "query");
        assert_eq!(posted[2]["input"]["documents"][1], "yes");
    }

    #[test]
    fn qwen_comes_first_then_gemini_then_nothing() {
        use Backend::{Gemini, Qwen};
        assert_eq!(Backend::choose(None, true, true).unwrap(), Some(Qwen));
        assert_eq!(Backend::choose(None, false, true).unwrap(), Some(Gemini));
        assert_eq!(Backend::choose(Some(""), true, false).unwrap(), Some(Qwen));
        assert_eq!(Backend::choose(None, false, false).unwrap(), None);
        assert_eq!(
            Backend::choose(Some("Gemini"), true, true).unwrap(),
            Some(Gemini)
        );
        assert_eq!(
            Backend::choose(Some("qwen"), true, true).unwrap(),
            Some(Qwen)
        );
        assert_eq!(Backend::choose(Some("off"), true, true).unwrap(), None);
        assert!(Backend::choose(Some("gemini"), true, false).is_err());
        assert!(Backend::choose(Some("qwen"), false, true).is_err());
        assert!(Backend::choose(Some("openai"), true, true).is_err());
        assert!(Gemini.allows_dims(GEMINI_DIMS) && !Gemini.allows_dims(64));
        assert!(Qwen.allows_dims(DEFAULT_DIMS) && !Qwen.allows_dims(700));
        let none = Embeddings::from_config(None, Some("q".into()), Some("g".into()), "", "m", 4);
        assert!(none.is_none());
        let gemini = Embeddings::from_config(
            Some(Gemini),
            None,
            Some("g".into()),
            "",
            GEMINI_MODEL,
            GEMINI_DIMS,
        )
        .unwrap();
        assert_eq!(gemini.key(), "gemini-embedding-001@768");
        assert!(!gemini.reranks());
    }

    #[test]
    fn a_gemini_quota_error_names_its_wait() {
        let body = r#"{"error":{"code":429,"details":[{"@type":"type.googleapis.com/google.rpc.QuotaFailure"},{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"37s"}]}}"#;
        assert_eq!(gemini_retry_delay(body), Some(Duration::from_secs(37)));
        assert_eq!(gemini_retry_delay("{}"), None);
    }

    /// A Gemini stand-in: refuses the first call with a 429, then answers
    /// with vectors that are deliberately not unit length.
    async fn fake_gemini(seen: Arc<std::sync::Mutex<Vec<Value>>>) -> String {
        use axum::response::IntoResponse as _;
        let app = axum::Router::new().fallback(axum::routing::post(
            move |uri: axum::http::Uri,
                  headers: axum::http::HeaderMap,
                  axum::Json(body): axum::Json<Value>| {
                let seen = seen.clone();
                async move {
                    assert_eq!(
                        uri.path(),
                        "/v1beta/models/gemini-embedding-001:batchEmbedContents"
                    );
                    assert_eq!(headers["x-goog-api-key"], "gemini-key");
                    let first = {
                        let mut seen = seen.lock().unwrap();
                        seen.push(body.clone());
                        seen.len() == 1
                    };
                    if first {
                        let error = json!({ "error": { "code": 429, "details": [{ "retryDelay": "0.01s" }] } });
                        return (axum::http::StatusCode::TOO_MANY_REQUESTS, axum::Json(error))
                            .into_response();
                    }
                    let embeddings: Vec<Value> = body["requests"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|request| {
                            let text = request["content"]["parts"][0]["text"].as_str().unwrap();
                            let values: Vec<f32> = concept(text)[..4].iter().map(|v| 3.0 * v + 0.4).collect();
                            json!({ "values": values })
                        })
                        .collect();
                    axum::Json(json!({ "embeddings": embeddings })).into_response()
                }
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/v1beta")
    }

    #[tokio::test]
    async fn gemini_embeds_in_hundreds_retries_a_429_and_does_not_rerank() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let base = fake_gemini(seen.clone()).await;
        let embeddings =
            Embeddings::gemini("gemini-key".into(), &base, GEMINI_MODEL, 4).without_pause();
        let pool = project().await;
        file(&pool, "hist", "history.pdf").await;
        passage(
            &pool,
            "hist",
            "The Western Roman Empire collapsed after a long decline.",
            1,
        )
        .await;
        for page in 2..=150 {
            passage(&pool, "hist", "The sea at night was calm.", page).await;
        }
        assert_eq!(
            index_file(&pool, &embeddings, "p", "hist").await.unwrap(),
            150
        );
        {
            let posted = seen.lock().unwrap();
            let sizes: Vec<usize> = posted
                .iter()
                .map(|body| body["requests"].as_array().unwrap().len())
                .collect();
            assert_eq!(
                sizes,
                [100, 100, 50],
                "the 429 is retried with the same batch"
            );
            let request = &posted[1]["requests"][0];
            assert_eq!(request["model"], "models/gemini-embedding-001");
            assert_eq!(request["taskType"], "RETRIEVAL_DOCUMENT");
            assert_eq!(request["outputDimensionality"], 4);
        }
        let stored: Vec<u8> = sqlx::query_scalar("SELECT embedding FROM project_vectors LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        let stored = decode(&stored).unwrap();
        assert!((dot(&stored, &stored) - 1.0).abs() < 1e-5);

        let found = texts_of_hits(
            &pool,
            Some(&embeddings),
            &Ask {
                queries: vec!["Защо се разпадна империята?".into()],
                file: None,
                page: None,
                page_to: None,
                section: None,
            },
        )
        .await;
        assert!(
            found.first().is_some_and(|text| text.contains("collapsed")),
            "{found:?}"
        );
        let posted = seen.lock().unwrap();
        let query = posted.last().unwrap();
        assert_eq!(query["requests"][0]["taskType"], "RETRIEVAL_QUERY");
        assert_eq!(
            posted.len(),
            4,
            "a search embeds the question and nothing more"
        );
    }

    #[tokio::test]
    async fn vectors_of_another_model_or_size_are_never_mixed() {
        let pool = project().await;
        file(&pool, "hist", "history.pdf").await;
        passage(&pool, "hist", "The Roman Empire collapsed.", 1).await;
        passage(&pool, "hist", "Grain came from Egypt.", 2).await;
        let models = |pool: SqlitePool| async move {
            sqlx::query_scalar::<_, String>("SELECT DISTINCT model FROM project_vectors")
                .fetch_all(&pool)
                .await
                .unwrap()
        };

        let old = Embeddings::scripted_as("old", 8, concept);
        assert_eq!(index_pending(&pool, &old).await.unwrap(), 2);
        assert_eq!(models(pool.clone()).await, ["old@8"]);

        // Same name, other size: an `old@8` vector would score as garbage.
        let resized = Embeddings::scripted_as("old", 4, |text| concept(text)[..4].to_vec());
        let ask = Ask {
            queries: vec!["Защо се разпадна империята?".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let before = rank(&pool, Some(&resized).into(), "p", &ask).await.unwrap();
        assert!(before.is_empty(), "{before:?}");
        assert_eq!(index_pending(&pool, &resized).await.unwrap(), 2);
        assert_eq!(models(pool.clone()).await, ["old@4"]);
        assert_eq!(index_pending(&pool, &resized).await.unwrap(), 0);

        let other = Embeddings::scripted_as("new", 4, |text| concept(text)[..4].to_vec());
        assert_eq!(index_pending(&pool, &other).await.unwrap(), 2);
        assert_eq!(models(pool.clone()).await, ["new@4"]);
        let found = rank(&pool, Some(&other).into(), "p", &ask).await.unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
    }

    fn concept(text: &str) -> Vec<f32> {
        let text = text.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
        let mut vector = vec![0.0; 8];
        if has(&["импери", "empire", "roman"]) {
            vector[0] = 1.0;
        }
        if has(&[
            "разпад",
            "падна",
            "fall",
            "collapse",
            "disintegrat",
            "decline",
        ]) {
            vector[1] = 1.0;
        }
        if has(&["депозит", "deposit"]) {
            vector[2] = 1.0;
        }
        if has(&["договор", "contract", "clause"]) {
            vector[3] = 1.0;
        }
        if has(&["търгов", "trade", "grain", "egypt"]) {
            vector[4] = 1.0;
        }
        vector
    }

    async fn project() -> SqlitePool {
        let path =
            std::env::temp_dir().join(format!("dancho-retrieve-{}.sqlite", crate::db::new_id()));
        let pool = crate::db::open(&path.to_string_lossy()).await.unwrap();
        sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ('p', 'local', 'History')")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    async fn file(pool: &SqlitePool, id: &str, name: &str) {
        sqlx::query(
            "INSERT INTO files (id, user_id, kind, media_type, bytes) VALUES (?, 'local', 'upload', 'text/plain', 1)",
        )
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO project_files (project_id, file_id, name, text) VALUES ('p', ?, ?, '')",
        )
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn passage(pool: &SqlitePool, file: &str, text: &str, page: i64) {
        let mut conn = pool.acquire().await.unwrap();
        sqlx::query(
            "INSERT INTO project_passages (text, project_id, file_id, page) VALUES (?, 'p', ?, ?)",
        )
        .bind(text)
        .bind(file)
        .bind(page)
        .execute(&mut *conn)
        .await
        .unwrap();
    }

    async fn texts_of_hits(
        pool: &SqlitePool,
        embeddings: Option<&Embeddings>,
        ask: &Ask,
    ) -> Vec<String> {
        let hits = rank(pool, embeddings.into(), "p", ask).await.unwrap();
        let mut out = Vec::new();
        for hit in hits {
            assert!((0.0..=1.0).contains(&hit.score), "{}", hit.score);
            let text: String =
                sqlx::query_scalar("SELECT text FROM project_passages WHERE rowid = ?")
                    .bind(hit.rowid)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            out.push(text);
        }
        out
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn a_bulgarian_question_finds_the_english_passage() {
        let pool = project().await;
        file(&pool, "hist", "history.pdf").await;
        file(&pool, "other", "notes.pdf").await;
        let target = "The Western Roman Empire collapsed after a long decline, and its disintegration left the former provinces without a central government.";
        passage(&pool, "hist", target, 4).await;
        passage(
            &pool,
            "hist",
            "The empire's trade routes carried grain from Egypt to the capital each year.",
            5,
        )
        .await;
        passage(
            &pool,
            "hist",
            "Boil the beans until they fall apart on the stove.",
            6,
        )
        .await;
        passage(
            &pool,
            "hist",
            "The contract binds both parties to the rental.",
            7,
        )
        .await;
        passage(
            &pool,
            "hist",
            "A contrary reading would contrast the two clauses and nothing else.",
            7,
        )
        .await;
        passage(&pool, "other", "Наемателят плаща депозит от 1000 евро.", 2).await;
        passage(
            &pool,
            "hist",
            "Photosynthesis stores energy in the leaves of the plant.",
            8,
        )
        .await;
        passage(
            &pool,
            "hist",
            "The quadratic formula solves an equation of degree two.",
            9,
        )
        .await;
        passage(
            &pool,
            "hist",
            "The Sofia timetable lists a tram every ten minutes.",
            10,
        )
        .await;
        passage(
            &pool,
            "hist",
            "The sea at night was calm and the moon was high.",
            11,
        )
        .await;

        let bulgarian = Ask {
            queries: vec!["Защо се разпадна империята?".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let scope = Scope {
            project: "p".into(),
            file_id: None,
            page: None,
            page_to: None,
            section: None,
        };
        for query in [
            "Why did the empire fall?",
            "Какво пише в договора за наема?",
        ] {
            for matching in lexical_queries(query) {
                lexical_ids(&pool, &scope, &matching)
                    .await
                    .unwrap_or_else(|error| panic!("{matching} is not a legal query: {error}"));
            }
        }

        let keyword = texts_of_hits(&pool, None, &bulgarian).await;
        assert!(
            keyword.iter().all(|text| !text.contains("collapsed")),
            "keywords share nothing with the English passage: {keyword:?}"
        );

        let embeddings = Embeddings::scripted(8, concept);
        let stored = index_file(&pool, &embeddings, "p", "hist").await.unwrap();
        assert!(stored >= 8, "{stored}");
        assert_eq!(
            index_file(&pool, &embeddings, "p", "hist").await.unwrap(),
            0,
            "a second pass embeds nothing new"
        );
        index_file(&pool, &embeddings, "p", "other").await.unwrap();

        let found = texts_of_hits(&pool, Some(&embeddings), &bulgarian).await;
        assert!(found.len() <= MAX_HITS, "{found:?}");
        let place = found
            .iter()
            .position(|text| text.contains("collapsed"))
            .unwrap_or_else(|| panic!("{found:?}"));
        assert!(place < 5, "the English passage is at {place}: {found:?}");
        assert_eq!(place, 0, "{found:?}");

        let paraphrase = Ask {
            queries: vec!["Why did the empire fall?".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, Some(&embeddings), &paraphrase).await;
        let collapse = found
            .iter()
            .position(|text| text.contains("collapsed"))
            .unwrap();
        let trade = found.iter().position(|text| text.contains("grain"));
        let cooking = found.iter().position(|text| text.contains("beans"));
        assert_eq!(collapse, 0, "{found:?}");
        assert!(trade.is_none_or(|place| place > collapse), "{found:?}");
        assert!(cooking.is_none_or(|place| place > collapse), "{found:?}");

        let both = Ask {
            queries: vec![
                "Защо се разпадна империята?".into(),
                "why the roman empire collapsed".into(),
            ],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, None, &both).await;
        assert!(
            found.first().is_some_and(|text| text.contains("collapsed")),
            "{found:?}"
        );

        let contract = Ask {
            queries: vec!["contract".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, None, &contract).await;
        assert!(
            found.iter().any(|text| text.contains("binds both")),
            "{found:?}"
        );
        assert!(
            found.iter().all(|text| !text.contains("contrary")),
            "{found:?}"
        );

        let deposit = Ask {
            queries: vec!["rental deposit 2024".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        passage(
            &pool,
            "hist",
            "The rental deposit for 2024 is one thousand euro.",
            12,
        )
        .await;
        passage(&pool, "hist", "A deposit box sits in the hall.", 13).await;
        passage(&pool, "hist", "Rental cars in 2024 were cheap.", 14).await;
        let found = texts_of_hits(&pool, None, &deposit).await;
        assert!(
            found
                .first()
                .is_some_and(|text| text.contains("one thousand")),
            "{found:?}"
        );

        let wrong_file = Ask {
            queries: vec!["Защо се разпадна империята?".into()],
            file: Some("notes".into()),
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, Some(&embeddings), &wrong_file).await;
        assert!(
            found.iter().all(|text| !text.contains("collapsed")),
            "{found:?}"
        );

        let wrong_page = Ask {
            queries: vec!["Защо се разпадна империята?".into()],
            file: Some("history.pdf".into()),
            page: Some(9),
            page_to: Some(11),
            section: None,
        };
        let found = texts_of_hits(&pool, Some(&embeddings), &wrong_page).await;
        assert!(
            found.iter().all(|text| !text.contains("collapsed")),
            "{found:?}"
        );
        let missing = rank(
            &pool,
            Search::default(),
            "p",
            &Ask {
                queries: vec!["empire".into()],
                file: Some("no such file".into()),
                page: None,
                page_to: None,
                section: None,
            },
        )
        .await;
        let message = missing.unwrap_err().to_string();
        assert!(message.contains("no file"), "{message}");

        let vectors: i64 =
            sqlx::query_scalar("SELECT count(*) FROM project_vectors WHERE file_id = 'hist'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(vectors > 0);
        sqlx::query("DELETE FROM project_files WHERE project_id = 'p' AND file_id = 'hist'")
            .execute(&pool)
            .await
            .unwrap();
        let vectors: i64 =
            sqlx::query_scalar("SELECT count(*) FROM project_vectors WHERE file_id = 'hist'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(vectors, 0);
    }

    /// Gemini-like vectors: a shared language dimension puts every Bulgarian
    /// passage nearer a Bulgarian query than the English page that answers it.
    fn calculus(text: &str) -> Vec<f32> {
        let text = text.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
        let mut vector = vec![0.0; 8];
        if has(&["производн", "derivative"]) {
            vector[0] = 1.0;
        }
        if has(&["тангенс", "tg x", "tan x"]) {
            vector[1] = 1.0;
        }
        if has(&["втора", "second"]) {
            vector[2] = 1.0;
        }
        if text.chars().any(|c| ('а'..='я').contains(&c)) {
            vector[3] = 1.0;
        }
        if has(&["integral", "area"]) {
            vector[4] = 1.0;
        }
        if has(&["series", "converge"]) {
            vector[5] = 1.0;
        }
        vector
    }

    #[tokio::test]
    async fn a_short_file_in_the_query_language_does_not_take_every_slot() {
        let pool = project().await;
        file(&pool, "book", "CalculusVolume1.pdf").await;
        file(&pool, "article", "proizvodna.pdf").await;
        for page in 1..=30 {
            let text = match page % 3 {
                0 => format!("Example {page}: the integral gives the area under the curve."),
                1 => format!("Exercise {page}: decide whether the series converges."),
                _ => format!("Example {page}: the derivative of a polynomial, term by term."),
            };
            passage(&pool, "book", &text, 200 + page).await;
        }
        passage(
            &pool,
            "book",
            "Theorem 3.9: the derivative of tan x is sec^2 x.",
            289,
        )
        .await;
        passage(
            &pool,
            "book",
            "The second derivative is the derivative of the derivative.",
            249,
        )
        .await;
        for part in 1..=11 {
            passage(
                &pool,
                "article",
                &format!("Производна, част {part}: производната на функция в точка и означенията."),
                1 + part / 4,
            )
            .await;
        }
        passage(
            &pool,
            "article",
            "Производна на тангенс: (tg x)' = 1/cos² x, втора производна и още.",
            2,
        )
        .await;
        let embeddings = Embeddings::scripted(8, calculus).with_baseline(0.5);
        index_file(&pool, &embeddings, "p", "book").await.unwrap();
        index_file(&pool, &embeddings, "p", "article")
            .await
            .unwrap();

        for (query, wanted) in [
            ("производна на тангенс", "Theorem 3.9"),
            ("втора производна", "second derivative"),
        ] {
            let ask = Ask {
                queries: vec![query.into()],
                file: None,
                page: None,
                page_to: None,
                section: None,
            };
            let found = texts_of_hits(&pool, Some(&embeddings), &ask).await;
            assert_eq!(found.len(), MAX_HITS, "{query}: {found:?}");
            assert!(
                found.iter().any(|text| text.contains(wanted)),
                "{query}: {found:?}"
            );
            assert!(
                found.iter().any(|text| text.contains("Производна")),
                "{query}: {found:?}"
            );
        }

        let english = Ask {
            queries: vec!["derivative of tan x".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, Some(&embeddings), &english).await;
        assert!(
            found
                .first()
                .is_some_and(|text| text.contains("Theorem 3.9")),
            "{found:?}"
        );

        let elsewhere = Ask {
            queries: vec!["area under the curve".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        let found = texts_of_hits(&pool, Some(&embeddings), &elsewhere).await;
        assert_eq!(found.len(), MAX_HITS, "{found:?}");
        assert!(
            found.iter().all(|text| text.contains("area")),
            "a file with nothing on the question takes no slot: {found:?}"
        );
    }

    /// The real embedder and reranker on a question in one language about a
    /// passage in the other, and on a paraphrase. Run with `QWEN_API_KEY` set:
    /// `cargo test live_search -- --ignored`.
    #[tokio::test]
    #[ignore = "calls the Qwen embedding and rerank APIs"]
    async fn live_search_crosses_languages_and_paraphrase() {
        let key = std::env::var("QWEN_API_KEY").expect("QWEN_API_KEY");
        let base = std::env::var("DANCHO_WEB_API_BASE")
            .unwrap_or_else(|_| "https://dashscope-intl.aliyuncs.com/compatible-mode/v1".into());
        live_search(&Embeddings::qwen(key, &base, DEFAULT_MODEL, DEFAULT_DIMS)).await;
    }

    /// The same with Gemini embeddings and no reranker. Run with `GEMINI_API_KEY`
    /// set: `cargo test live_gemini -- --ignored`.
    #[tokio::test]
    #[ignore = "calls the Gemini embedding API"]
    async fn live_gemini_search_crosses_languages_and_paraphrase() {
        let key = std::env::var("GEMINI_API_KEY").expect("GEMINI_API_KEY");
        let embeddings = Embeddings::gemini(key, GEMINI_API_BASE, GEMINI_MODEL, GEMINI_DIMS);
        assert!(!embeddings.reranks());
        live_search(&embeddings).await;
    }

    async fn live_search(embeddings: &Embeddings) {
        let pool = project().await;
        file(&pool, "en", "history.pdf").await;
        file(&pool, "bg", "договор.pdf").await;
        let english = [
            "The Western Roman Empire collapsed after a long decline, and its disintegration left the former provinces without a central government.",
            "The empire's trade routes carried grain from Egypt to the capital each year.",
            "Photosynthesis stores the energy of sunlight in the leaves of the plant.",
            "The quadratic formula solves any equation of degree two.",
            "Mitochondria release energy from glucose during cellular respiration.",
            "The printing press spread books and literacy across Europe after 1450.",
        ];
        for (page, text) in (1..).zip(english) {
            passage(&pool, "en", text, page).await;
        }
        let bulgarian = [
            "Наемателят плаща депозит от 1000 евро, който се връща при напускане на жилището.",
            "Договорът се сключва за срок от една година и може да бъде продължен.",
            "Наемът се заплаща до пето число на всеки месец по банков път.",
            "Наемодателят поема ремонта на покрива и на водопроводната инсталация.",
        ];
        for (page, text) in (1..).zip(bulgarian) {
            passage(&pool, "bg", text, page).await;
        }
        index_file(&pool, embeddings, "p", "en").await.unwrap();
        index_file(&pool, embeddings, "p", "bg").await.unwrap();
        let ask = |query: &str| Ask {
            queries: vec![query.into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        };
        for (query, wanted) in [
            ("Защо се разпадна империята?", "collapsed"),
            (
                "Как растенията складират енергия от слънцето?",
                "Photosynthesis",
            ),
            (
                "How much is the security deposit and is it refunded?",
                "депозит",
            ),
            ("Who fixes a leaking roof?", "покрива"),
            ("Why did Rome fall apart?", "collapsed"),
        ] {
            let found = texts_of_hits(&pool, Some(embeddings), &ask(query)).await;
            let place = found.iter().position(|text| text.contains(wanted));
            assert!(
                place.is_some_and(|place| place < 3),
                "{query}: {place:?} in {found:?}"
            );
        }
    }

    /// The id the prompt gave the passage holding `needle`, as JSON.
    fn id_of(prompt: &str, needle: &str) -> Option<String> {
        prompt.split("<passage id=\"").skip(1).find_map(|chunk| {
            let (id, rest) = chunk.split_once('"')?;
            let body = rest.split("</passage>").next()?;
            body.contains(needle).then(|| format!("\"{id}\""))
        })
    }

    async fn limits() -> SqlitePool {
        let pool = project().await;
        file(&pool, "book", "calculus.pdf").await;
        passage(
            &pool,
            "book",
            "Index: limit, limit of a sum, limit laws, limit at infinity",
            900,
        )
        .await;
        passage(
            &pool,
            "book",
            "Exercises on the limit: find each limit. Limit 1, limit 2.",
            80,
        )
        .await;
        passage(
            &pool,
            "book",
            "Definition. We say f(x) tends to L as x approaches a when f(x) can be made \
             as close to L as we like; L is then the limit, written lim f(x) = L.",
            50,
        )
        .await;
        pool
    }

    fn limit_ask() -> Ask {
        Ask {
            queries: vec!["limit".into()],
            file: None,
            page: None,
            page_to: None,
            section: None,
        }
    }

    async fn reranked(
        pool: &SqlitePool,
        reranker: &crate::rerank::Reranker,
        reply: &crate::rerank::Reply,
    ) -> Vec<String> {
        let search = Search {
            embeddings: None,
            reranker: Some(reranker),
            reply: Some(reply),
        };
        let hits = rank(pool, search, "p", &limit_ask()).await.unwrap();
        let mut out = Vec::new();
        for hit in hits {
            assert!((0.0..=1.0).contains(&hit.score), "{}", hit.score);
            let text: String =
                sqlx::query_scalar("SELECT text FROM project_passages WHERE rowid = ?")
                    .bind(hit.rowid)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            out.push(text);
        }
        out
    }

    #[tokio::test]
    async fn the_reranker_puts_the_answer_first_and_grades_a_repeat_once() {
        let pool = limits().await;
        let fused = texts_of_hits(&pool, None, &limit_ask()).await;
        assert!(!fused[0].starts_with("Definition"), "{fused:?}");

        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = calls.clone();
        let reranker = crate::rerank::Reranker::scripted(Duration::ZERO, move |prompt| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(
                prompt.contains("file=\"calculus.pdf, page 50\""),
                "{prompt}"
            );
            let answer = id_of(prompt, "Definition").unwrap();
            let exercises = id_of(prompt, "Exercises").unwrap();
            Ok(format!(
                r#"{{"ranking":[{{"id":{answer},"grade":3}},{{"id":{exercises},"grade":1}}]}}"#
            ))
        });
        let reply = crate::rerank::Reply::default();
        let found = reranked(&pool, &reranker, &reply).await;
        assert!(found[0].starts_with("Definition"), "{found:?}");
        assert!(found[1].starts_with("Exercises"), "{found:?}");
        assert_eq!(found.len(), 3, "the index fills a spare place: {found:?}");

        let again = reranked(&pool, &reranker, &reply).await;
        assert_eq!(again, found);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let log = reply.take();
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(log[0].passages, 3);
        assert!(log[0].failed.is_none());
        assert!(
            log[0]
                .note("haiku")
                .starts_with("rerank on haiku: 3 passages in ")
        );
    }

    #[tokio::test]
    async fn only_a_passage_the_reranker_rates_takes_a_crowded_files_place() {
        let pool = project().await;
        file(&pool, "book", "calculus.pdf").await;
        file(&pool, "notes", "notes.pdf").await;
        for n in 1..=9 {
            passage(&pool, "book", &format!("limit example {n}"), n).await;
        }
        passage(&pool, "notes", "limit, mentioned in passing", 1).await;
        let grading = |notes: u64| {
            move |prompt: &str| {
                let mut rows: Vec<String> = (1..=9)
                    .map(|n| {
                        let id = id_of(prompt, &format!("example {n}")).unwrap();
                        format!(r#"{{"id":{id},"grade":3}}"#)
                    })
                    .collect();
                let id = id_of(prompt, "in passing").unwrap();
                rows.push(format!(r#"{{"id":{id},"grade":{notes}}}"#));
                Ok(format!(r#"{{"ranking":[{}]}}"#, rows.join(",")))
            }
        };
        for (grade, notes_kept) in [(1, false), (3, true)] {
            let reranker = crate::rerank::Reranker::scripted(Duration::ZERO, grading(grade));
            let found = reranked(&pool, &reranker, &crate::rerank::Reply::default()).await;
            assert_eq!(found.len(), MAX_HITS);
            assert_eq!(
                found.iter().any(|text| text.contains("in passing")),
                notes_kept,
                "grade {grade}: {found:?}"
            );
            let book = found.iter().filter(|t| t.contains("example")).count();
            assert_eq!(
                book,
                if notes_kept {
                    MAX_PER_FILE + 1
                } else {
                    MAX_HITS
                }
            );
        }
    }

    #[tokio::test]
    async fn a_slow_or_garbled_reranker_leaves_the_fused_order() {
        let pool = limits().await;
        let fused = texts_of_hits(&pool, None, &limit_ask()).await;
        let answer_first = |prompt: &str| {
            let answer = id_of(prompt, "Definition").unwrap();
            Ok(format!(r#"{{"ranking":[{{"id":{answer},"grade":3}}]}}"#))
        };

        let slow = crate::rerank::Reranker::scripted(Duration::from_millis(500), answer_first)
            .with_timeout(Duration::from_millis(20));
        let reply = crate::rerank::Reply::default();
        assert_eq!(reranked(&pool, &slow, &reply).await, fused);
        let log = reply.take();
        assert_eq!(log[0].failed.as_deref(), Some("timed out"));
        assert!(log[0].took < Duration::from_millis(400), "{log:?}");

        let garbled = crate::rerank::Reranker::scripted(Duration::ZERO, |_| {
            Ok("The definition is the best one.".into())
        });
        let reply = crate::rerank::Reply::default();
        assert_eq!(reranked(&pool, &garbled, &reply).await, fused);
        assert!(reply.take()[0].failed.as_deref().unwrap().contains("JSON"));

        let failing =
            crate::rerank::Reranker::scripted(Duration::ZERO, |_| anyhow::bail!("overloaded"));
        let reply = crate::rerank::Reply::default();
        assert_eq!(reranked(&pool, &failing, &reply).await, fused);
        // A failed grading is not kept, so the next search asks again.
        assert_eq!(reranked(&pool, &failing, &reply).await, fused);
        assert_eq!(reply.take().len(), 2);
    }
}

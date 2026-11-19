//! Hybrid search over one project's passages.
//!
//! Keyword lists (a phrase, a proximity query, AND, then OR) and a vector list
//! are fused with reciprocal rank, then the top of that list is reranked.
//! Vectors come from Alibaba's `qwen3.7-text-embedding` on the Qwen key:
//! Bulgarian is one of its languages, so a question and a passage need not
//! share a word. At $0.07 per million tokens a 1.5-million-character book
//! costs a few cents to embed. Reranking uses `qwen3-rerank` at $0.10 per
//! million tokens, a fraction of a cent per search. With no key, the keyword
//! lists still run.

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

/// What a passage is embedded with, unless `DANCHO_WEB_EMBED_MODEL` says otherwise.
pub const DEFAULT_MODEL: &str = "qwen3.7-text-embedding";
/// The recommended size: enough for cross-language retrieval, small to store.
pub const DEFAULT_DIMS: usize = 1024;
/// Dimensions either embedding model on this key can return.
pub const ALLOWED_DIMS: &[usize] = &[64, 128, 256, 512, 768, 1024, 1536, 2048, 2560];

const RERANK_MODEL: &str = "qwen3-rerank";
const EMBED_PATH: &str = "services/embeddings/text-embedding/text-embedding";
const RERANK_PATH: &str = "services/rerank/text-rerank/text-rerank";
/// Both models accept at least this many texts per request.
const BATCH: usize = 10;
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
    embed_url: String,
    rerank_url: String,
}

/// Embeds passages and, when it is the Qwen client, reranks a shortlist.
pub struct Embeddings {
    model: String,
    dims: usize,
    transport: Transport,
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

struct Lists {
    lexical: Vec<Vec<i64>>,
    vector: Vec<i64>,
    cosine: HashMap<i64, f32>,
}

impl Embeddings {
    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    /// `None` when there is no Qwen key: search stays keyword-only.
    pub fn from_config(
        api_key: Option<String>,
        api_base: &str,
        model: &str,
        dims: usize,
    ) -> Option<Self> {
        api_key.map(|key| Self::qwen(key, api_base, model, dims))
    }

    pub(crate) fn qwen(key: String, api_base: &str, model: &str, dims: usize) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            model: model.to_owned(),
            dims,
            transport: Transport::Http(Http {
                client,
                key,
                embed_url: service_url(api_base, EMBED_PATH),
                rerank_url: service_url(api_base, RERANK_PATH),
            }),
        }
    }

    /// A stand-in embedder for tests. It does not rerank.
    #[cfg(test)]
    pub(crate) fn scripted(
        dims: usize,
        f: impl Fn(&str) -> Vec<f32> + Send + Sync + 'static,
    ) -> Self {
        Self {
            model: "script".into(),
            dims,
            transport: Transport::Script(Arc::new(f)),
        }
    }

    async fn embed(&self, texts: &[String], kind: Kind) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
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
        match &self.transport {
            Transport::Http(http) => http.rerank(query, docs).await.map(Some),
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
        let text_type = match kind {
            Kind::Document => "document",
            Kind::Query => "query",
        };
        let body = self
            .post(
                &self.embed_url,
                json!({
                    "model": model,
                    "input": { "texts": texts },
                    "parameters": { "dimension": dims, "text_type": text_type, "output_type": "dense" }
                }),
            )
            .await?;
        parse_embeddings(&body, texts.len(), dims)
    }

    async fn rerank(&self, query: &str, docs: &[String]) -> anyhow::Result<Vec<f32>> {
        let body = self
            .post(
                &self.rerank_url,
                json!({
                    "model": RERANK_MODEL,
                    "input": { "query": { "text": query }, "documents": docs },
                    "parameters": {
                        "top_n": docs.len(),
                        "return_documents": false,
                        "instruct": "Given a question about a textbook, rank the passages that answer it. The question and the passage may be in different languages."
                    }
                }),
            )
            .await?;
        parse_rerank(&body, docs.len())
    }

    async fn post(&self, url: &str, body: Value) -> anyhow::Result<Value> {
        let mut last = String::new();
        for attempt in 0_u32..3 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
            }
            let sent = self
                .client
                .post(url)
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await;
            let response = match sent {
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
            let text = response.text().await.unwrap_or_default();
            last = format!("{status}: {}", brief(&text));
            let retry = status.as_u16() == 429 || status.is_server_error();
            if !retry {
                break;
            }
        }
        bail!("{last}");
    }
}

/// Passages of `file` that this model has not embedded yet.
pub async fn index_file(
    pool: &SqlitePool,
    embeddings: &Embeddings,
    project: &str,
    file: &str,
) -> anyhow::Result<usize> {
    sqlx::query("DELETE FROM project_vectors WHERE project_id = ? AND file_id = ? AND model <> ?")
        .bind(project)
        .bind(file)
        .bind(embeddings.model())
        .execute(pool)
        .await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT p.rowid, p.text FROM project_passages p \
         WHERE p.project_id = ? AND p.file_id = ? AND NOT EXISTS ( \
           SELECT 1 FROM project_vectors v WHERE v.passage_rowid = p.rowid AND v.model = ?)",
    )
    .bind(project)
    .bind(file)
    .bind(embeddings.model())
    .fetch_all(pool)
    .await?;
    let mut stored = 0;
    for chunk in rows.chunks(BATCH) {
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
            .bind(embeddings.model())
            .bind(encode(&vector))
            .execute(pool)
            .await?;
            stored += 1;
        }
    }
    Ok(stored)
}

/// Embeds every passage still missing this model's vector. For files added
/// before embeddings existed, run once at startup; it does not block serving.
pub async fn index_pending(pool: &SqlitePool, embeddings: &Embeddings) -> anyhow::Result<usize> {
    let files: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT p.project_id, p.file_id FROM project_passages p \
         JOIN project_files pf ON pf.project_id = p.project_id AND pf.file_id = p.file_id \
         WHERE pf.status = 'ready' AND NOT EXISTS ( \
           SELECT 1 FROM project_vectors v WHERE v.passage_rowid = p.rowid AND v.model = ?)",
    )
    .bind(embeddings.model())
    .fetch_all(pool)
    .await?;
    let mut stored = 0;
    for (project, file) in files {
        stored += index_file(pool, embeddings, &project, &file).await?;
    }
    Ok(stored)
}

/// The best passages for `ask`, best first.
pub async fn rank(
    pool: &SqlitePool,
    embeddings: Option<&Embeddings>,
    project: &str,
    ask: &Ask,
) -> anyhow::Result<Vec<Hit>> {
    let queries = cleaned(&ask.queries);
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    let scope = scope(pool, project, ask).await?;
    let lists = candidates(pool, embeddings, &scope, &queries).await?;
    let fused = fuse(&lists);
    let mut order: Vec<i64> = fused.keys().copied().collect();
    order.sort_by(|a, b| fused[b].total_cmp(&fused[a]).then_with(|| a.cmp(b)));
    order.truncate(RERANK_POOL);
    if order.is_empty() {
        return Ok(Vec::new());
    }
    finish(pool, embeddings, &queries, &order, &fused, &lists.cosine).await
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
        for matching in lexical_queries(query) {
            match lexical_ids(pool, scope, &matching).await {
                Ok(ids) if !ids.is_empty() => lexical.push(ids),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, %matching, "a keyword query failed"),
            }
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
) -> anyhow::Result<(Vec<i64>, HashMap<i64, f32>)> {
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
    .bind(embeddings.model())
    .bind(&scope.file_id)
    .bind(&scope.file_id)
    .bind(scope.page)
    .bind(scope.page)
    .bind(scope.page_to)
    .bind(scope.page_to)
    .fetch_all(pool)
    .await?;
    let mut scored = Vec::new();
    for (id, blob) in rows {
        let Some(vector) = decode(&blob) else {
            continue;
        };
        if vector.len() != embeddings.dims() {
            continue;
        }
        let cosine = query_vectors
            .iter()
            .map(|query| dot(query, &vector))
            .fold(0.0_f32, f32::max);
        if cosine >= MIN_COSINE {
            scored.push((id, cosine));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.truncate(VECTOR_LIMIT);
    let cosine: HashMap<i64, f32> = scored.iter().copied().collect();
    let ids = scored.into_iter().map(|(id, _)| id).collect();
    Ok((ids, cosine))
}

fn fuse(lists: &Lists) -> HashMap<i64, f32> {
    let mut scores = HashMap::new();
    for list in lists.lexical.iter().chain(std::iter::once(&lists.vector)) {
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
    embeddings: Option<&Embeddings>,
    queries: &[String],
    order: &[i64],
    fused: &HashMap<i64, f32>,
    cosine: &HashMap<i64, f32>,
) -> anyhow::Result<Vec<Hit>> {
    let texts = texts_of(pool, order).await?;
    let best_rrf = order
        .iter()
        .filter_map(|id| fused.get(id).copied())
        .fold(0.0, f32::max);
    let term_sets: Vec<Vec<Term>> = queries.iter().map(|query| terms(query)).collect();
    let api = api_scores(embeddings, queries, order, &texts).await;
    let mut hits: Vec<Hit> = order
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
            Some(Hit {
                rowid: *id,
                score: 0.5 * semantic + 0.2 * lexical + 0.3 * rrf,
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rowid.cmp(&b.rowid)));
    let best = hits.first().map_or(0.0, |hit| hit.score);
    let floor = MIN_SCORE.max(KEEP_RATIO * best);
    hits.retain(|hit| hit.score >= floor);
    hits.truncate(MAX_HITS);
    Ok(hits)
}

async fn texts_of(pool: &SqlitePool, ids: &[i64]) -> anyhow::Result<HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT rowid, text FROM project_passages WHERE rowid IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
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
        let hits = rank(pool, embeddings, "p", ask).await.unwrap();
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
            None,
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

    /// The real embedder and reranker on a question in one language about a
    /// passage in the other, and on a paraphrase. Run with `QWEN_API_KEY` set:
    /// `cargo test live_search -- --ignored`.
    #[tokio::test]
    #[ignore = "calls the Qwen embedding and rerank APIs"]
    async fn live_search_crosses_languages_and_paraphrase() {
        let key = std::env::var("QWEN_API_KEY").expect("QWEN_API_KEY");
        let base = std::env::var("DANCHO_WEB_API_BASE")
            .unwrap_or_else(|_| "https://dashscope-intl.aliyuncs.com/compatible-mode/v1".into());
        let embeddings = Embeddings::qwen(key, &base, DEFAULT_MODEL, DEFAULT_DIMS);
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
        index_file(&pool, &embeddings, "p", "en").await.unwrap();
        index_file(&pool, &embeddings, "p", "bg").await.unwrap();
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
            let found = texts_of_hits(&pool, Some(&embeddings), &ask(query)).await;
            let place = found.iter().position(|text| text.contains(wanted));
            assert!(
                place.is_some_and(|place| place < 3),
                "{query}: {place:?} in {found:?}"
            );
        }
    }
}

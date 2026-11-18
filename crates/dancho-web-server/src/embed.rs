//! Embeddings for project search.
//!
//! Two backends share one interface. With `QWEN_API_KEY`, passages are
//! embedded by `DashScope` `text-embedding-v4` (the Qwen3 embedding series:
//! one vector space for Bulgarian and English, the same key and host the
//! chat models already use) and the best candidates are reranked with
//! `qwen3-rerank`. Without a key, or when `DANCHO_EMBED=local`, a quantized
//! multilingual `MiniLM` runs on CPU through ONNX. It was trained on Bulgarian
//! among fifty languages, it is about 220 MB, and a search embeds one short
//! query in a few tens of milliseconds. Its context is only 128 tokens, so
//! the indexer cuts a passage into chunks; see [`CHUNK_CHARS`].
//!
//! `DANCHO_EMBED=off` leaves search on the keyword index alone.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::config::Config;
use crate::config::EmbedMode;

/// Characters per vector for the local model. Bulgarian at this length is
/// still under its 128-token window; a longer slice would be cut off and the
/// end of a passage would be invisible.
pub const CHUNK_CHARS: usize = 400;
const CHUNK_OVERLAP: usize = 80;
const QWEN_MODEL: &str = "text-embedding-v4";
const QWEN_DIM: usize = 768;
const QWEN_BATCH: usize = 10;
const LOCAL_BATCH: usize = 32;
const LOCAL_THREADS: usize = 4;
/// The `MiniLM` export only has 128 positions. A longer id sequence fails.
const LOCAL_TOKENS: usize = 128;

const LOCAL_ID: &str = "paraphrase-multilingual-MiniLM-L12-v2";

#[derive(Clone)]
pub struct Embedder {
    inner: Arc<Kind>,
}

enum Kind {
    Off,
    Local {
        cache: PathBuf,
        model: Box<Mutex<Option<fastembed::TextEmbedding>>>,
    },
    Qwen {
        client: reqwest::Client,
        key: String,
        embeddings_url: String,
        rerank_url: String,
        /// Set once the rerank endpoint has refused the key or the model, so
        /// later searches do not pay for a call that will fail.
        rerank_off: AtomicBool,
    },
}

impl Embedder {
    pub fn off() -> Self {
        Self {
            inner: Arc::new(Kind::Off),
        }
    }

    /// CPU model, downloaded into `cache` on first use and kept there.
    pub fn local(cache: impl Into<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Kind::Local {
                cache: cache.into(),
                model: Box::new(Mutex::new(None)),
            }),
        }
    }

    /// `DashScope` embeddings on the OpenAI-compatible base the chat models use.
    /// `rerank` also calls `qwen3-rerank` on that host's native API.
    pub fn qwen(key: String, api_base: &str, rerank: bool) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            inner: Arc::new(Kind::Qwen {
                client,
                key,
                embeddings_url: format!("{}/embeddings", api_base.trim_end_matches('/')),
                rerank_url: rerank_url(api_base),
                rerank_off: AtomicBool::new(!rerank),
            }),
        }
    }

    pub fn from_config(config: &Config) -> Self {
        let mode = match config.embed {
            EmbedMode::Off => return Self::off(),
            EmbedMode::Local => EmbedMode::Local,
            EmbedMode::Qwen => EmbedMode::Qwen,
            EmbedMode::Auto => {
                if config.qwen_api_key.is_some() {
                    EmbedMode::Qwen
                } else {
                    EmbedMode::Local
                }
            }
        };
        match mode {
            EmbedMode::Qwen => {
                if let Some(key) = config.qwen_api_key.clone() {
                    Self::qwen(key, &config.api_base, config.rerank)
                } else {
                    tracing::warn!(
                        "DANCHO_EMBED=qwen but QWEN_API_KEY is unset; embedding locally"
                    );
                    Self::local(config.embed_cache())
                }
            }
            EmbedMode::Local => Self::local(config.embed_cache()),
            EmbedMode::Off | EmbedMode::Auto => Self::off(),
        }
    }

    pub fn is_off(&self) -> bool {
        matches!(self.inner.as_ref(), Kind::Off)
    }

    /// Whether a rerank call would be attempted. Local search has no reranker.
    pub fn can_rerank(&self) -> bool {
        matches!(
            self.inner.as_ref(),
            Kind::Qwen { rerank_off, .. } if !rerank_off.load(Ordering::Relaxed)
        )
    }

    /// Stored with every vector. A different id makes the background job
    /// embed the passage again and drop the old vectors.
    pub fn model_id(&self) -> &'static str {
        match self.inner.as_ref() {
            Kind::Off => "off",
            Kind::Local { .. } => LOCAL_ID,
            Kind::Qwen { .. } => "text-embedding-v4:768",
        }
    }

    /// `None` means the whole passage fits in one vector.
    pub fn chunk_chars(&self) -> Option<usize> {
        match self.inner.as_ref() {
            Kind::Local { .. } => Some(CHUNK_CHARS),
            Kind::Qwen { .. } | Kind::Off => None,
        }
    }

    /// One unit vector per text, in order. Empty input embeds nothing.
    pub async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() || self.is_off() {
            return Ok(Vec::new());
        }
        let mut vectors = match self.inner.as_ref() {
            Kind::Off => Vec::new(),
            Kind::Local { .. } => self.embed_local(texts).await?,
            Kind::Qwen { .. } => self.embed_qwen(texts).await?,
        };
        if vectors.len() != texts.len() {
            bail!(
                "the embedding model returned {} vectors for {} texts",
                vectors.len(),
                texts.len()
            );
        }
        for vector in &mut vectors {
            normalize(vector);
        }
        Ok(vectors)
    }

    /// Loads the local model, or checks that the API answers. Failure here
    /// does not stop the server: search stays on keywords until it works.
    pub async fn warm(&self) -> Result<()> {
        if self.is_off() {
            return Ok(());
        }
        self.embed(&[".".to_owned()]).await?;
        Ok(())
    }

    /// Order of `documents` by how well each answers `query`. `None` when
    /// this embedder has no reranker or the call failed; search then keeps
    /// the fused order.
    pub async fn rerank(&self, query: &str, documents: &[String]) -> Option<Vec<usize>> {
        if documents.len() < 2 || query.trim().is_empty() {
            return None;
        }
        let Kind::Qwen {
            client,
            key,
            rerank_url,
            rerank_off,
            ..
        } = self.inner.as_ref()
        else {
            return None;
        };
        if rerank_off.load(Ordering::Relaxed) {
            return None;
        }
        match rerank_call(client, key, rerank_url, query, documents).await {
            Ok(order) => Some(order),
            Err(error) => {
                if error.down {
                    rerank_off.store(true, Ordering::Relaxed);
                    tracing::warn!("project rerank is off for this process: {}", error.message);
                } else {
                    tracing::warn!("project rerank skipped: {}", error.message);
                }
                None
            }
        }
    }

    async fn embed_local(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let kind = Arc::clone(&self.inner);
        let texts = texts.to_vec();
        // ONNX inference, and the one-time download, are synchronous.
        tokio::task::spawn_blocking(move || embed_local_blocking(&kind, &texts))
            .await
            .context("the embedding task stopped")?
    }

    async fn embed_qwen(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let Kind::Qwen {
            client,
            key,
            embeddings_url,
            ..
        } = self.inner.as_ref()
        else {
            bail!("not a qwen embedder");
        };
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(QWEN_BATCH) {
            let body = json!({
                "model": QWEN_MODEL,
                "input": batch,
                "dimensions": QWEN_DIM,
                "encoding_format": "float",
            });
            let value = post_json(client, embeddings_url, key, body, Duration::from_secs(30))
                .await
                .context("embedding passages")?;
            out.extend(parse_embeddings(&value, batch.len())?);
        }
        Ok(out)
    }
}

fn embed_local_blocking(kind: &Kind, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let Kind::Local { cache, model } = kind else {
        bail!("not a local embedder");
    };
    let mut slot = model.lock().expect("embedding model");
    if slot.is_none() {
        std::fs::create_dir_all(cache).with_context(|| format!("creating {}", cache.display()))?;
        tracing::info!(
            path = %cache.display(),
            "loading the local project embedding model"
        );
        let loaded = fastembed::TextEmbedding::try_new(
            fastembed::TextInitOptions::new(fastembed::EmbeddingModel::ParaphraseMLMiniLML12V2Q)
                .with_cache_dir(cache.clone())
                .with_show_download_progress(false)
                .with_max_length(LOCAL_TOKENS)
                .with_intra_threads(LOCAL_THREADS),
        )
        .context("loading the local embedding model")?;
        *slot = Some(loaded);
    }
    let model = slot.as_mut().expect("just loaded");
    let vectors = model
        .embed(texts, Some(LOCAL_BATCH))
        .context("embedding locally")?;
    Ok(vectors)
}

struct RerankError {
    down: bool,
    message: String,
}

async fn rerank_call(
    client: &reqwest::Client,
    key: &str,
    url: &str,
    query: &str,
    documents: &[String],
) -> std::result::Result<Vec<usize>, RerankError> {
    let body = json!({
        "model": "qwen3-rerank",
        "input": { "query": query, "documents": documents },
        "parameters": { "top_n": documents.len(), "return_documents": false },
    });
    let value = post_json(client, url, key, body, Duration::from_secs(8))
        .await
        .map_err(|error| RerankError {
            down: false,
            message: error.to_string(),
        })?;
    parse_rerank(&value, documents.len()).map_err(|error| RerankError {
        down: true,
        message: error.to_string(),
    })
}

async fn post_json(
    client: &reqwest::Client,
    url: &str,
    key: &str,
    body: Value,
    timeout: Duration,
) -> Result<Value> {
    let mut last = None;
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        let sent = client
            .post(url)
            .bearer_auth(key)
            .timeout(timeout)
            .json(&body)
            .send()
            .await;
        let response = match sent {
            Ok(response) => response,
            Err(error) => {
                last = Some(anyhow::anyhow!(error));
                continue;
            }
        };
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            let text = response.text().await.unwrap_or_default();
            last = Some(anyhow::anyhow!("{status}: {}", clip(&text)));
            continue;
        }
        let text = response
            .text()
            .await
            .context("reading the embedding reply")?;
        if !status.is_success() {
            bail!("{status} from {url}: {}", clip(&text));
        }
        return serde_json::from_str(&text)
            .with_context(|| format!("the embedding reply was not json: {}", clip(&text)));
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("the embedding request failed")))
}

fn clip(text: &str) -> String {
    text.chars().take(300).collect()
}

/// `https://host/compatible-mode/v1` -> the native rerank endpoint on `host`.
fn rerank_url(api_base: &str) -> String {
    let trimmed = api_base.trim_end_matches('/');
    let origin = trimmed
        .split("/compatible-mode")
        .next()
        .filter(|origin| origin.starts_with("http"))
        .unwrap_or(trimmed);
    format!("{origin}/api/v1/services/rerank/text-rerank/text-rerank")
}

#[derive(Deserialize)]
struct EmbeddingsBody {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    index: usize,
    embedding: Vec<f32>,
}

fn parse_embeddings(value: &Value, expected: usize) -> Result<Vec<Vec<f32>>> {
    let body: EmbeddingsBody =
        serde_json::from_value(value.clone()).context("the embedding reply has no data array")?;
    if body.data.len() != expected {
        bail!(
            "the embedding reply has {} vectors, expected {expected}",
            body.data.len()
        );
    }
    let mut ordered = vec![None; expected];
    for item in body.data {
        if item.index >= expected || ordered[item.index].is_some() {
            bail!("the embedding reply has a bad index {}", item.index);
        }
        ordered[item.index] = Some(item.embedding);
    }
    ordered
        .into_iter()
        .map(|slot| slot.context("the embedding reply skipped an index"))
        .collect()
}

#[derive(Deserialize)]
struct RerankBody {
    output: RerankOutput,
}

#[derive(Deserialize)]
struct RerankOutput {
    results: Vec<RerankHit>,
}

#[derive(Deserialize)]
struct RerankHit {
    index: usize,
    #[serde(alias = "score")]
    relevance_score: f32,
}

/// Indices into `documents`, best first. Anything the model left out keeps
/// its previous place at the end, so a short reply cannot drop a passage.
fn parse_rerank(value: &Value, documents: usize) -> Result<Vec<usize>> {
    let body: RerankBody =
        serde_json::from_value(value.clone()).context("the rerank reply has no output.results")?;
    let mut hits = body.output.results;
    hits.retain(|hit| hit.index < documents && hit.relevance_score.is_finite());
    hits.sort_by(|a, b| {
        b.relevance_score
            .total_cmp(&a.relevance_score)
            .then(a.index.cmp(&b.index))
    });
    let mut order: Vec<usize> = hits.into_iter().map(|hit| hit.index).collect();
    order.dedup();
    for index in 0..documents {
        if !order.contains(&index) {
            order.push(index);
        }
    }
    Ok(order)
}

fn normalize(vector: &mut [f32]) {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        for value in vector {
            *value /= norm;
        }
    }
}

/// Overlapping slices of about `size` characters. The tail of a passage is
/// its own slice, which is the part a single short window would have dropped.
pub fn chunks(text: &str, size: Option<usize>) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Some(size) = size else {
        return vec![trimmed.to_owned()];
    };
    let chars: Vec<char> = trimmed.chars().collect();
    let step = size.saturating_sub(CHUNK_OVERLAP).max(1);
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + size).min(chars.len());
        let piece: String = chars[start..end].iter().collect();
        let piece = piece.trim();
        if !piece.is_empty() {
            out.push(piece.to_owned());
        }
        if end == chars.len() {
            break;
        }
        start += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn embeddings_come_back_in_input_order() {
        let body = json!({
            "data": [
                { "index": 1, "embedding": [0.0, 2.0] },
                { "index": 0, "embedding": [3.0, 0.0] }
            ]
        });
        let vectors = parse_embeddings(&body, 2).unwrap();
        assert_eq!(vectors[0], vec![3.0, 0.0]);
        assert_eq!(vectors[1], vec![0.0, 2.0]);
    }

    #[test]
    fn rerank_orders_by_score_and_keeps_the_rest() {
        let body = json!({
            "output": { "results": [
                { "index": 1, "relevance_score": 0.2 },
                { "index": 0, "relevance_score": 0.9 }
            ]}
        });
        assert_eq!(parse_rerank(&body, 3).unwrap(), vec![0, 1, 2]);
    }

    #[test]
    fn rerank_url_stays_on_the_configured_host() {
        assert_eq!(
            rerank_url("https://dashscope-intl.aliyuncs.com/compatible-mode/v1"),
            "https://dashscope-intl.aliyuncs.com/api/v1/services/rerank/text-rerank/text-rerank"
        );
    }

    #[test]
    fn a_long_passage_is_chunked_through_to_its_end() {
        let text = format!("{}{}", "word ".repeat(200), "THE END");
        let parts = chunks(&text, Some(CHUNK_CHARS));
        assert!(parts.len() > 1, "{}", parts.len());
        assert!(
            parts.iter().any(|part| part.contains("THE END")),
            "{parts:?}"
        );
        assert!(parts.iter().all(|part| part.chars().count() <= CHUNK_CHARS));
    }
}

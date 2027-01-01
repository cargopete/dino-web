//! Pages shown to a vision model. When a project file is read, figures are
//! described and maths drawn rather than written is put down as LaTeX, so both
//! are searched and cited like the page's text; `view_project_page` looks at a
//! page for the question in hand.

use std::fmt::Write as _;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use serde_json::json;

use crate::docs::Look;

pub const ANTHROPIC_MODEL: &str = "claude-haiku-5-5";
pub const GEMINI_MODEL: &str = "gemini-2.5-flash-lite";
const ANTHROPIC_BASE: &str = "https://api.anthropic.com";
/// DeepSeek's Anthropic-format surface, for reading pages and reranking.
pub const DEEPSEEK_BASE: &str = "https://api.deepseek.com/anthropic";
const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// A page of descriptions and formulas; a page of exercises runs to about 1,100 tokens.
const PAGE_TOKENS: u32 = 4_000;
const ANSWER_TOKENS: u32 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    /// Anthropic's format, without its `json_schema` output.
    DeepSeek,
    Gemini,
}

/// What reading one file, and one day of all files, may spend on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub file_pages: usize,
    pub file_usd: f64,
    pub daily_usd: f64,
}

impl Default for Limits {
    fn default() -> Self {
        // An 873-page calculus book wants about 800 pages at about $0.001 each.
        Self {
            file_pages: 1_000,
            file_usd: 2.0,
            daily_usd: 10.0,
        }
    }
}

pub struct Vision {
    client: reqwest::Client,
    provider: Provider,
    base: String,
    key: String,
    model: String,
    /// USD per million input and output tokens.
    price: (f64, f64),
    pub limits: Limits,
}

/// What a look found, and what it cost.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub text: String,
    pub usd: f64,
}

impl Vision {
    /// `setting` is `DANCHO_WEB_VISION`: `anthropic`, `deepseek`, `gemini` or
    /// `off`. Unset, DeepSeek's key is used first, then Gemini's.
    pub fn choose(
        setting: Option<&str>,
        anthropic_key: Option<String>,
        deepseek_key: Option<String>,
        gemini_key: Option<String>,
        model: Option<String>,
        limits: Limits,
    ) -> anyhow::Result<Option<Self>> {
        let (provider, key) = match setting {
            Some("off") => return Ok(None),
            Some("anthropic") => (
                Provider::Anthropic,
                anthropic_key.context("DANCHO_WEB_VISION=anthropic needs ANTHROPIC_API_KEY")?,
            ),
            Some("deepseek") => (
                Provider::DeepSeek,
                deepseek_key.context("DANCHO_WEB_VISION=deepseek needs DEEPSEEK_API_KEY")?,
            ),
            Some("gemini") => (
                Provider::Gemini,
                gemini_key.context("DANCHO_WEB_VISION=gemini needs GEMINI_API_KEY")?,
            ),
            Some(other) => {
                bail!("DANCHO_WEB_VISION={other} is not anthropic, deepseek, gemini or off")
            }
            None => match (deepseek_key, gemini_key) {
                (Some(key), _) => (Provider::DeepSeek, key),
                (None, Some(key)) => (Provider::Gemini, key),
                (None, None) => return Ok(None),
            },
        };
        let base = match provider {
            Provider::Anthropic => ANTHROPIC_BASE,
            Provider::DeepSeek => DEEPSEEK_BASE,
            Provider::Gemini => GEMINI_BASE,
        };
        let model = model.unwrap_or_else(|| {
            match provider {
                Provider::Anthropic => ANTHROPIC_MODEL,
                Provider::DeepSeek => crate::models::DEEPSEEK,
                Provider::Gemini => GEMINI_MODEL,
            }
            .to_owned()
        });
        Ok(Some(
            Self::new(provider, base, key, model).with_limits(limits),
        ))
    }

    pub fn new(provider: Provider, base: &str, key: String, model: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and an agent builds");
        let price = price(&model);
        Self {
            client,
            provider,
            base: base.trim_end_matches('/').to_owned(),
            key,
            model,
            price,
            limits: Limits::default(),
        }
    }

    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// What a page's text lacks, as lines to add to it: a description of each
    /// figure and the drawn formulas in LaTeX. Empty when there is neither.
    pub async fn read_page(&self, png: &[u8], look: Look) -> anyhow::Result<Seen> {
        let (reply, usd) = self
            .ask(png, &page_prompt(look), Some(&page_schema()), PAGE_TOKENS)
            .await?;
        let found: Value = serde_json::from_str(strip_fence(&reply))
            .context("the vision model did not answer in JSON")?;
        Ok(Seen {
            text: page_note(&found),
            usd,
        })
    }

    /// The page looked at for `question`, beside the text already read from it.
    pub async fn answer(&self, png: &[u8], question: &str, text: &str) -> anyhow::Result<Seen> {
        let prompt = format!(
            "This is one page of a document. Someone asks about it: {question}\n\n\
             Its text, as already read, is below. Say what the page shows that bears on the \
             question, above all what the text cannot carry: figures, charts, diagrams, maps, \
             photos, the layout of tables and formulas. Give numbers, labels, axes and values \
             exactly as printed, formulas in LaTeX between $ signs, and say plainly what you \
             cannot make out. Describe; do not answer beyond what the page shows. Write in the \
             language of the question.\n\n--- text of the page ---\n{text}"
        );
        let (text, usd) = self.ask(png, &prompt, None, ANSWER_TOKENS).await?;
        Ok(Seen { text, usd })
    }

    #[allow(clippy::too_many_lines)]
    async fn ask(
        &self,
        png: &[u8],
        prompt: &str,
        schema: Option<&Value>,
        max_tokens: u32,
    ) -> anyhow::Result<(String, f64)> {
        let media_type = crate::images::sniff(png).unwrap_or("image/png");
        let data = STANDARD.encode(png);
        let (url, body) = match self.provider {
            Provider::Anthropic | Provider::DeepSeek => {
                let mut output = json!({ "effort": "low" });
                let mut prompt = prompt.to_owned();
                if let Some(schema) = schema {
                    output["format"] = json!({ "type": "json_schema", "schema": schema });
                    if self.provider == Provider::DeepSeek {
                        prompt = with_schema(&prompt, schema);
                    }
                }
                (
                    format!("{}/v1/messages", self.base),
                    json!({
                        "model": self.model,
                        "max_tokens": max_tokens,
                        "thinking": { "type": "disabled" },
                        "output_config": output,
                        "messages": [{ "role": "user", "content": [
                            { "type": "image", "source": { "type": "base64", "media_type": media_type, "data": data } },
                            { "type": "text", "text": prompt }
                        ]}]
                    }),
                )
            }
            Provider::Gemini => {
                let mut config = json!({ "maxOutputTokens": max_tokens });
                if let Some(schema) = schema {
                    config["responseMimeType"] = json!("application/json");
                    config["responseSchema"] = gemini_schema(schema);
                }
                (
                    format!("{}/models/{}:generateContent", self.base, self.model),
                    json!({
                        "contents": [{ "role": "user", "parts": [
                            { "inline_data": { "mime_type": media_type, "data": data } },
                            { "text": prompt }
                        ]}],
                        "generationConfig": config
                    }),
                )
            }
        };
        let request = self.client.post(&url).json(&body);
        let request = match self.provider {
            Provider::Anthropic | Provider::DeepSeek => request
                .header("x-api-key", &self.key)
                .header("anthropic-version", "2023-06-01"),
            Provider::Gemini => request.header("x-goog-api-key", &self.key),
        };
        let response = request
            .send()
            .await
            .context("the vision model could not be reached")?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .context("the vision model replied oddly")?;
        if !status.is_success() {
            let message = reply["error"]["message"].as_str().unwrap_or("no message");
            bail!("the vision model refused ({status}): {message}");
        }
        let (text, input, output) = match self.provider {
            Provider::Anthropic | Provider::DeepSeek => {
                if reply["stop_reason"] == "refusal" {
                    bail!("the vision model declined to look at the page");
                }
                let text = reply["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "text")
                    .filter_map(|block| block["text"].as_str())
                    .collect::<String>();
                let usage = &reply["usage"];
                (
                    text,
                    usage["input_tokens"].as_u64().unwrap_or(0),
                    usage["output_tokens"].as_u64().unwrap_or(0),
                )
            }
            Provider::Gemini => {
                let text = reply["candidates"][0]["content"]["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part["text"].as_str())
                    .collect::<String>();
                let usage = &reply["usageMetadata"];
                (
                    text,
                    usage["promptTokenCount"].as_u64().unwrap_or(0),
                    usage["candidatesTokenCount"].as_u64().unwrap_or(0)
                        + usage["thoughtsTokenCount"].as_u64().unwrap_or(0),
                )
            }
        };
        #[allow(clippy::cast_precision_loss)]
        let usd = (input as f64 * self.price.0 + output as f64 * self.price.1) / 1_000_000.0;
        if text.trim().is_empty() {
            bail!("the vision model said nothing about the page");
        }
        Ok((text, usd))
    }
}

/// List prices, USD per million tokens in and out. A model not listed is
/// costed high, so the caps hold.
pub(crate) fn price(model: &str) -> (f64, f64) {
    match model {
        "claude-haiku-5-5" => (0.10, 0.50),
        "claude-haiku-4-5" => (1.0, 5.0),
        // Peak rate; off-peak is half.
        "deepseek-flash" => (0.30, 1.20),
        "gemini-2.5-flash-lite" => (0.10, 0.40),
        "gemini-2.5-flash" => (0.30, 2.50),
        _ => (3.0, 15.0),
    }
}

fn page_prompt(look: Look) -> String {
    let mut prompt = String::from(
        "This is one page of a document that people will ask questions about. Its text has \
         already been read; give only what that text loses, in the page's own language.\n\n",
    );
    if look.figure {
        prompt.push_str(
            "figures: every figure, chart, graph, diagram, map, photo or drawn table on the page itself, \
             not one only named in its text. \
             label is its printed label (such as \"Figure 1.23\" or an exercise number), or empty. \
             description says, for someone who cannot see it, what it shows: the kind of figure, \
             axes and their ranges, labelled points, curves and their shapes, numbers, arrows and \
             what they connect, and the relationship or conclusion it shows. Two to six \
             sentences. Do not repeat the caption word for word.\n\n",
        );
    } else {
        prompt.push_str("figures: leave empty.\n\n");
    }
    if look.maths {
        prompt.push_str(
            "equations: every formula whose layout plain text loses (fractions, roots, powers, \
             indices, integrals, sums, limits, matrices, piecewise cases, brackets spanning \
             lines), in reading order. latex is the formula in LaTeX without $ signs; label is \
             the number or label printed beside it, such as \"193.\" or \"(3.4)\", or empty. \
             Leave out formulas that read correctly as plain text, such as f(x) = 3x.",
        );
    } else {
        prompt.push_str("equations: leave empty.");
    }
    prompt
}

fn page_schema() -> Value {
    let labelled = |field: &str| {
        json!({
            "type": "object",
            "properties": {
                "label": { "type": "string" },
                field: { "type": "string" }
            },
            "required": ["label", field],
            "additionalProperties": false
        })
    };
    json!({
        "type": "object",
        "properties": {
            "figures": { "type": "array", "items": labelled("description") },
            "equations": { "type": "array", "items": labelled("latex") }
        },
        "required": ["figures", "equations"],
        "additionalProperties": false
    })
}

/// Gemini takes an `OpenAPI` subset, without `additionalProperties`.
fn gemini_schema(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| key.as_str() != "additionalProperties")
                .map(|(key, value)| (key.clone(), gemini_schema(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(gemini_schema).collect()),
        other => other.clone(),
    }
}

/// For a model that takes no `json_schema` output: the schema asked for in words.
pub(crate) fn with_schema(prompt: &str, schema: &Value) -> String {
    format!(
        "{prompt}\n\nAnswer with only a JSON object that matches this JSON Schema, and nothing \
         else:\n{schema}"
    )
}

pub(crate) fn strip_fence(reply: &str) -> &str {
    let reply = reply.trim();
    reply
        .strip_prefix("```json")
        .or_else(|| reply.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(reply, str::trim)
}

/// The lines added to a page: `[figure description: label] ...` for each figure,
/// and the formulas under `[maths, as LaTeX]`.
pub fn page_note(found: &Value) -> String {
    let field = |item: &Value, key: &str| {
        item[key]
            .as_str()
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
    let mut out = String::new();
    for figure in found["figures"].as_array().into_iter().flatten() {
        let description = field(figure, "description");
        if description.is_empty() {
            continue;
        }
        let label = field(figure, "label");
        if label.is_empty() {
            let _ = writeln!(out, "[figure description] {description}");
        } else {
            let _ = writeln!(out, "[figure description: {label}] {description}");
        }
    }
    let formulas: Vec<String> = found["equations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|equation| {
            let latex = field(equation, "latex");
            let latex = latex.trim_matches('$').trim();
            if latex.is_empty() {
                return None;
            }
            let label = field(equation, "label");
            Some(if label.is_empty() {
                format!("${latex}$")
            } else {
                format!("{label} ${latex}$")
            })
        })
        .collect();
    if !formulas.is_empty() {
        out.push_str("[maths, as LaTeX]\n");
        for formula in formulas {
            out.push_str(&formula);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_note_lists_figures_then_formulas() {
        let found = json!({
            "figures": [
                { "label": "Figure 1.23", "description": "Two graphs,\n shifted up." },
                { "label": "", "description": "A photo of a bridge." },
                { "label": "x", "description": " " }
            ],
            "equations": [
                { "label": "193.", "latex": "f(x)=\\sqrt{x-1}" },
                { "label": "", "latex": "$\\frac{1}{2}$" }
            ]
        });
        assert_eq!(
            page_note(&found),
            "[figure description: Figure 1.23] Two graphs, shifted up.\n[figure description] A photo of a bridge.\n\
             [maths, as LaTeX]\n193. $f(x)=\\sqrt{x-1}$\n$\\frac{1}{2}$\n"
        );
        assert_eq!(page_note(&json!({ "figures": [], "equations": [] })), "");
    }

    #[test]
    fn gemini_is_given_a_schema_it_takes() {
        let schema = gemini_schema(&page_schema());
        assert!(!schema.to_string().contains("additionalProperties"));
        assert_eq!(schema["properties"]["figures"]["type"], "array");
    }

    #[test]
    fn the_key_on_hand_picks_the_provider() {
        let limits = Limits::default();
        let pick = |setting, a: Option<&str>, g: Option<&str>| {
            Vision::choose(
                setting,
                a.map(str::to_owned),
                None,
                g.map(str::to_owned),
                None,
                limits,
            )
            .map(|v| v.map(|v| (v.provider, v.model)))
        };
        assert_eq!(
            pick(None, Some("a"), Some("g")).unwrap(),
            Some((Provider::Gemini, GEMINI_MODEL.to_owned()))
        );
        assert_eq!(
            pick(None, None, Some("g")).unwrap(),
            Some((Provider::Gemini, GEMINI_MODEL.to_owned()))
        );
        assert_eq!(pick(Some("off"), Some("a"), None).unwrap(), None);
        assert!(pick(Some("gemini"), Some("a"), None).is_err());
        assert_eq!(pick(None, None, None).unwrap(), None);
        assert_eq!(pick(None, Some("a"), None).unwrap(), None);
        assert_eq!(
            pick(Some("anthropic"), Some("a"), None).unwrap(),
            Some((Provider::Anthropic, ANTHROPIC_MODEL.to_owned()))
        );
        let deepseek = Vision::choose(
            None,
            Some("a".into()),
            Some("d".into()),
            Some("g".into()),
            None,
            limits,
        )
        .unwrap()
        .unwrap();
        assert_eq!(deepseek.provider, Provider::DeepSeek);
        assert_eq!(deepseek.model, crate::models::DEEPSEEK);
    }
}

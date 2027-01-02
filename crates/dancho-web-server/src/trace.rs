//! Everything one reply did, kept whole for review.
//!
//! The model's saved history is elided to fit the window; this never is.

use std::collections::BTreeMap;
use std::time::Duration;
use std::time::Instant;

use dancho_protocol::TokenUsage;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Finished,
    Stopped,
    Failed,
    /// The model hit its output limit and the text is incomplete.
    Truncated,
}

// The names are the wire contract's, which follow the providers'.
#[allow(clippy::struct_field_names)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    /// Inside `input_tokens`, read from the provider's cache at a lower price.
    #[serde(default)]
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolTrace {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub ok: bool,
    pub summary: String,
    /// The full text the model was given.
    pub output: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<crate::routing::Tier>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_chain: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_reason: Option<crate::routing::Reason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<crate::routing::Task>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<dancho_protocol::ReasoningEffort>,
    pub model: String,
    pub started_at: String,
    pub duration_ms: u64,
    pub ending: Ending,
    pub error: Option<String>,
    pub usage: Usage,
    pub reasoning: String,
    pub tools: Vec<ToolTrace>,
    /// What was changed in the text after the model finished, or failed to be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The server release that wrote the reply, as `0.0.4+1a2b3c4`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// At the prices of the day the reply ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<crate::prices::Cost>,
    /// How long the model took to say or think anything, each round it was asked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts_ms: Vec<u64>,
    /// When each step of the reply first happened, from its start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks_ms: BTreeMap<String, u64>,
    /// Set when a backup was asked alongside a silent first model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub race: Option<Race>,
}

/// Two models asked the same question; `won` began first and wrote the reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Race {
    pub primary: String,
    pub backup: String,
    /// How long the primary had been silent when the backup was asked.
    pub backup_after_ms: u64,
    pub won: String,
}

/// A trace being written while the reply runs.
pub struct Recorder {
    trace: Trace,
    started: Instant,
}

impl Trace {
    pub fn price(&self) -> Option<crate::prices::Cost> {
        let key = if self.variant.as_deref() == Some("kimi-k3.1-pro-highspeed") {
            "kimi-k3.1-pro-highspeed"
        } else {
            &self.model
        };
        crate::prices::cost(key, &self.usage)
    }
}

impl Recorder {
    pub fn cost(&self) -> Option<crate::prices::Cost> {
        self.trace.price()
    }

    pub fn start(model: &str) -> Self {
        let started_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        Self {
            trace: Trace {
                requested_tier: None,
                tier: None,
                route_chain: Vec::new(),
                history_tokens: None,
                routing_reason: None,
                variant: None,
                task: None,
                effort: None,
                model: model.to_owned(),
                started_at,
                duration_ms: 0,
                ending: Ending::Finished,
                error: None,
                usage: Usage::default(),
                reasoning: String::new(),
                tools: Vec::new(),
                notes: Vec::new(),
                version: format!("{}+{}", crate::VERSION, crate::COMMIT),
                cost: None,
                starts_ms: Vec::new(),
                marks_ms: BTreeMap::new(),
                race: None,
            },
            started: Instant::now(),
        }
    }

    pub fn route(
        &mut self,
        route: &crate::routing::Route,
        effort: dancho_protocol::ReasoningEffort,
    ) {
        self.trace.variant =
            (self.trace.model == crate::models::KIMI).then(|| self.trace.model.clone());
        self.trace.requested_tier = Some(route.requested.clone());
        self.trace.tier = Some(route.tier);
        self.trace.route_chain = route.chain().to_vec();
        self.trace.history_tokens = Some(route.history_tokens);
        self.trace.routing_reason = Some(if self.trace.model == route.first() {
            route.reason
        } else {
            crate::routing::Reason::Fallback
        });
        self.trace.task = Some(route.task);
        self.trace.effort = Some(effort);
    }

    pub fn reasoning(&mut self, text: &str) {
        self.trace.reasoning.push_str(text);
    }

    /// Providers report usage per turn; a reply with tools has several.
    pub fn usage(&mut self, usage: &TokenUsage) {
        self.trace.usage.input_tokens += usage.input_tokens;
        self.trace.usage.cached_input_tokens += usage.cached_input_tokens;
        self.trace.usage.output_tokens += usage.output_tokens;
        self.trace.usage.reasoning_tokens += usage.reasoning_tokens;
    }

    pub fn began(&mut self, after: Duration) {
        self.trace.starts_ms.push(millis(after));
    }

    /// The first time `step` happened; later ones are not kept.
    pub fn mark(&mut self, step: &str) {
        if !self.trace.marks_ms.contains_key(step) {
            let at = millis(self.started.elapsed());
            self.trace.marks_ms.insert(step.to_owned(), at);
        }
    }

    pub fn race(&mut self, race: Race) {
        self.trace.race = Some(race);
    }

    pub fn tier(&self) -> Option<crate::routing::Tier> {
        self.trace.tier
    }

    pub fn set_tier(&mut self, tier: crate::routing::Tier) {
        self.trace.tier = Some(tier);
    }

    pub fn task(&self) -> Option<crate::routing::Task> {
        self.trace.task
    }

    pub fn note(&mut self, note: impl Into<String>) {
        self.trace.notes.push(note.into());
    }

    pub fn tool(&mut self, tool: ToolTrace) {
        self.trace.tools.push(tool);
    }

    /// What each tool call so far gave the model.
    pub fn outputs(&self) -> impl Iterator<Item = &str> {
        self.trace.tools.iter().map(|tool| tool.output.as_str())
    }

    pub fn tools(&self) -> &[ToolTrace] {
        &self.trace.tools
    }

    pub fn has_tools(&self) -> bool {
        !self.trace.tools.is_empty()
    }

    pub fn finish(mut self, ending: Ending, error: Option<String>) -> Trace {
        self.trace.ending = ending;
        self.trace.error = error;
        self.trace.duration_ms = millis(self.started.elapsed());
        self.trace.cost = self.trace.price();
        self.trace
    }
}

pub fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

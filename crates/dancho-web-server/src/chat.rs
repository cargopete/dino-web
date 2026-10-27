use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;

use dancho_model::ModelError;
use dancho_model::ModelSession;
use dancho_model::SessionState;
use dancho_protocol::ModelEvent;
use dancho_protocol::StopReason;
use dancho_protocol::ToolCall;
use dancho_protocol::ToolDefinition;
use dancho_protocol::ToolResult;
use dancho_protocol::TurnInput;
use futures_util::StreamExt;
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::sync::mpsc;

use crate::config::Auth;
use crate::db;
use crate::db::Message;
use crate::db::Source;
use crate::lang::Lang;
use crate::tools;
use crate::tools::Tools;
use crate::trace::Ending as TraceEnding;
use crate::trace::Recorder;
use crate::trace::ToolTrace;

const MAX_TOOL_ROUNDS: usize = 8;
/// Older tool results are hollowed out before the history is saved, so a long
/// chat does not carry every page it ever read.
const KEEP_RECENT_RESULTS: usize = 4;
const DEFAULT_TITLE: &str = "New chat";

pub trait SessionFactory: Send + Sync {
    fn create(
        &self,
        system_prompt: String,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError>;
}

#[derive(Clone)]
pub struct Engine {
    pub pool: SqlitePool,
    pub tools: Arc<Tools>,
    pub sessions: Arc<dyn SessionFactory>,
    pub auth: Arc<Auth>,
    pub daily_limit: u32,
    pub limiter: Arc<crate::auth::Limiter>,
    /// Usernames allowed into `/api/admin`.
    pub admins: Arc<Vec<String>>,
    busy: Arc<Mutex<HashSet<String>>>,
}

/// Held for the length of a reply, so one chat never runs two at once.
pub struct Busy {
    set: Arc<Mutex<HashSet<String>>>,
    chat: String,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.set.lock().expect("busy set").remove(&self.chat);
    }
}

/// The reply as it is written: its text, its sources and its trace.
struct Draft {
    text: String,
    sources: Vec<Source>,
    recorder: Recorder,
}

/// One message to answer, and who asked it.
pub struct Ask {
    pub user: String,
    pub chat: db::Chat,
    pub content: String,
    pub lang: Lang,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Event {
    User(Message),
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        input: Value,
    },
    ToolDone {
        id: String,
        ok: bool,
        summary: String,
    },
    Sources {
        sources: Vec<Source>,
    },
    Title {
        title: String,
    },
    Done(Message),
    Error {
        message: String,
    },
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Text { .. } => "text",
            Self::Reasoning { .. } => "reasoning",
            Self::Tool { .. } => "tool",
            Self::ToolDone { .. } => "tool_done",
            Self::Sources { .. } => "sources",
            Self::Title { .. } => "title",
            Self::Done(_) => "done",
            Self::Error { .. } => "error",
        }
    }

    pub fn data(&self) -> Value {
        serde_json::to_value(self)
            .ok()
            .and_then(|mut value| value.get_mut("data").map(Value::take))
            .unwrap_or(Value::Null)
    }
}

enum Ending {
    Finished,
    /// The browser went away; keep what streamed, but not the model's history.
    Cancelled,
    Failed(String),
}

impl Engine {
    pub fn new(pool: SqlitePool, tools: Tools, sessions: Arc<dyn SessionFactory>) -> Self {
        Self {
            pool,
            tools: Arc::new(tools),
            sessions,
            auth: Arc::new(Auth::Dev),
            daily_limit: u32::MAX,
            limiter: Arc::default(),
            admins: Arc::default(),
            busy: Arc::default(),
        }
    }

    #[must_use]
    pub fn with_admins(mut self, admins: Vec<String>) -> Self {
        self.admins = Arc::new(admins);
        self
    }

    #[must_use]
    pub fn with_auth(mut self, auth: Auth, daily_limit: u32) -> Self {
        self.auth = Arc::new(auth);
        self.daily_limit = daily_limit;
        self
    }

    pub fn claim(&self, chat: &str) -> Option<Busy> {
        let mut set = self.busy.lock().expect("busy set");
        set.insert(chat.to_owned()).then(|| Busy {
            set: self.busy.clone(),
            chat: chat.to_owned(),
        })
    }

    pub async fn reply(self, ask: Ask, tx: mpsc::Sender<Event>, _busy: Busy) {
        if let Err(error) = self.reply_inner(&ask, &tx).await {
            tracing::error!(chat = %ask.chat.id, "reply failed: {error:#}");
            let _ = tx
                .send(Event::Error {
                    message: "the reply could not be saved".into(),
                })
                .await;
        }
    }

    async fn reply_inner(&self, ask: &Ask, tx: &mpsc::Sender<Event>) -> anyhow::Result<()> {
        let Ask {
            user,
            chat,
            content,
            lang,
        } = ask;
        let lang = *lang;
        let asked = db::add_message(&self.pool, &chat.id, "user", content, &[]).await?;
        let asked_id = asked.id.clone();
        let _ = tx.send(Event::User(asked)).await;

        let mut session = match self
            .sessions
            .create(system_prompt(lang), self.tools.definitions())
        {
            Ok(session) => session,
            Err(error) => {
                let trace =
                    Recorder::start("").finish(TraceEnding::Failed, Some(error.to_string()));
                db::save_trace(&self.pool, &asked_id, None, &trace).await?;
                let _ = tx
                    .send(Event::Error {
                        message: error.to_string(),
                    })
                    .await;
                return Ok(());
            }
        };

        if let Some(saved) = db::load_state(&self.pool, &chat.id).await? {
            let restored = serde_json::from_str::<SessionState>(&saved)
                .map_err(|error| error.to_string())
                .and_then(|state| session.restore_state(&state).map_err(|e| e.to_string()));
            if let Err(error) = restored {
                tracing::warn!(chat = %chat.id, "starting the model history afresh: {error}");
            }
        }

        let mut draft = Draft {
            text: String::new(),
            sources: Vec::new(),
            recorder: Recorder::start(&session.profile().key),
        };
        let ending = self
            .run_turns(session.as_mut(), content, lang, tx, &mut draft)
            .await;
        let Draft {
            text,
            sources,
            recorder,
        } = draft;
        let trace = match &ending {
            Ending::Finished => recorder.finish(TraceEnding::Finished, None),
            Ending::Cancelled => recorder.finish(TraceEnding::Stopped, None),
            Ending::Failed(message) => recorder.finish(TraceEnding::Failed, Some(message.clone())),
        };

        if matches!(ending, Ending::Finished) {
            let _ = session.elide_tool_results(KEEP_RECENT_RESULTS);
            match session.export_state() {
                Ok(state) => {
                    db::save_state(&self.pool, &chat.id, &serde_json::to_string(&state)?).await?;
                }
                Err(error) => tracing::warn!(chat = %chat.id, "history not saved: {error}"),
            }
        }
        if !text.is_empty() || matches!(ending, Ending::Finished) {
            let reply = db::add_message(&self.pool, &chat.id, "assistant", &text, &sources).await?;
            db::save_trace(&self.pool, &asked_id, Some(&reply.id), &trace).await?;
            if chat.title == DEFAULT_TITLE {
                let title = title_from(content);
                db::rename_chat(&self.pool, user, &chat.id, &title).await?;
                let _ = tx.send(Event::Title { title }).await;
            }
            if let Ending::Failed(message) = &ending {
                let _ = tx
                    .send(Event::Error {
                        message: message.clone(),
                    })
                    .await;
            }
            let _ = tx.send(Event::Done(reply)).await;
        } else {
            db::save_trace(&self.pool, &asked_id, None, &trace).await?;
            if let Ending::Failed(message) = ending {
                let _ = tx.send(Event::Error { message }).await;
            }
        }
        Ok(())
    }

    async fn run_turns(
        &self,
        session: &mut dyn ModelSession,
        content: &str,
        lang: Lang,
        tx: &mpsc::Sender<Event>,
        draft: &mut Draft,
    ) -> Ending {
        let mut input = TurnInput::User {
            content: content.to_owned(),
        };
        for round in 0..=MAX_TOOL_ROUNDS {
            let mut stream = match session.next(input).await {
                Ok(stream) => stream,
                Err(error) => return Ending::Failed(error.to_string()),
            };
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut stop = None;
            while let Some(event) = stream.next().await {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => return Ending::Failed(error.to_string()),
                };
                let sent = match event {
                    ModelEvent::TextDelta { text: delta } => {
                        draft.text.push_str(&delta);
                        tx.send(Event::Text { text: delta }).await
                    }
                    ModelEvent::ReasoningDelta { text } => {
                        draft.recorder.reasoning(&text);
                        tx.send(Event::Reasoning { text }).await
                    }
                    ModelEvent::Usage { usage } => {
                        draft.recorder.usage(&usage);
                        Ok(())
                    }
                    ModelEvent::ToolCallCompleted { call } => {
                        calls.push(call);
                        Ok(())
                    }
                    ModelEvent::Finished { reason } => {
                        stop = Some(reason);
                        Ok(())
                    }
                    _ => Ok(()),
                };
                if sent.is_err() {
                    return Ending::Cancelled;
                }
            }
            if calls.is_empty() {
                return match stop {
                    Some(StopReason::Refusal) => Ending::Failed("the model refused".into()),
                    _ => Ending::Finished,
                };
            }
            if round == MAX_TOOL_ROUNDS {
                return Ending::Failed(format!("stopped after {MAX_TOOL_ROUNDS} rounds of tools"));
            }
            match self
                .run_tools(
                    &calls,
                    lang,
                    tx,
                    &mut draft.sources,
                    &mut draft.recorder,
                    round + 1 == MAX_TOOL_ROUNDS,
                )
                .await
            {
                Some(results) => input = TurnInput::ToolResults { results },
                None => return Ending::Cancelled,
            }
        }
        Ending::Finished
    }

    /// Runs one round's calls together. `None` when the browser has gone.
    async fn run_tools(
        &self,
        calls: &[ToolCall],
        lang: Lang,
        tx: &mpsc::Sender<Event>,
        sources: &mut Vec<Source>,
        recorder: &mut Recorder,
        last_round: bool,
    ) -> Option<Vec<ToolResult>> {
        for call in calls {
            let started = Event::Tool {
                id: call.id.clone(),
                name: call.name.clone(),
                input: Tools::describe(call),
            };
            tx.send(started).await.ok()?;
        }
        let raws = join_all(calls.iter().map(|call| async move {
            let started = Instant::now();
            let raw = self.tools.run(call, lang).await;
            (raw, started.elapsed())
        }))
        .await;
        let mut results = Vec::with_capacity(calls.len());
        for (call, (raw, took)) in calls.iter().zip(raws) {
            let mut done = tools::finish(raw, sources, lang);
            if last_round {
                done.output.content.push_str(
                    "\n\n[No more tool calls are available for this reply. Answer now with what you have.]",
                );
            }
            // Recorded before anything is sent, so a browser that leaves mid-round
            // does not take the record with it.
            recorder.tool(ToolTrace {
                id: call.id.clone(),
                name: call.name.clone(),
                input: call.arguments.clone(),
                ok: !done.output.is_error,
                summary: done.summary.clone(),
                output: done.output.content.clone(),
                duration_ms: crate::trace::millis(took),
            });
            tx.send(Event::ToolDone {
                id: call.id.clone(),
                ok: !done.output.is_error,
                summary: done.summary,
            })
            .await
            .ok()?;
            if !done.new_sources.is_empty() {
                tx.send(Event::Sources {
                    sources: done.new_sources,
                })
                .await
                .ok()?;
            }
            results.push(ToolResult {
                call_id: call.id.clone(),
                output: done.output,
            });
        }
        Some(results)
    }
}

fn system_prompt(lang: Lang) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    format!(
        "You are Dancho, a helpful, direct and knowledgeable assistant for everyday questions. \
         Today's date is {today} (UTC).\n\n\
         Use web_search whenever the answer could depend on current or checkable information: \
         news, prices, opening hours, schedules, people, products, laws, sports, weather, or \
         anything after your training. Search again with a better query if the first results \
         are weak. Use web_fetch to read a page when the snippets are not enough or the user \
         gives a link. Do not search for things you can answer reliably from general knowledge.\n\n\
         When you use search results or a page you read, cite them inline as Markdown links \
         with their numbers, like [1](https://example.com), right after the claim they \
         support. A page you read has a number too: it is at the start of the page's text. \
         Never invent a source or a number.\n\n\
         {}\n\n\
         Use Markdown where it helps: short \
         paragraphs, lists for steps or options, tables for comparisons. Be concise unless \
         the user asks for depth.",
        lang.reply_rule()
    )
}

fn title_from(content: &str) -> String {
    const MAX: usize = 60;
    let line = content
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(DEFAULT_TITLE);
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut title = String::new();
    for word in words {
        if title.chars().count() + word.chars().count() + 1 > MAX {
            if title.is_empty() {
                title = word.chars().take(MAX).collect();
            }
            title.push('…');
            return title;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    if title.is_empty() {
        DEFAULT_TITLE.into()
    } else {
        title
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_are_the_first_line_cut_at_a_word() {
        assert_eq!(
            title_from("\n  What is   the weather\nin Sofia"),
            "What is the weather"
        );
        let long = "word ".repeat(30);
        let title = title_from(&long);
        assert!(title.ends_with('…'));
        assert!(title.chars().count() <= 61);
        assert_eq!(title_from("   "), DEFAULT_TITLE);
    }

    #[test]
    fn events_serialise_as_name_and_data() {
        let event = Event::ToolDone {
            id: "c1".into(),
            ok: true,
            summary: "3 new results".into(),
        };
        assert_eq!(event.name(), "tool_done");
        assert_eq!(
            event.data(),
            json!({"id": "c1", "ok": true, "summary": "3 new results"})
        );
    }
}

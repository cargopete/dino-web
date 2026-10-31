use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Instant;

use base64::Engine as _;
use dancho_model::ModelError;
use dancho_model::ModelSession;
use dancho_model::SessionState;
use dancho_protocol::ModelEvent;
use dancho_protocol::ProviderKind;
use dancho_protocol::StopReason;
use dancho_protocol::ToolCall;
use dancho_protocol::ToolDefinition;
use dancho_protocol::ToolResult;
use dancho_protocol::TurnInput;
use futures_util::StreamExt;
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::mpsc;

use crate::config::Auth;
use crate::db;
use crate::db::Message;
use crate::db::Source;
use crate::images::FileRef;
use crate::images::ImageRef;
use crate::images::Painter;
use crate::images::Store;
use crate::lang::Lang;
use crate::reply_text;
use crate::tools;
use crate::tools::Tools;
use crate::trace::Ending as TraceEnding;
use crate::trace::Recorder;
use crate::trace::ToolTrace;

const MAX_TOOL_ROUNDS: usize = 8;
/// Tool results are hollowed out before the history is saved: the answer that
/// cited them stays, and a follow-up searches again. Keeping even four pages
/// made a one-word "thanks" cost 34k input tokens.
const KEEP_RECENT_RESULTS: usize = 0;
const MAX_SEARCHES: usize = 6;
const MAX_FETCHES: usize = 4;
/// After this long, a reply searches and reads no more and answers with what it
/// has. Kimi otherwise kept researching for up to three and a half minutes.
const RESEARCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(45);
const DEFAULT_TITLE: &str = "New chat";
const REPAIR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const REPAIR_PROMPT: &str = "You correct lines of a Bulgarian answer that contain a word written in \
     Latin or Chinese letters by mistake, such as \"Изbral\" for \"Избрал\" or \"锁定\" for \
     \"запазиш\". Replace each such word with the correct Bulgarian word and change nothing else: \
     keep names, brands, URLs, numbers and Markdown exactly. Reply with the corrected lines only, \
     one per line, in the same order, with no commentary.";

pub trait SessionFactory: Send + Sync {
    fn create(
        &self,
        model: &str,
        system_prompt: String,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError>;
}

#[derive(Clone)]
pub struct Engine {
    /// Where chats live: the database on disk, or for a ghost chat the
    /// in-memory one. See `for_chat`.
    pub pool: SqlitePool,
    /// Accounts and allowances, always on disk.
    pub accounts: SqlitePool,
    ghosts: Option<Ghosts>,
    /// Set on the engine `for_chat` gives for a ghost chat: no trace, no memory.
    pub ghost: bool,
    pub tools: Arc<Tools>,
    pub sessions: Arc<dyn SessionFactory>,
    pub auth: Arc<Auth>,
    pub daily_limit: u32,
    pub limiter: Arc<crate::auth::Limiter>,
    /// Usernames allowed into `/api/admin`.
    pub admins: Arc<Vec<String>>,
    pub default_model: String,
    /// Whether Claude may be picked; it needs its own key.
    pub claude: bool,
    pub files: Option<Arc<Store>>,
    pub painter: Option<Arc<Painter>>,
    pub docgen: Option<Arc<crate::docs::DocGen>>,
    pub extractor: Option<Arc<crate::docs::Extractor>>,
    pub daily_images: u32,
    research_budget: std::time::Duration,
    busy: Arc<Mutex<HashSet<String>>>,
    pub live: Arc<crate::live::Live>,
    draining: Arc<AtomicBool>,
    alerter: Option<Arc<crate::alert::Alerter>>,
    pub moonshot: Option<Arc<crate::balance::Moonshot>>,
}

#[derive(Clone)]
struct Ghosts {
    pool: SqlitePool,
    files: Option<Arc<Store>>,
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

/// The reply as it is written: its text, sources, images and trace.
struct Draft {
    user: String,
    chat: String,
    text: String,
    sources: Vec<Source>,
    images: Vec<ImageRef>,
    files: Vec<FileRef>,
    searches: usize,
    fetches: usize,
    /// When searching and reading stop for this reply.
    deadline: Instant,
    timed_out: bool,
    recorder: Recorder,
}

impl Draft {
    /// Nothing but thinking has reached the browser yet.
    fn untouched(&self) -> bool {
        self.text.is_empty() && !self.recorder.has_tools()
    }

    /// Whether the time for searching has run out, noted in the trace once.
    fn out_of_time(&mut self) -> bool {
        if !self.timed_out && Instant::now() >= self.deadline {
            self.timed_out = true;
            self.recorder
                .note("out of time for searching; told to answer");
        }
        self.timed_out
    }
}

struct Attempt {
    model: String,
    session: Option<Box<dyn ModelSession>>,
    draft: Draft,
    ending: Ending,
}

/// A photo sent with a message, already checked and read from disk.
pub struct Attachment {
    pub image: ImageRef,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// A document sent with a message, with the text read out of it.
pub struct DocumentIn {
    pub file: FileRef,
    pub text: Result<String, String>,
    pub cut: bool,
}

/// One message to answer, and who asked it.
pub struct Ask {
    pub user: String,
    pub chat: db::Chat,
    pub content: String,
    pub lang: Lang,
    pub model: String,
    pub images: Vec<Attachment>,
    pub documents: Vec<DocumentIn>,
    /// Files the browser read and masked itself; the server never had them.
    pub texts: Vec<TextIn>,
    /// Private details in this message are stand-ins like `EMAIL_1`.
    pub sensitive: bool,
}

#[derive(serde::Deserialize)]
pub struct TextIn {
    pub name: String,
    pub text: String,
}

const GENERATE_IMAGE: &str = "generate_image";
const EDIT_IMAGE: &str = "edit_image";
const MAX_IMAGE_PROMPT: usize = 2_000;
const MAKE_DOCUMENT: &str = "make_document";
const UPDATE_MEMORY: &str = "update_memory";
pub const MAX_MEMORY_CHARS: usize = 2_000;
const MAKE_SLIDES: &str = "make_slides";
const MAX_OUTLINE_BYTES: usize = 200_000;
const MAX_BLOCKS: usize = 300;
const MAX_SLIDES: usize = 40;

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
    Image {
        id: String,
        url: String,
        prompt: String,
    },
    File(FileRef),
    Memory {
        memory: String,
    },
    Done(Message),
    Error {
        message: String,
        /// `allowance_spent` when every model refused for want of money or quota.
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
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
            Self::Image { .. } => "image",
            Self::File(_) => "file",
            Self::Memory { .. } => "memory",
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
    /// The person stopped it; keep what streamed.
    Cancelled,
    Failed(String),
}

impl Ending {
    fn reason(&self) -> &str {
        match self {
            Self::Failed(reason) => reason,
            _ => "",
        }
    }
}

fn allowance_spent(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "Dancho has used up its allowance for now. The admin has been told; try again later."
        }
        Lang::Bg => {
            "Данчо изчерпа лимита си засега. Администраторът е уведомен; опитай пак по-късно."
        }
    }
}

impl Engine {
    pub fn new(pool: SqlitePool, tools: Tools, sessions: Arc<dyn SessionFactory>) -> Self {
        Self {
            accounts: pool.clone(),
            pool,
            ghosts: None,
            ghost: false,
            tools: Arc::new(tools),
            sessions,
            auth: Arc::new(Auth::Dev),
            daily_limit: u32::MAX,
            limiter: Arc::default(),
            admins: Arc::default(),
            default_model: crate::models::DEFAULT.into(),
            claude: false,
            files: None,
            painter: None,
            docgen: None,
            extractor: None,
            daily_images: u32::MAX,
            research_budget: RESEARCH_BUDGET,
            busy: Arc::default(),
            live: Arc::default(),
            draining: Arc::default(),
            alerter: None,
            moonshot: None,
        }
    }

    #[must_use]
    pub fn with_model(mut self, model: String) -> Self {
        self.default_model = model;
        self
    }

    #[must_use]
    pub fn with_claude(mut self, claude: bool) -> Self {
        self.claude = claude;
        self
    }

    #[must_use]
    pub fn with_files(mut self, store: Store) -> Self {
        self.files = Some(Arc::new(store));
        self
    }

    #[must_use]
    pub fn with_extractor(mut self, extractor: crate::docs::Extractor) -> Self {
        self.extractor = Some(Arc::new(extractor));
        self
    }

    #[must_use]
    pub fn with_docgen(mut self, docgen: crate::docs::DocGen) -> Self {
        self.docgen = Some(Arc::new(docgen));
        self
    }

    #[must_use]
    pub fn with_painter(mut self, painter: Painter, daily_images: u32) -> Self {
        self.painter = Some(Arc::new(painter));
        self.daily_images = daily_images;
        self
    }

    #[cfg(test)]
    #[must_use]
    pub fn with_research_budget(mut self, budget: std::time::Duration) -> Self {
        self.research_budget = budget;
        self
    }

    #[must_use]
    pub fn with_alerter(mut self, alerter: crate::alert::Alerter) -> Self {
        self.alerter = Some(Arc::new(alerter));
        self
    }

    #[must_use]
    pub fn with_moonshot(mut self, moonshot: Arc<crate::balance::Moonshot>) -> Self {
        self.moonshot = Some(moonshot);
        self
    }

    /// Without this, ghost chats cannot be made.
    #[must_use]
    pub fn with_ghosts(mut self, pool: SqlitePool, files: Option<Store>) -> Self {
        self.ghosts = Some(Ghosts {
            pool,
            files: files.map(Arc::new),
        });
        self
    }

    /// The engine for this chat: as it is, or pointed at the ghost database
    /// and files. `None` for a ghost chat when there are none.
    pub fn for_chat(&self, chat: &str) -> Option<Self> {
        self.place(db::is_ghost(chat))
    }

    pub fn place(&self, ghost: bool) -> Option<Self> {
        if !ghost {
            return Some(self.clone());
        }
        let ghosts = self.ghosts.as_ref()?;
        Some(Self {
            pool: ghosts.pool.clone(),
            files: ghosts.files.clone(),
            ghost: true,
            ..self.clone()
        })
    }

    /// Ghost chats idle for `idle`, and their files. Returns the chats removed.
    pub async fn sweep_ghosts(&self, idle: time::Duration) -> anyhow::Result<u64> {
        let Some(ghosts) = &self.ghosts else {
            return Ok(0);
        };
        let before = (time::OffsetDateTime::now_utc() - idle)
            .format(&time::format_description::well_known::Rfc3339)?;
        let removed = db::sweep_ghosts(&ghosts.pool, &before).await?;
        if let Some(files) = &ghosts.files {
            files.sweep(std::time::Duration::from_secs(60)).await?;
        }
        Ok(removed)
    }

    /// Everything a deleted account left in ghost chats.
    pub async fn forget_ghosts(&self, user: &str) -> anyhow::Result<()> {
        let Some(ghosts) = &self.ghosts else {
            return Ok(());
        };
        let files: Vec<String> =
            sqlx::query_scalar("DELETE FROM files WHERE user_id = ? RETURNING id")
                .bind(user)
                .fetch_all(&ghosts.pool)
                .await?;
        sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(user)
            .execute(&ghosts.pool)
            .await?;
        if let Some(store) = &ghosts.files {
            for id in files {
                store.remove(&id).await?;
            }
        }
        Ok(())
    }

    /// Prefix for image links in responses: the API's public origin, or empty.
    pub fn files_base(&self) -> &str {
        self.files.as_ref().map_or("", |store| store.base())
    }

    fn definitions(&self) -> Vec<ToolDefinition> {
        let mut tools = self.tools.definitions();
        if self.painter.is_some() && self.files.is_some() {
            tools.push(ToolDefinition {
                name: GENERATE_IMAGE.into(),
                description: "Draw a new picture from a description, when the user asks for \
                              an image, illustration, logo, card or similar. Describe it in \
                              detail, in English or the user's language."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": { "prompt": { "type": "string" } },
                    "required": ["prompt"]
                }),
            });
            tools.push(ToolDefinition {
                name: EDIT_IMAGE.into(),
                description: "Change a photo the user sent, or a picture you drew earlier \
                              in this chat, as the prompt says. `image` is its id."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string" },
                        "image": { "type": "string" }
                    },
                    "required": ["prompt", "image"]
                }),
            });
        }
        if self.docgen.is_some() && self.files.is_some() {
            tools.extend(document_definitions());
        }
        if self.ghost {
            return tools;
        }
        tools.push(ToolDefinition {
            name: UPDATE_MEMORY.into(),
            description: "Replace the note you keep about this person with a new full \
                          version. Short, factual, in their language, at most 2000 characters."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": { "memory": { "type": "string" } },
                "required": ["memory"]
            }),
        });
        tools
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

    /// From here on no reply starts; the ones running are left to finish.
    pub fn drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    pub fn is_answering(&self, chat: &str) -> bool {
        self.busy.lock().expect("busy set").contains(chat)
    }

    /// Resolves once no reply is running.
    pub async fn idle(&self) {
        while !self.busy.lock().expect("busy set").is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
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
                    code: None,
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
            images,
            documents,
            ..
        } = ask;
        let lang = *lang;
        let asked = self
            .store_question(&chat.id, content, images, documents)
            .await?;
        let asked_id = asked.id.clone();
        let _ = tx.send(Event::User(asked)).await;

        let mut tried = self.attempt(ask, &asked_id, &ask.model, tx).await?;
        let mut notes = Vec::new();
        while let Ending::Failed(reason) = &tried.ending
            && let Some(backup) = crate::models::backup(&tried.model, self.claude)
            && tried.draft.untouched()
        {
            tracing::warn!(chat = %chat.id, "{} failed, trying {backup}: {reason}", tried.model);
            notes.push(format!("{} failed: {reason}", tried.model));
            tried = self.attempt(ask, &asked_id, backup, tx).await?;
        }
        let spent = self.out_of_allowance(&chat.id, &notes, &tried);
        for note in notes {
            tried.draft.recorder.note(note);
        }
        let failure = |message: String| {
            if spent {
                Event::Error {
                    message: allowance_spent(lang).into(),
                    code: Some("allowance_spent".into()),
                }
            } else {
                Event::Error {
                    message,
                    code: None,
                }
            }
        };
        let Attempt {
            model,
            mut session,
            draft,
            ending,
        } = tried;
        let model = model.as_str();
        let Draft {
            text,
            sources,
            images: drawn,
            files: made,
            mut recorder,
            ..
        } = draft;
        let finished = matches!(ending, Ending::Finished);
        let (text, suggestions) = self
            .finish_text(&text, &sources, lang, model, finished, &mut recorder)
            .await;
        let trace = match &ending {
            Ending::Finished => recorder.finish(TraceEnding::Finished, None),
            Ending::Cancelled => recorder.finish(TraceEnding::Stopped, None),
            Ending::Failed(message) => recorder.finish(TraceEnding::Failed, Some(message.clone())),
        };

        if !text.is_empty()
            || !drawn.is_empty()
            || !made.is_empty()
            || matches!(ending, Ending::Finished)
        {
            let reply = self
                .store_reply(&chat.id, (&text, &sources, suggestions), model, drawn, made)
                .await?;
            if let (Ending::Finished, Some(session)) = (&ending, session.as_mut()) {
                self.save_history(session.as_mut(), &chat.id, &reply.id)
                    .await?;
            }
            self.save_trace(&asked_id, Some(&reply.id), &trace).await?;
            if chat.title == DEFAULT_TITLE {
                let title = title_from(content);
                db::rename_chat(&self.pool, user, &chat.id, &title).await?;
                let _ = tx.send(Event::Title { title }).await;
            }
            if let Ending::Failed(message) = &ending {
                let _ = tx.send(failure(message.clone())).await;
            }
            let _ = tx.send(Event::Done(reply)).await;
        } else {
            self.save_trace(&asked_id, None, &trace).await?;
            if let Ending::Failed(message) = ending {
                let _ = tx.send(failure(message)).await;
            }
        }
        Ok(())
    }

    /// Whether every model in the chain refused for want of money or quota,
    /// with nothing shown. If so, the webhook hears of it.
    fn out_of_allowance(&self, chat: &str, notes: &[String], last: &Attempt) -> bool {
        let last_note = format!("{} failed: {}", last.model, last.ending.reason());
        let spent = last.draft.untouched()
            && matches!(last.ending, Ending::Failed(_))
            && notes
                .iter()
                .chain([&last_note])
                .all(|note| crate::alert::spent(note));
        if spent {
            tracing::error!(chat = %chat, "every model is out of allowance");
            if let Some(alerter) = &self.alerter {
                let mut text = String::from("Dancho is out of allowance: every model refused.");
                for note in notes.iter().chain([&last_note]) {
                    text.push_str("\n- ");
                    text.extend(note.chars().take(300));
                }
                alerter.send(&text);
            }
        }
        spent
    }

    /// One model's go at the reply. A session that cannot be made is a failed
    /// attempt with nothing shown, so the caller may try another model.
    async fn attempt(
        &self,
        ask: &Ask,
        asked: &str,
        model: &str,
        tx: &mpsc::Sender<Event>,
    ) -> anyhow::Result<Attempt> {
        let mut draft = Draft {
            user: ask.user.clone(),
            chat: ask.chat.id.clone(),
            text: String::new(),
            sources: Vec::new(),
            images: Vec::new(),
            files: Vec::new(),
            searches: 0,
            fetches: 0,
            deadline: Instant::now() + self.research_budget,
            timed_out: false,
            recorder: Recorder::start(model),
        };
        let memory = self.memory(&ask.user).await?;
        let prompt = system_prompt(ask.lang, model, memory.as_deref(), ask.sensitive);
        let mut session = match self.sessions.create(model, prompt, self.definitions()) {
            Ok(session) => session,
            Err(error) => {
                return Ok(Attempt {
                    model: model.to_owned(),
                    session: None,
                    draft,
                    ending: Ending::Failed(error.to_string()),
                });
            }
        };
        self.restore(session.as_mut(), &ask.chat.id, asked).await?;
        let input = model_input(&ask.content, &ask.images, &ask.documents, &ask.texts);
        let ending = self
            .run_turns(session.as_mut(), input, ask.lang, tx, &mut draft)
            .await;
        Ok(Attempt {
            model: model.to_owned(),
            session: Some(session),
            draft,
            ending,
        })
    }

    /// The note about this person, or `None` in a ghost chat, which neither
    /// reads nor writes it.
    async fn memory(&self, user: &str) -> anyhow::Result<Option<String>> {
        if self.ghost {
            return Ok(None);
        }
        Ok(Some(db::memory(&self.accounts, user).await?))
    }

    async fn save_trace(
        &self,
        asked: &str,
        reply: Option<&str>,
        trace: &crate::trace::Trace,
    ) -> anyhow::Result<()> {
        if self.ghost {
            return Ok(());
        }
        db::save_trace(&self.pool, asked, reply, trace).await
    }

    /// The stored text: suggestions taken off, stray scripts fixed, citations linked.
    async fn finish_text(
        &self,
        text: &str,
        sources: &[Source],
        lang: Lang,
        model: &str,
        finished: bool,
        recorder: &mut Recorder,
    ) -> (String, Vec<String>) {
        let (text, suggestions) = reply_text::split_suggestions(text);
        let text = if lang == Lang::Bg && finished {
            self.repair_script(model, text, recorder).await
        } else {
            text
        };
        (reply_text::link_citations(&text, sources), suggestions)
    }

    /// Rewrites the lines of a Bulgarian reply that hold words in another
    /// script. Anything short of a clean, line-for-line answer leaves it as it was.
    async fn repair_script(&self, model: &str, text: String, recorder: &mut Recorder) -> String {
        let words = reply_text::foreign_words(&text);
        if words.is_empty() {
            return text;
        }
        let lines = reply_text::lines_with(&text, &words);
        let ask = format!(
            "Words to fix: {}\n\nLines:\n{}",
            words.join(", "),
            lines.join("\n")
        );
        let fixed =
            match tokio::time::timeout(REPAIR_TIMEOUT, self.rewrite(model, ask, recorder)).await {
                Ok(Ok(fixed)) => fixed,
                Ok(Err(error)) => {
                    recorder.note(format!("script repair failed: {error}"));
                    return text;
                }
                Err(_) => {
                    recorder.note("script repair timed out");
                    return text;
                }
            };
        let fixed: Vec<&str> = fixed.lines().filter(|l| !l.trim().is_empty()).collect();
        if fixed.len() != lines.len()
            || fixed
                .iter()
                .any(|l| !reply_text::foreign_words(l).is_empty())
        {
            recorder.note(format!("script repair rejected for: {}", words.join(", ")));
            return text;
        }
        let mut repaired = text.clone();
        for (old, new) in lines.iter().zip(fixed) {
            repaired = repaired.replace(old, new);
        }
        recorder.note(format!(
            "rewrote words in another script: {}",
            words.join(", ")
        ));
        repaired
    }

    async fn rewrite(
        &self,
        model: &str,
        ask: String,
        recorder: &mut Recorder,
    ) -> Result<String, String> {
        let mut session = self
            .sessions
            .create(model, REPAIR_PROMPT.into(), Vec::new())
            .map_err(|e| e.to_string())?;
        let mut stream = session
            .next(TurnInput::User { content: ask })
            .await
            .map_err(|e| e.to_string())?;
        let mut out = String::new();
        while let Some(event) = stream.next().await {
            match event.map_err(|e| e.to_string())? {
                ModelEvent::TextDelta { text } => out.push_str(&text),
                ModelEvent::Usage { usage } => recorder.usage(&usage),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Puts the chat's saved history into a new session, translated when the
    /// chat moves between Qwen and Claude, with the messages it does not cover
    /// added as plain text. A history that will not translate is rebuilt from
    /// the messages alone. `asked` is the question being answered now.
    async fn restore(
        &self,
        session: &mut dyn ModelSession,
        chat: &str,
        asked: &str,
    ) -> anyhow::Result<()> {
        if let Some((saved, through)) = db::load_state(&self.pool, chat).await? {
            let missing = db::transcript_after(&self.pool, chat, through, asked).await?;
            let profile = session.profile().clone();
            let restored = serde_json::from_str::<SessionState>(&saved)
                .map_err(|error| error.to_string())
                .and_then(|state| {
                    dancho_model::fallback::hand_over(&state, &profile).map_err(|e| e.to_string())
                })
                .and_then(|state| restore_with(session, state, &missing));
            match restored {
                Ok(()) => return Ok(()),
                Err(error) => {
                    tracing::warn!(chat = %chat, "rebuilding the model history from the messages: {error}");
                }
            }
        }
        let transcript = db::transcript_after(&self.pool, chat, 0, asked).await?;
        if transcript.is_empty() {
            return Ok(());
        }
        let restored = session
            .export_state()
            .map_err(|e| e.to_string())
            .and_then(|mut fresh| {
                fresh.payload = json!([]);
                restore_with(session, fresh, &transcript)
            });
        if let Err(error) = restored {
            tracing::warn!(chat = %chat, "starting the model history afresh: {error}");
        }
        Ok(())
    }

    /// The question as a message, with its photos and documents linked to it.
    async fn store_question(
        &self,
        chat: &str,
        content: &str,
        images: &[Attachment],
        documents: &[DocumentIn],
    ) -> anyhow::Result<Message> {
        let mut asked = db::add_message(&self.pool, chat, "user", content, &[], None).await?;
        let attached: Vec<ImageRef> = images.iter().map(|a| a.image.clone()).collect();
        let mut linked = attached.clone();
        linked.extend(documents.iter().map(|d| ImageRef {
            id: d.file.id.clone(),
            url: d.file.url.clone(),
        }));
        db::link_images(&self.pool, &asked.id, &linked).await?;
        asked.images = attached;
        asked.files = documents.iter().map(|d| d.file.clone()).collect();
        Ok(asked)
    }

    /// The reply as a message, with what it drew and made linked to it.
    async fn store_reply(
        &self,
        chat: &str,
        (text, sources, suggestions): (&str, &[Source], Vec<String>),
        model: &str,
        drawn: Vec<ImageRef>,
        made: Vec<FileRef>,
    ) -> anyhow::Result<Message> {
        let mut reply =
            db::add_message(&self.pool, chat, "assistant", text, sources, Some(model)).await?;
        db::set_suggestions(&self.pool, &reply.id, &suggestions).await?;
        reply.suggestions = suggestions;
        let mut linked = drawn.clone();
        linked.extend(made.iter().map(|f| ImageRef {
            id: f.id.clone(),
            url: f.url.clone(),
        }));
        db::link_images(&self.pool, &reply.id, &linked).await?;
        reply.images = drawn;
        reply.files = made;
        Ok(reply)
    }

    /// Only a finished reply's history is kept: a stopped one would leave the
    /// model mid-thought. `restore` adds the others back as text.
    async fn save_history(
        &self,
        session: &mut dyn ModelSession,
        chat: &str,
        reply: &str,
    ) -> anyhow::Result<()> {
        let _ = session.elide_tool_results(KEEP_RECENT_RESULTS);
        match session.export_state() {
            Ok(state) => {
                db::save_state(&self.pool, chat, &serde_json::to_string(&state)?, reply).await?;
            }
            Err(error) => tracing::warn!(chat = %chat, "history not saved: {error}"),
        }
        Ok(())
    }

    async fn run_turns(
        &self,
        session: &mut dyn ModelSession,
        mut input: TurnInput,
        lang: Lang,
        tx: &mpsc::Sender<Event>,
        draft: &mut Draft,
    ) -> Ending {
        // What the model says before it searches is its plan, not the answer, so it
        // is shown while it works but not kept, unless the answer turns out empty.
        let mut narration = String::new();
        for round in 0..=MAX_TOOL_ROUNDS {
            // Stop closes `tx`; a model thinking in silence must still hear it.
            let mut stream = tokio::select! {
                next = session.next(input) => match next {
                    Ok(stream) => stream,
                    Err(error) => return Ending::Failed(error.to_string()),
                },
                () = tx.closed() => return Ending::Cancelled,
            };
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut stop = None;
            let round_start = draft.text.len();
            // Text from before a tool call and the answer after it are separate paragraphs.
            let mut needs_break = !draft.text.is_empty();
            loop {
                let event = tokio::select! {
                    event = stream.next() => event,
                    () = tx.closed() => return Ending::Cancelled,
                };
                let Some(event) = event else { break };
                let event = match event {
                    Ok(event) => event,
                    Err(error) => return Ending::Failed(error.to_string()),
                };
                let sent = match event {
                    ModelEvent::TextDelta { text: mut delta } => {
                        if needs_break && !delta.trim().is_empty() {
                            needs_break = false;
                            let gap = if draft.text.ends_with("\n\n") {
                                ""
                            } else if draft.text.ends_with('\n') {
                                "\n"
                            } else {
                                "\n\n"
                            };
                            delta.insert_str(0, gap);
                        }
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
                if draft.text.trim().is_empty() {
                    draft.text = std::mem::take(&mut narration);
                }
                return match stop {
                    Some(StopReason::Refusal) => Ending::Failed("the model refused".into()),
                    _ => Ending::Finished,
                };
            }
            if calls
                .iter()
                .all(|c| matches!(c.name.as_str(), tools::SEARCH | tools::FETCH))
            {
                let said = draft.text.split_off(round_start);
                if !said.trim().is_empty() {
                    draft
                        .recorder
                        .note(format!("dropped text written before a search: {said}"));
                    narration = said;
                }
            }
            if round == MAX_TOOL_ROUNDS {
                return Ending::Failed(format!("stopped after {MAX_TOOL_ROUNDS} rounds of tools"));
            }
            match self
                .run_tools(&calls, lang, tx, draft, round + 1 == MAX_TOOL_ROUNDS)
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
        draft: &mut Draft,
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
        let late = draft.out_of_time();
        let refused = refusals(calls, draft, late);
        let (user, chat) = (draft.user.as_str(), draft.chat.as_str());
        let drawn: Vec<String> = draft.images.iter().map(|i| i.id.clone()).collect();
        let outcomes = join_all(calls.iter().zip(refused).map(|(call, refused)| {
            let drawn = &drawn;
            async move {
                let started = Instant::now();
                let outcome = if let Some(reason) = refused {
                    Outcome::Tool(tools::Raw::Failed(reason.into()))
                } else {
                    self.run_one(call, user, chat, drawn, lang).await
                };
                (outcome, started.elapsed())
            }
        }))
        .await;
        let out_of_time = draft.out_of_time();
        let mut results = Vec::with_capacity(calls.len());
        for (call, (outcome, took)) in calls.iter().zip(outcomes) {
            let mut made = None;
            let mut remembered = None;
            let (mut done, image) = match outcome {
                Outcome::Tool(raw) => (tools::finish(raw, &mut draft.sources, lang), None),
                Outcome::Image(result) => image_done(call, result, lang),
                Outcome::Memory(result) => {
                    let (done, note) = memory_done(result, lang);
                    remembered = note;
                    (done, None)
                }
                Outcome::File(result) => {
                    let (done, file) = file_done(result, lang);
                    made = file;
                    (done, None)
                }
            };
            if last_round || out_of_time {
                done.output.content.push_str(
                    "\n\n[No more tool calls are available for this reply. Answer now with what you have.]",
                );
            }
            // Recorded before anything is sent, so a browser that leaves mid-round
            // does not take the record with it.
            draft.recorder.tool(ToolTrace {
                id: call.id.clone(),
                name: call.name.clone(),
                input: call.arguments.clone(),
                ok: !done.output.is_error,
                summary: done.summary.clone(),
                output: done.output.content.clone(),
                duration_ms: crate::trace::millis(took),
            });
            if let Some(memory) = remembered {
                tx.send(Event::Memory { memory }).await.ok()?;
            }
            if let Some(file) = made {
                draft.files.push(file.clone());
                tx.send(Event::File(file)).await.ok()?;
            }
            if let Some((image, prompt)) = image {
                draft.images.push(image.clone());
                tx.send(Event::Image {
                    id: image.id,
                    url: image.url,
                    prompt,
                })
                .await
                .ok()?;
            }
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

    async fn run_one(
        &self,
        call: &ToolCall,
        user: &str,
        chat: &str,
        drawn: &[String],
        lang: Lang,
    ) -> Outcome {
        if matches!(call.name.as_str(), GENERATE_IMAGE | EDIT_IMAGE) {
            Outcome::Image(self.image_tool(call, user, chat, drawn).await)
        } else if call.name == UPDATE_MEMORY {
            Outcome::Memory(self.memory_tool(call, user).await)
        } else if matches!(call.name.as_str(), MAKE_DOCUMENT | MAKE_SLIDES) {
            Outcome::File(self.document_tool(call, user, chat, drawn).await)
        } else {
            Outcome::Tool(self.tools.run(call, lang).await)
        }
    }

    /// Draws or edits one picture, stores it, and spends one from the allowance.
    async fn image_tool(
        &self,
        call: &ToolCall,
        user: &str,
        chat: &str,
        drawn: &[String],
    ) -> Result<(ImageRef, String), String> {
        let (Some(painter), Some(files)) = (&self.painter, &self.files) else {
            return Err("drawing is not available".into());
        };
        let prompt = call.arguments["prompt"].as_str().unwrap_or_default().trim();
        if prompt.is_empty() || prompt.chars().count() > MAX_IMAGE_PROMPT {
            return Err(format!("a prompt is 1 to {MAX_IMAGE_PROMPT} characters"));
        }
        let source = if call.name == EDIT_IMAGE {
            let id = call.arguments["image"].as_str().unwrap_or_default();
            Some(self.editable(files, user, chat, drawn, id).await?)
        } else {
            None
        };
        let allowed = crate::auth::take_image(&self.accounts, user, self.daily_images)
            .await
            .map_err(|e| e.to_string())?;
        if !allowed {
            return Err(format!(
                "today's allowance of {} images is used up; it resets at midnight UTC",
                self.daily_images
            ));
        }
        let bytes = match painter.paint(prompt, source.as_deref()).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = crate::auth::give_back_image(&self.accounts, user).await;
                return Err(error.to_string());
            }
        };
        let image = files
            .save(user, "generated", "image/png", &bytes, Some(prompt))
            .await
            .map_err(|e| e.to_string())?;
        Ok((image, prompt.to_owned()))
    }

    /// A data URL for an image this person may edit here: one they sent in this
    /// chat, or one drawn in this chat or in this reply.
    async fn editable(
        &self,
        files: &Store,
        user: &str,
        chat: &str,
        drawn: &[String],
        id: &str,
    ) -> Result<String, String> {
        let file = self.image_in_chat(files, user, chat, drawn, id).await?;
        Ok(crate::images::data_url(&file.media_type, &file.bytes))
    }

    /// An image this person may use here: one they sent in this chat, or one
    /// drawn in this chat or in this reply. Documents never, only pictures.
    async fn image_in_chat(
        &self,
        files: &Store,
        user: &str,
        chat: &str,
        drawn: &[String],
        id: &str,
    ) -> Result<crate::images::StoredFile, String> {
        let in_chat: Option<String> = sqlx::query_scalar(
            "SELECT mi.file_id FROM message_images mi JOIN messages m ON m.id = mi.message_id \
             WHERE m.chat_id = ? AND mi.file_id = ?",
        )
        .bind(chat)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        if in_chat.is_none() && !drawn.iter().any(|d| d == id) {
            return Err(format!("there is no image {id} in this chat"));
        }
        let file = files
            .load(id)
            .await
            .map_err(|e| e.to_string())?
            .filter(|file| file.user_id == user && file.media_type.starts_with("image/"))
            .ok_or_else(|| format!("there is no image {id} in this chat"))?;
        Ok(file)
    }

    async fn memory_tool(&self, call: &ToolCall, user: &str) -> Result<String, String> {
        if self.ghost {
            return Err("nothing is remembered from a ghost chat".into());
        }
        let note = call.arguments["memory"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if note.chars().count() > MAX_MEMORY_CHARS {
            return Err(format!(
                "the note is over {MAX_MEMORY_CHARS} characters; keep only what matters"
            ));
        }
        db::set_memory(&self.accounts, user, &note)
            .await
            .map_err(|e| e.to_string())?;
        Ok(note)
    }

    /// Builds a document or a deck from the model's outline, with any pictures
    /// it names checked and handed over by path.
    async fn document_tool(
        &self,
        call: &ToolCall,
        user: &str,
        chat: &str,
        drawn: &[String],
    ) -> Result<FileRef, String> {
        let (Some(docgen), Some(files)) = (&self.docgen, &self.files) else {
            return Err("documents are not available".into());
        };
        let slides = call.name == MAKE_SLIDES;
        let mut spec = call.arguments.clone();
        if spec.to_string().len() > MAX_OUTLINE_BYTES {
            return Err("the outline is too long; make it shorter".into());
        }
        let title = spec["title"].as_str().unwrap_or_default().trim().to_owned();
        if title.is_empty() {
            return Err("a title is needed".into());
        }
        let (list, image_key, limit) = if slides {
            ("slides", "image_path", MAX_SLIDES)
        } else {
            ("blocks", "path", MAX_BLOCKS)
        };
        let Some(items) = spec[list].as_array_mut() else {
            return Err(format!("`{list}` must be a list"));
        };
        if items.is_empty() || items.len() > limit {
            return Err(format!("`{list}` holds 1 to {limit} entries"));
        }
        for item in items.iter_mut() {
            if let Some(id) = item["image"].as_str().map(str::to_owned) {
                self.image_in_chat(files, user, chat, drawn, &id).await?;
                item[image_key] = json!(files.path(&id).to_string_lossy());
            }
        }
        spec["kind"] = json!(if slides { "pptx" } else { "docx" });
        let media_type = if slides {
            crate::docs::PPTX
        } else {
            crate::docs::DOCX
        };
        let bytes = docgen.build(&spec).await.map_err(|e| e.to_string())?;
        let saved = files
            .save(user, "generated", media_type, &bytes, Some(&title))
            .await
            .map_err(|e| e.to_string())?;
        Ok(FileRef {
            name: crate::docs::filename(&title, media_type),
            media_type: media_type.to_owned(),
            id: saved.id,
            url: saved.url,
        })
    }
}

/// Restores `state` with `messages` added at its end, each question followed
/// by its answer, or by a stand-in where none was kept.
fn restore_with(
    session: &mut dyn ModelSession,
    mut state: SessionState,
    messages: &[(String, String)],
) -> Result<(), String> {
    let mut turns: Vec<(&str, &str)> = Vec::new();
    for (role, content) in messages {
        if role == "user" && turns.last().is_some_and(|(last, _)| *last == "user") {
            turns.push(("assistant", "(no reply)"));
        }
        let text = if content.trim().is_empty() {
            "(no text)"
        } else {
            content
        };
        turns.push((role, text));
    }
    if turns.last().is_some_and(|(last, _)| *last == "user") {
        turns.push(("assistant", "(no reply)"));
    }
    let history = state
        .payload
        .as_array_mut()
        .ok_or("the saved history is not a list")?;
    for (role, text) in turns {
        history.push(match state.provider {
            ProviderKind::Qwen => json!({ "role": role, "content": text }),
            ProviderKind::Anthropic => {
                json!({ "role": role, "content": [{ "type": "text", "text": text }] })
            }
            ProviderKind::OpenAi => return Err("an OpenAI history cannot take messages".into()),
        });
    }
    session.restore_state(&state).map_err(|e| e.to_string())
}

/// What the model is sent for this message: the text, and any photos with
/// their ids, so it can name one to `edit_image`.
fn model_input(
    content: &str,
    images: &[Attachment],
    documents: &[DocumentIn],
    texts: &[TextIn],
) -> TurnInput {
    use std::fmt::Write as _;

    let mut content = content.to_owned();
    for TextIn { name, text } in texts {
        let _ = write!(
            content,
            "\n\n[File attached: {name}]\n{text}\n[End of {name}]"
        );
    }
    for doc in documents {
        let name = &doc.file.name;
        match &doc.text {
            Ok(text) if !text.trim().is_empty() => {
                let cut = if doc.cut {
                    " The file is longer; this is its beginning."
                } else {
                    ""
                };
                let _ = write!(
                    content,
                    "\n\n[File attached: {name}.{cut}]\n{text}\n[End of {name}]"
                );
            }
            Ok(_) => {
                let _ = write!(
                    content,
                    "\n\n[File attached: {name}. It has no text to read, so it is probably a scan. \
                 Ask the person to send photos of the pages instead.]"
                );
            }
            Err(error) => {
                let _ = write!(
                    content,
                    "\n\n[File attached: {name}. It could not be read: {error}]"
                );
            }
        }
    }
    let content = content.as_str();
    if images.is_empty() {
        return TurnInput::User {
            content: content.to_owned(),
        };
    }
    let ids: Vec<&str> = images.iter().map(|a| a.image.id.as_str()).collect();
    TurnInput::UserWithImages {
        content: format!(
            "{content}\n\n[Photos attached, by id: {}. `edit_image` can take one.]",
            ids.join(", ")
        ),
        images: images
            .iter()
            .map(|a| dancho_protocol::Image {
                media_type: a.media_type.clone(),
                data: base64::engine::general_purpose::STANDARD.encode(&a.bytes),
            })
            .collect(),
    }
}

/// Why each call is refused, if it is: past the reply's searches or page
/// reads, which are counted here, or past its time for them.
fn refusals(calls: &[ToolCall], draft: &mut Draft, late: bool) -> Vec<Option<&'static str>> {
    calls
        .iter()
        .map(|call| {
            let over = match call.name.as_str() {
                tools::SEARCH => {
                    draft.searches += 1;
                    draft.searches > MAX_SEARCHES
                }
                tools::FETCH => {
                    draft.fetches += 1;
                    draft.fetches > MAX_FETCHES
                }
                _ => return None,
            };
            if late {
                Some("no time is left for these in this reply; answer with what you have")
            } else {
                over.then_some("no more of these for this reply; answer with what you have")
            }
        })
        .collect()
}

enum Outcome {
    Tool(tools::Raw),
    Image(Result<(ImageRef, String), String>),
    File(Result<FileRef, String>),
    Memory(Result<String, String>),
}

fn memory_done(result: Result<String, String>, lang: Lang) -> (tools::Done, Option<String>) {
    match result {
        Ok(note) => (
            tools::Done {
                output: dancho_protocol::ToolOutput::success("The note is saved."),
                summary: lang.remembered(),
                new_sources: Vec::new(),
            },
            Some(note),
        ),
        Err(message) => (
            tools::Done {
                summary: message.clone(),
                output: dancho_protocol::ToolOutput::error(message),
                new_sources: Vec::new(),
            },
            None,
        ),
    }
}

fn file_done(result: Result<FileRef, String>, lang: Lang) -> (tools::Done, Option<FileRef>) {
    match result {
        Ok(file) => (
            tools::Done {
                output: dancho_protocol::ToolOutput::success(format!(
                    "{} is ready and shown to the user as a download in your reply. Say a \
                     line about what is in it; do not paste a link.",
                    file.name
                )),
                summary: lang.made(&file.name),
                new_sources: Vec::new(),
            },
            Some(file),
        ),
        Err(message) => (
            tools::Done {
                summary: message.clone(),
                output: dancho_protocol::ToolOutput::error(message),
                new_sources: Vec::new(),
            },
            None,
        ),
    }
}

fn document_definitions() -> [ToolDefinition; 2] {
    let image = json!({ "type": "string", "description": "id of a photo the user sent or a picture drawn in this chat" });
    [
        ToolDefinition {
            name: MAKE_DOCUMENT.into(),
            description: "Make a Word document (.docx) the user can download: a letter, CV, \
                          plan, recipe card, report, essay. Write the whole content here, in \
                          the user's language. Text may use **bold** and *italic*."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "blocks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "type": { "type": "string", "enum": ["heading", "paragraph", "bullets", "numbered", "table", "image"] },
                                "text": { "type": "string" },
                                "level": { "type": "integer", "minimum": 1, "maximum": 3 },
                                "items": { "type": "array", "items": { "type": "string" } },
                                "rows": { "type": "array", "items": { "type": "array", "items": { "type": "string" } } },
                                "image": image,
                                "caption": { "type": "string" }
                            },
                            "required": ["type"]
                        }
                    }
                },
                "required": ["title", "blocks"]
            }),
        },
        ToolDefinition {
            name: MAKE_SLIDES.into(),
            description: "Make a PowerPoint presentation (.pptx) the user can download. A \
                          title slide, then one entry per slide: a short title, 3 to 6 short \
                          bullets, optional speaker notes and an optional picture. Draw \
                          pictures first with generate_image if the deck should have them."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "subtitle": { "type": "string" },
                    "slides": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "bullets": { "type": "array", "items": { "type": "string" } },
                                "notes": { "type": "string" },
                                "image": image
                            },
                            "required": ["title"]
                        }
                    }
                },
                "required": ["title", "slides"]
            }),
        },
    ]
}

fn image_done(
    call: &ToolCall,
    result: Result<(ImageRef, String), String>,
    lang: Lang,
) -> (tools::Done, Option<(ImageRef, String)>) {
    match result {
        Ok((image, prompt)) => (
            tools::Done {
                output: dancho_protocol::ToolOutput::success(format!(
                    "Image {} is drawn and already shown to the user in your reply. Say a \
                     line about it if useful; do not paste a link to it.",
                    image.id
                )),
                summary: lang.drew(call.name == EDIT_IMAGE),
                new_sources: Vec::new(),
            },
            Some((image, prompt)),
        ),
        Err(message) => (
            tools::Done {
                summary: message.clone(),
                output: dancho_protocol::ToolOutput::error(message),
                new_sources: Vec::new(),
            },
            None,
        ),
    }
}

fn system_prompt(lang: Lang, model: &str, memory: Option<&str>, sensitive: bool) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    let mut remembering = match memory.map(str::trim) {
        None => GHOST_RULE.to_owned(),
        Some(memory) => {
            let known = if memory.is_empty() {
                "nothing yet".to_owned()
            } else {
                format!("\n<memory>\n{memory}\n</memory>")
            };
            format!(
                "What you remember about this person, a note they can see and edit: {known}\n{MEMORY_RULE}"
            )
        }
    };
    if sensitive {
        remembering.push_str("\n\n");
        remembering.push_str(SENSITIVE_RULE);
    }
    format!(
        "You are Dancho, a helpful, direct and knowledgeable assistant for everyday questions, \
         set up by Petko for his family; if asked who made or created you, say so. This reply is \
         written by the model {model}; name it or its maker only if asked which model or company \
         is behind you. If asked how you compare with other assistants, say plainly what you are \
         and do not praise yourself or make claims about other products that you have not \
         checked. Today's date is {today} (UTC).\n\n\
         Use web_search whenever the answer could depend on current or checkable information: \
         news, prices, opening hours, schedules, people, products, laws, sports, weather, or \
         anything after your training. Search again with a better query if the first results \
         are weak. Use web_fetch to read a page when the snippets are not enough or the user \
         gives a link. Do not search for things you can answer reliably from general knowledge. \
         Make independent searches together in one step rather than one after another; a reply \
         may search at most six times. When a search needs details the person has not given, \
         such as dates, where they leave from or how many are going, search on a sensible \
         default (from where they live or else Sofia, the month they named, two adults), say \
         what you assumed, and ask your question at the end, not instead of searching.\n\n\
         Prices, dates, timetables and availability are always searched for, in follow-up \
         questions too: never carry them over from memory or from an earlier answer as if \
         checked. When a plan or budget rests on figures you could not check, say which. A \
         table described as ranked or sorted must be in that order, totals must agree with \
         their parts and with each other, and a cell that would say only \"low price\" gets \
         the price or is left out.\n\n\
         When you use search results or a page you read, cite them inline as Markdown links \
         with their numbers, like [1](https://example.com), right after the claim they \
         support. A page you read has a number too: it is at the start of the page's text. \
         Never invent a source or a number.\n\n\
         If the person refers to something you cannot see in this conversation, say that you \
         cannot see it and ask them to say it again; never guess what it was about.\n\n\
         {}\n\n\
         People read this on a phone. Answer the question first, in a few short paragraphs \
         or a list; use at most one table unless asked for more, and few emoji or none. \
         Be concise unless the user asks for depth, but give a lookup the figures a person \
         would want next: weather with the date and the high and low, an election with turnout \
         and votes or shares, a recipe with every step and amount.\n\n\
         When you need something from the person to go further, or there are obvious next \
         steps, end the reply with one line listing two to four short replies they could tap, \
         in their language, like <suggestions>Only there | Return trip | Any airport</suggestions>. \
         Each is what the person would say, at most a few words. Leave it out otherwise.\n\n\
         {remembering}",
        lang.reply_rule()
    )
}

const MEMORY_RULE: &str = "When they tell you something lasting about themselves that would help \
     later (where they live, family, diet, interests, how they like answers), call update_memory \
     with the whole note rewritten to include it, short and factual, and say in a few words that \
     you will remember. If they ask you to forget something, rewrite the note without it. Do not \
     store passwords, card or ID numbers, health or other sensitive details unless they ask you to.";

const SENSITIVE_RULE: &str = "Private details in this chat, such as email addresses, IBANs, \
     card, phone and personal ID numbers, were replaced in the person's browser with stand-ins \
     like EMAIL_1, IBAN_2 or PHONE_1 before reaching you, and their browser puts the real values \
     back into your reply. Use a stand-in exactly as written wherever you mean that detail, never \
     guess what it stands for, and never search the web for one.";

const GHOST_RULE: &str = "This is a ghost chat: it is not saved to the person's history, the \
     operator cannot see it, and it is deleted when they leave. You know nothing about them from \
     earlier chats and remember nothing from this one. If asked to remember something, say that \
     a ghost chat cannot.";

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

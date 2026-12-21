mod admin;
mod agents;
mod alert;
mod api;
mod audit;
mod auth;
mod balance;
mod canvas;
mod chat;
mod chorus;
mod claims;
mod config;
mod cover;
mod db;
mod diary;
mod disk;
mod docs;
mod figures;
mod filing;
mod google;
mod help;
mod images;
mod ingest;
mod lang;
mod live;
mod models;
mod numerals;
mod prices;
mod projects;
mod push;
mod queue;
mod quotes;
mod race;
mod recording;
mod reply_text;
mod report;
mod rerank;
mod retrieve;
mod routing;
mod search;
mod sources;
mod steps;
mod study;
mod summary;
mod tools;
mod trace;
mod unzip;
mod vision;
mod voice;

#[cfg(test)]
mod tests;

/// The release, bumped on every deploy, and the commit it was built from.
pub const VERSION: &str = env!("DANCHO_WEB_VERSION");
pub const COMMIT: &str = env!("DANCHO_WEB_COMMIT");

use std::sync::Arc;

use anyhow::Context;
use dancho_model::ModelError;
use dancho_model::ModelSession;
use dancho_model::anthropic::AnthropicConfig;
use dancho_model::anthropic::AnthropicSession;
use dancho_model::qwen::QwenConfig;
use dancho_model::qwen::QwenSession;
use dancho_protocol::ProviderKind;
use dancho_protocol::ReasoningEffort;
use dancho_protocol::ToolDefinition;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::chat::Engine;
use crate::chat::SessionFactory;
use crate::chat::SystemPrompt;
use crate::config::Auth;
use crate::config::Config;
use crate::tools::Tools;
use crate::tools::search::Serper;

struct Sessions {
    api_base: String,
    api_key: Option<String>,
    anthropic_key: Option<String>,
    moonshot_key: Option<String>,
    deepseek_key: Option<String>,
    ultra_model: String,
    ultra_effort: ReasoningEffort,
}

impl Sessions {
    fn new(config: &Config) -> Self {
        Self {
            api_base: config.api_base.clone(),
            api_key: config.qwen_api_key.clone(),
            anthropic_key: config.anthropic_api_key.clone(),
            moonshot_key: config.moonshot_api_key.clone(),
            deepseek_key: config.deepseek_api_key.clone(),
            ultra_model: config.ultra_model.clone(),
            ultra_effort: config.ultra_effort,
        }
    }
}

impl SessionFactory for Sessions {
    fn ultra_settings(&self) -> (&str, ReasoningEffort) {
        (&self.ultra_model, self.ultra_effort)
    }

    fn create(
        &self,
        model: &str,
        system_prompt: SystemPrompt,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        self.open(model, system_prompt, tools, (false, false))
    }

    fn create_plain(
        &self,
        model: &str,
        system_prompt: SystemPrompt,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        self.open(model, system_prompt, tools, (false, true))
    }

    fn create_for_call(
        &self,
        model: &str,
        system_prompt: SystemPrompt,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        self.open(model, system_prompt, tools, (true, false))
    }
}

/// Reasoning for the Kimi chat models. Ultra thinks as configured; Normal
/// writing that needs no tools skips thinking, which otherwise ran to minutes
/// before the first word (#455); every other turn keeps Low.
fn chat_effort(
    model: &str,
    ultra_effort: ReasoningEffort,
    quick: bool,
    plain: bool,
) -> ReasoningEffort {
    if model == models::KIMI_ULTRA && !quick {
        ultra_effort
    } else if model == models::KIMI && !quick && plain {
        ReasoningEffort::None
    } else {
        ReasoningEffort::Low
    }
}

impl Sessions {
    fn open(
        &self,
        model: &str,
        system_prompt: SystemPrompt,
        tools: Vec<ToolDefinition>,
        (quick, plain): (bool, bool),
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        let profile = models::profile(model)
            .ok_or_else(|| ModelError::Configuration(format!("unknown model {model}")))?;
        if profile.provider == ProviderKind::Anthropic {
            let key = self
                .anthropic_key
                .clone()
                .ok_or_else(|| ModelError::Configuration("ANTHROPIC_API_KEY is not set".into()))?;
            let mut config = AnthropicConfig::new(key, profile);
            // The adapter's own default is a chat-sized cap. A project chat
            // asks for the catalogue cap, up to a ceiling, so a long report
            // is less often cut off. Models that publish no cap are left
            // alone; a length stop is continued instead.
            if !quick
                && (system_prompt.long
                    || system_prompt
                        .text
                        .contains("This chat is in the person's project"))
                && let Some(tokens) = models::long_output_tokens(model)
            {
                config.max_output_tokens = tokens;
            }
            let mut text = system_prompt.text;
            config.system_prompt = text.split_off(system_prompt.stable);
            config.system_prefix = text;
            config.tools = tools;
            // Chat rarely repays more; every level up costs real money here.
            // Light and calls are meant to be quick.
            config.effort =
                system_prompt
                    .effort
                    .unwrap_or(if quick || model == "claude-haiku-5.5" {
                        ReasoningEffort::Low
                    } else {
                        ReasoningEffort::Medium
                    });
            return Ok(Box::new(AnthropicSession::new(config)?));
        }
        let mut config =
            if model == models::KIMI || model == models::KIMI_ULTRA {
                let key = self.moonshot_key.clone().ok_or_else(|| {
                    ModelError::Configuration("MOONSHOT_API_KEY is not set".into())
                })?;
                let ultra = model == models::KIMI_ULTRA;
                let mut profile = profile;
                profile.provider_model = if ultra {
                    self.ultra_model.clone()
                } else {
                    models::KIMI_HIGHSPEED.into()
                };
                let mut config = QwenConfig::new(models::MOONSHOT_API_BASE, profile);
                config.api_key = Some(key);
                // Low halves a reply (15 s against 28-34 s measured); chat rarely needs more.
                config.reasoning_effort = Some(chat_effort(model, self.ultra_effort, quick, plain));
                config
            } else if model == models::DEEPSEEK {
                let key = self.deepseek_key.clone().ok_or_else(|| {
                    ModelError::Configuration("DEEPSEEK_API_KEY is not set".into())
                })?;
                let mut config = QwenConfig::new(models::DEEPSEEK_API_BASE, profile);
                config.api_key = Some(key);
                config.reasoning_effort = Some(ReasoningEffort::Low);
                config
            } else {
                let key = self
                    .api_key
                    .clone()
                    .ok_or_else(|| ModelError::Configuration("QWEN_API_KEY is not set".into()))?;
                let mut config = QwenConfig::new(&self.api_base, profile);
                config.api_key = Some(key);
                config
            };
        if let Some(effort) = system_prompt.effort {
            config.reasoning_effort = Some(effort);
        }
        config.system_prompt = system_prompt.text;
        config.tools = tools;
        Ok(Box::new(QwenSession::new(config)?))
    }
}

#[allow(clippy::too_many_lines)]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=info".into()),
        )
        .init();

    let config = Config::from_env()?;
    let pool = db::open(&config.database)
        .await
        .with_context(|| format!("opening {}", config.database))?;
    if config.serper_api_key.is_none() {
        tracing::warn!("SERPER_API_KEY is not set: web_search is off");
    }
    let tools = tools_from(&config);
    let offer = models::Offer {
        claude: config.anthropic_api_key.is_some() && !config.proofread.only,
        qwen: config.qwen_api_key.is_some(),
        moonshot: config.moonshot_api_key.is_some(),
        deepseek: config.deepseek_api_key.is_some(),
    };
    if !models::is_offered(&config.model, &config.model, offer) {
        anyhow::bail!(
            "DANCHO_WEB_MODEL={} is not one of the offered models",
            config.model
        );
    }
    let sessions = Arc::new(Sessions::new(&config));
    let files = images::Store::new(config.files_dir(), pool.clone(), config.public_url.clone())?;
    let interrupted = crate::trace::Recorder::start("").finish(
        crate::trace::Ending::Failed,
        Some("the server stopped before the reply was finished".into()),
    );
    let marked = db::mark_interrupted(&pool, &serde_json::to_string(&interrupted)?).await?;
    if marked > 0 {
        tracing::warn!(marked, "questions left unanswered by an earlier stop");
    }
    let swept = files.sweep(std::time::Duration::ZERO).await?;
    let dropped = files.sweep_incomplete().await?;
    if swept > 0 || dropped > 0 {
        tracing::info!(swept, dropped, "removed files that were no longer kept");
    }
    let (ghosts, ghost_files) = ghosts(&config).await?;
    let cors = match &config.auth {
        Auth::Password(password) => Some(cors(&password.app_url)?),
        Auth::Dev => {
            tracing::warn!("DANCHO_WEB_DEV_AUTH: everyone is the local user, with no sign-in");
            None
        }
    };
    let engine = assemble(
        &config,
        pool,
        tools,
        sessions,
        files,
        (ghosts, ghost_files),
        offer,
    );
    tokio::spawn(sweep_ghosts(engine.clone()));
    embed_pending(&engine);
    let app = api::router(engine.clone())
        .layer(tower::util::option_layer(cors))
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .with_context(|| format!("binding {}", config.addr))?;
    tracing::info!(addr = %config.addr, model = %config.model, "dancho web is listening");
    let stopping = Arc::new(tokio::sync::Notify::new());
    let server = axum::serve(listener, app).with_graceful_shutdown({
        let (engine, stopping) = (engine.clone(), stopping.clone());
        async move {
            stop_signal().await;
            tracing::info!("stopping: no new replies, waiting for the running ones");
            engine.drain();
            stopping.notify_one();
        }
    });
    // A reply whose browser has gone holds no connection, so the server can
    // return while it still runs: wait on the engine too, within the deadline.
    let finished = async {
        server.await?;
        engine.idle().await;
        anyhow::Ok(())
    };
    let deadline = async {
        stopping.notified().await;
        tokio::time::sleep(DRAIN_DEADLINE).await;
    };
    tokio::select! {
        result = finished => result?,
        () = deadline => tracing::warn!("stopped with replies still running"),
    }
    Ok(())
}

/// Files read before a deploy are summarised one this far apart.
const SUMMARY_BACKFILL_GAP: std::time::Duration = std::time::Duration::from_secs(10);

fn assemble(
    config: &Config,
    pool: sqlx::SqlitePool,
    tools: Tools,
    sessions: Arc<dyn SessionFactory>,
    files: images::Store,
    ghosts: (sqlx::SqlitePool, images::Store),
    offer: models::Offer,
) -> Engine {
    let (ghosts, ghost_files) = ghosts;
    let engine = Engine::new(pool, tools, sessions)
        .with_auth(config.auth.clone(), config.daily_limit)
        .with_admins(config.admins.clone())
        .with_audit(config.audit_token.clone(), config.audit_salt.clone())
        .with_model(config.model.clone())
        .with_research_cap(config.research_cap)
        .with_offer(offer)
        .with_files(files)
        .with_summaries(SUMMARY_BACKFILL_GAP)
        .with_ghosts(ghosts, Some(ghost_files))
        .with_embeddings(
            retrieve::Embeddings::from_config(
                config.embed,
                config.qwen_api_key.clone(),
                config.gemini_api_key.clone(),
                &config.api_base,
                &config.embed_model,
                config.embed_dims,
            )
            .map(|e| match config.rerank {
                Some(rerank::Choice::Qwen) => e,
                _ => e.without_rerank(),
            }),
        )
        .with_reranker(match config.rerank {
            Some(rerank::Choice::Anthropic) => config
                .anthropic_api_key
                .clone()
                .map(rerank::Reranker::anthropic),
            Some(rerank::Choice::DeepSeek) => config
                .deepseek_api_key
                .clone()
                .map(rerank::Reranker::deepseek),
            _ => None,
        });
    let engine = with_alerts(engine, config);
    let engine = if config.anthropic_api_key.is_some() {
        engine.with_proofreader(&config.proofread.model)
    } else {
        engine
    };
    let engine = with_painter(engine, config);
    let engine = match vision::Vision::choose(
        config.vision.as_deref(),
        config
            .anthropic_api_key
            .clone()
            .filter(|_| !config.proofread.only),
        config.deepseek_api_key.clone(),
        config.gemini_api_key.clone(),
        config.vision_model.clone(),
        config.vision_limits,
    ) {
        Ok(Some(vision)) => {
            tracing::info!(
                model = vision.model(),
                "project pages are looked at by a vision model"
            );
            engine.with_vision(vision)
        }
        Ok(None) => {
            tracing::warn!("no vision model: project figures and drawn maths stay unread");
            engine
        }
        Err(error) => {
            tracing::error!("vision is off: {error:#}");
            engine
        }
    };
    let engine = with_voice(engine, config);
    let engine = match config.chorus.as_deref() {
        Some(base) => engine.with_chorus(base),
        None => engine,
    };
    let engine = match config.google.clone() {
        Some(google) => engine.with_google(google),
        None => engine,
    };
    let engine = if let Some(extractor) = config.extract.as_deref().and_then(docs::Extractor::parse)
    {
        engine.with_extractor(extractor)
    } else {
        tracing::warn!("DANCHO_WEB_EXTRACT is not set: documents cannot be sent in");
        engine
    };
    let engine = match config
        .youtube
        .as_deref()
        .and_then(sources::Transcripts::parse)
    {
        Some(transcripts) => engine.with_transcripts(transcripts),
        None => engine,
    };
    if let Some(docgen) = config.docgen.as_deref().and_then(docs::DocGen::parse) {
        engine.with_docgen(docgen)
    } else {
        tracing::warn!("DANCHO_WEB_DOCGEN is not set: documents and slides are off");
        engine
    }
}

/// Embeds passages that were stored before this model was in use. It does not
/// block serving; a file added later is embedded before its upload returns.
fn embed_pending(engine: &Engine) {
    if let Some(reranker) = &engine.reranker {
        tracing::info!(model = reranker.model(), "project search is reranked");
    }
    let Some(embeddings) = engine.embeddings.clone() else {
        tracing::warn!(
            "no embedding backend (QWEN_API_KEY, GEMINI_API_KEY): project search is keyword-only"
        );
        return;
    };
    tracing::info!(
        model = embeddings.model(),
        dims = embeddings.dims(),
        reranks = embeddings.reranks(),
        "project search embeds passages"
    );
    let pool = engine.pool.clone();
    tokio::spawn(async move {
        match retrieve::index_pending(&pool, &embeddings).await {
            Ok(0) => {}
            Ok(passages) => tracing::info!(passages, "embedded project passages"),
            Err(error) => tracing::error!("embedding project passages: {error:#}"),
        }
    });
}

/// The outage alert, the Moonshot and DeepSeek balances with their low-balance
/// warnings, and the daily cost report.
fn with_alerts(engine: Engine, config: &Config) -> Engine {
    let engine = match config.alert_webhook.clone() {
        Some(webhook) => engine.with_alerter(alert::Alerter::new(webhook)),
        None => engine,
    };
    let watch = |account: &Arc<balance::Prepaid>| {
        if let Some(webhook) = config.alert_webhook.clone() {
            let low = balance::LowBalance::new(
                account.clone(),
                alert::Alerter::new(webhook),
                config.moonshot_low_balance,
            );
            tokio::spawn(low.watch());
        }
    };
    let engine = match config.moonshot_api_key.clone() {
        Some(key) => {
            let moonshot = Arc::new(balance::Prepaid::moonshot(
                key,
                models::MOONSHOT_API_BASE.into(),
            ));
            watch(&moonshot);
            engine.with_moonshot(moonshot)
        }
        None => engine,
    };
    let engine = match config.deepseek_api_key.clone() {
        Some(key) => {
            let deepseek = Arc::new(balance::Prepaid::deepseek(
                key,
                "https://api.deepseek.com".into(),
            ));
            watch(&deepseek);
            engine.with_deepseek(deepseek)
        }
        None => engine,
    };
    if let Some(webhook) = config.alert_webhook.clone() {
        let daily = report::DailyReport::new(
            engine.pool.clone(),
            engine.moonshot.clone(),
            alert::Alerter::new(webhook),
            config.report_at,
            config.report_zone.clone(),
        );
        tokio::spawn(daily.watch());
    }
    let disks = disk::Watch {
        disks: vec![("data", config.files_dir()), ("temp", std::env::temp_dir())],
        alerter: config.alert_webhook.clone().map(alert::Alerter::new),
    };
    tokio::spawn(disks.watch());
    engine
}

/// Ghost chats die with the process, so files left from a previous run are orphans.
async fn ghosts(config: &Config) -> anyhow::Result<(sqlx::SqlitePool, images::Store)> {
    let dir = config.ghost_files_dir();
    if let Err(error) = std::fs::remove_dir_all(&dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error).with_context(|| format!("clearing {}", dir.display()));
    }
    let pool = db::open_ghosts().await?;
    let files = images::Store::new(dir, pool.clone(), config.public_url.clone())?;
    Ok((pool, files))
}

async fn sweep_ghosts(engine: Engine) {
    let mut every = tokio::time::interval(GHOST_SWEEP);
    loop {
        every.tick().await;
        match engine.sweep_ghosts(GHOST_IDLE).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "idle ghost chats removed"),
            Err(error) => tracing::error!("sweeping ghost chats: {error:#}"),
        }
    }
}

const GHOST_SWEEP: std::time::Duration = std::time::Duration::from_secs(600);
const GHOST_IDLE: time::Duration = time::Duration::hours(24);

/// systemd's `TimeoutStopSec` must be longer, or it kills the process first.
const DRAIN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);

async fn stop_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("a SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}

/// The frontend lives on another origin and sends the session cookie, so it is
/// the one origin allowed, and credentials are allowed for it alone.
fn cors(app_url: &str) -> anyhow::Result<CorsLayer> {
    use axum::http::HeaderValue;
    use axum::http::Method;
    use axum::http::header;

    Ok(CorsLayer::new()
        .allow_origin(HeaderValue::from_str(app_url).context("DANCHO_WEB_APP_URL")?)
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        // An upload names its file in `x-filename`; refused here, the browser never sends it.
        .allow_headers([
            header::CONTENT_TYPE,
            header::ACCEPT,
            header::RANGE,
            header::HeaderName::from_static("x-filename"),
            header::HeaderName::from_static("x-for"),
            header::HeaderName::from_static("x-upload-total"),
            header::HeaderName::from_static("x-upload-offset"),
            header::HeaderName::from_static("x-upload-id"),
        ])
        .expose_headers([
            header::CONTENT_DISPOSITION,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::HeaderName::from_static("x-upload-offset"),
        ])
        // Without it each of pdf.js's range requests waits on its own preflight.
        .max_age(std::time::Duration::from_secs(7200)))
}

fn with_voice(engine: Engine, config: &Config) -> Engine {
    if let Some(key) = config.elevenlabs_api_key.clone() {
        engine
            .with_voice(voice::Transcriber::new(key.clone()))
            .with_speaker(voice::Speaker::new(key, config.elevenlabs_voice.clone()))
    } else {
        tracing::warn!("ELEVENLABS_API_KEY is not set: voice is the browser's own");
        engine
    }
}

fn with_painter(engine: Engine, config: &Config) -> Engine {
    if let Some(key) = config.gemini_api_key.clone() {
        engine.with_painter(
            images::Painter::new(key, &config.image_model),
            config.daily_images,
        )
    } else {
        tracing::warn!("GEMINI_API_KEY is not set: drawing is off");
        engine
    }
}

fn tools_from(config: &Config) -> Tools {
    let mut tools = Tools::new(config.serper_api_key.clone().map(Serper::new));
    if let Some(extractor) = config.extract.as_deref().and_then(docs::Extractor::parse) {
        tools = tools.with_extractor(extractor);
    }
    if let Some(key) = config.serpapi_api_key.clone() {
        tools = tools.with_serpapi(tools::fares::SerpApi::new(key));
    } else {
        tracing::warn!("SERPAPI_API_KEY is not set: flight_prices and hotel_prices are off");
    }
    if let Some(path) = config.transit.as_deref() {
        tools.with_transit(tools::transit::Transit::open(path.as_ref()))
    } else {
        tracing::warn!("DANCHO_WEB_TRANSIT is not set: sofia_transport is off");
        tools
    }
}

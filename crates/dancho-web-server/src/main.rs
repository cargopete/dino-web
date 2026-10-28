mod admin;
mod api;
mod auth;
mod chat;
mod config;
mod db;
mod docs;
mod images;
mod lang;
mod models;
mod reply_text;
mod tools;
mod trace;

#[cfg(test)]
mod tests;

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
use crate::config::Auth;
use crate::config::Config;
use crate::tools::Tools;
use crate::tools::search::Serper;

struct Sessions {
    api_base: String,
    api_key: String,
    anthropic_key: Option<String>,
}

impl SessionFactory for Sessions {
    fn create(
        &self,
        model: &str,
        system_prompt: String,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        let profile = dancho_model::builtin_profile(model)
            .ok_or_else(|| ModelError::Configuration(format!("unknown model {model}")))?;
        if profile.provider == ProviderKind::Anthropic {
            let key = self
                .anthropic_key
                .clone()
                .ok_or_else(|| ModelError::Configuration("ANTHROPIC_API_KEY is not set".into()))?;
            let mut config = AnthropicConfig::new(key, profile);
            config.system_prompt = system_prompt;
            config.tools = tools;
            // Chat rarely repays more; every level up costs real money here.
            config.effort = ReasoningEffort::Medium;
            return Ok(Box::new(AnthropicSession::new(config)?));
        }
        let mut config = QwenConfig::new(&self.api_base, profile);
        config.api_key = Some(self.api_key.clone());
        config.system_prompt = system_prompt;
        config.tools = tools;
        Ok(Box::new(QwenSession::new(config)?))
    }
}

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
    let tools = Tools::new(config.serper_api_key.clone().map(Serper::new));
    if !models::is_offered(&config.model, config.anthropic_api_key.is_some()) {
        anyhow::bail!(
            "DANCHO_WEB_MODEL={} is not one of the offered models",
            config.model
        );
    }
    let sessions = Arc::new(Sessions {
        api_base: config.api_base.clone(),
        api_key: config.qwen_api_key.clone(),
        anthropic_key: config.anthropic_api_key.clone(),
    });
    let files = images::Store::new(config.files_dir(), pool.clone(), config.public_url.clone())?;
    let interrupted = crate::trace::Recorder::start("").finish(
        crate::trace::Ending::Failed,
        Some("the server stopped before the reply was finished".into()),
    );
    let marked = db::mark_interrupted(&pool, &serde_json::to_string(&interrupted)?).await?;
    if marked > 0 {
        tracing::warn!(marked, "questions left unanswered by an earlier stop");
    }
    let swept = files.sweep().await?;
    if swept > 0 {
        tracing::info!(swept, "removed image files whose account was deleted");
    }
    let painter = images::Painter::new(&config.native_base(), config.qwen_api_key.clone());
    let cors = match &config.auth {
        Auth::Password(password) => Some(cors(&password.app_url)?),
        Auth::Dev => {
            tracing::warn!("DANCHO_WEB_DEV_AUTH: everyone is the local user, with no sign-in");
            None
        }
    };
    let engine = Engine::new(pool, tools, sessions)
        .with_auth(config.auth.clone(), config.daily_limit)
        .with_admins(config.admins.clone())
        .with_model(config.model.clone())
        .with_claude(config.anthropic_api_key.is_some())
        .with_files(files)
        .with_painter(painter, config.daily_images);
    let engine = if let Some(extractor) = config.extract.as_deref().and_then(docs::Extractor::parse)
    {
        engine.with_extractor(extractor)
    } else {
        tracing::warn!("DANCHO_WEB_EXTRACT is not set: documents cannot be sent in");
        engine
    };
    let engine = if let Some(docgen) = config.docgen.as_deref().and_then(docs::DocGen::parse) {
        engine.with_docgen(docgen)
    } else {
        tracing::warn!("DANCHO_WEB_DOCGEN is not set: documents and slides are off");
        engine
    };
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
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT]))
}

mod api;
mod chat;
mod config;
mod db;
mod tools;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::Context;
use dancho_model::ModelError;
use dancho_model::ModelSession;
use dancho_model::qwen::QwenConfig;
use dancho_model::qwen::QwenSession;
use dancho_protocol::ModelProfile;
use dancho_protocol::ToolDefinition;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::chat::Engine;
use crate::chat::SessionFactory;
use crate::config::Config;
use crate::tools::Tools;
use crate::tools::search::Serper;

struct Qwen {
    api_base: String,
    api_key: String,
    profile: ModelProfile,
}

impl SessionFactory for Qwen {
    fn create(
        &self,
        system_prompt: String,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        let mut config = QwenConfig::new(&self.api_base, self.profile.clone());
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
    let profile = dancho_model::builtin_profile(&config.model).context("unknown model")?;
    let sessions = Arc::new(Qwen {
        api_base: config.api_base.clone(),
        api_key: config.qwen_api_key.clone(),
        profile,
    });
    let app = api::router(Engine::new(pool, tools, sessions)).layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .with_context(|| format!("binding {}", config.addr))?;
    tracing::info!(addr = %config.addr, model = %config.model, "dancho web is listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

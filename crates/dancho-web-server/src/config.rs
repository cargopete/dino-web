use std::net::SocketAddr;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;

const DEFAULT_MODEL: &str = "qwen3.7-plus";
const DEFAULT_API_BASE: &str = "https://dashscope-intl.aliyuncs.com/compatible-mode/v1";
const DEFAULT_ADDR: &str = "127.0.0.1:8787";
const DEFAULT_DB: &str = "data/dancho-web.sqlite";

#[derive(Clone)]
pub struct Config {
    pub addr: SocketAddr,
    pub database: String,
    pub model: String,
    pub api_base: String,
    pub qwen_api_key: String,
    /// Absent means `web_search` is not offered to the model at all.
    pub serper_api_key: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let qwen_api_key = non_empty("QWEN_API_KEY").context("QWEN_API_KEY is not set")?;
        let addr = non_empty("DANCHO_WEB_ADDR").unwrap_or_else(|| DEFAULT_ADDR.into());
        let model = non_empty("DANCHO_WEB_MODEL").unwrap_or_else(|| DEFAULT_MODEL.into());
        if dancho_model::builtin_profile(&model).is_none() {
            bail!("DANCHO_WEB_MODEL={model} is not a known dancho model profile");
        }
        Ok(Self {
            addr: addr
                .parse()
                .with_context(|| format!("DANCHO_WEB_ADDR={addr} is not an address"))?,
            database: non_empty("DANCHO_WEB_DB").unwrap_or_else(|| DEFAULT_DB.into()),
            model,
            api_base: non_empty("DANCHO_WEB_API_BASE").unwrap_or_else(|| DEFAULT_API_BASE.into()),
            qwen_api_key,
            serper_api_key: non_empty("SERPER_API_KEY"),
        })
    }
}

fn non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

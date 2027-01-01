use std::net::SocketAddr;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;

const DEFAULT_API_BASE: &str = "https://dashscope-intl.aliyuncs.com/compatible-mode/v1";
const DEFAULT_ADDR: &str = "127.0.0.1:8787";
const DEFAULT_DB: &str = "data/dancho-web.sqlite";
const DEFAULT_DAILY_LIMIT: u32 = 50;
const DEFAULT_LOW_BALANCE: f64 = 5.0;
const DEFAULT_REPORT_AT: &str = "09:00";
const DEFAULT_REPORT_TZ: &str = "Europe/Sofia";

#[derive(Clone)]
pub struct Config {
    pub addr: SocketAddr,
    pub database: String,
    pub model: String,
    pub api_base: String,
    /// Optional explicit embedding provider.
    /// Also embeds and reranks project passages.
    pub qwen_api_key: Option<String>,
    /// What embeds project passages; absent means that search is keyword-only.
    pub embed: Option<crate::retrieve::Backend>,
    /// Embedding model for project passages.
    pub embed_model: String,
    /// Dimensions of `embed_model`.
    pub embed_dims: usize,
    /// `DANCHO_WEB_RERANK`: which reranker grades a project search's shortlist.
    pub rerank: Option<crate::rerank::Choice>,
    /// Absent means Claude is not offered.
    pub anthropic_api_key: Option<String>,
    /// Standard Kimi for complex tasks.
    pub moonshot_api_key: Option<String>,
    /// Quick answers and calls.
    pub deepseek_api_key: Option<String>,
    /// A Discord webhook told when every model is out of allowance.
    pub alert_webhook: Option<String>,
    /// USD below which the webhook hears that Moonshot or DeepSeek needs topping up.
    pub moonshot_low_balance: f64,
    /// When the webhook hears what yesterday cost, in `report_zone`.
    pub report_at: jiff::civil::Time,
    pub report_zone: jiff::tz::TimeZone,
    /// Absent means `web_search` is not offered to the model at all.
    pub serper_api_key: Option<String>,
    /// Absent means `flight_prices` and `hotel_prices` are not offered.
    pub serpapi_api_key: Option<String>,
    pub auth: Auth,
    pub daily_limit: u32,
    /// Usernames allowed into the admin view.
    pub admins: Vec<String>,
    /// `DANCHO_WEB_AUDIT_TOKEN`: the bearer token for the anonymised audit export.
    /// Absent turns the token off; an admin session still works.
    pub audit_token: Option<String>,
    /// `DANCHO_WEB_AUDIT_SALT`: keys the audit export's pseudonyms. Absent turns the export off.
    pub audit_salt: Option<String>,
    /// Where the API is reached from the browser, for absolute file links.
    /// Absent means links are relative, as in development behind the rewrite.
    pub public_url: Option<String>,
    /// The command that builds documents, e.g. `python3 deploy/docgen.py`.
    pub docgen: Option<String>,
    /// The command that reads text out of PDF, Office and CSV files.
    pub extract: Option<String>,
    /// The command that fetches a `YouTube` video's captions, e.g. `python3 deploy/youtube.py`.
    pub youtube: Option<String>,
    /// The chorus service that puts one question to every model, e.g. `http://127.0.0.1:8740`.
    pub chorus: Option<String>,
    /// Google's key for drawing, and for embedding when there is no Qwen key.
    /// Absent leaves drawing off.
    pub gemini_api_key: Option<String>,
    /// For speech to text; absent leaves dictation to the browser.
    pub elevenlabs_api_key: Option<String>,
    /// The `ElevenLabs` voice a call speaks in.
    pub elevenlabs_voice: Option<String>,
    pub image_model: String,
    pub daily_images: u32,
    /// The Sofia timetable database `deploy/transit.py` builds.
    pub transit: Option<String>,
    /// Private Google Drive files; off unless all of its settings are given.
    pub google: Option<crate::google::Google>,
    /// `DANCHO_WEB_VISION`: `anthropic`, `deepseek`, `gemini` or `off`.
    pub vision: Option<String>,
    pub vision_model: Option<String>,
    pub vision_limits: crate::vision::Limits,
    pub research_cap: f64,
    pub proofread: Proofread,
}

impl Config {
    /// Photos and generated files live beside the database.
    pub fn files_dir(&self) -> std::path::PathBuf {
        self.data_dir().join("files")
    }

    /// Ghost chats' files: beside `files`, not in it, as `files` is backed up.
    pub fn ghost_files_dir(&self) -> std::path::PathBuf {
        self.data_dir().join("ghost-files")
    }

    fn data_dir(&self) -> &std::path::Path {
        std::path::Path::new(&self.database)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
    }
}

#[derive(Clone)]
pub enum Auth {
    /// Everyone is the one local user. Only for a machine nobody else reaches.
    Dev,
    Password(Password),
}

#[derive(Clone)]
pub struct Password {
    /// The frontend's origin: the one origin allowed to call with credentials.
    pub app_url: String,
    /// Shared with subdomains, so `dino-web.online` pages can send the cookie
    /// to `api.dino-web.online`. Absent means host-only.
    pub cookie_domain: Option<String>,
    /// Required to create an account, when set.
    pub signup_code: Option<String>,
    /// Where a "Forgotten password?" request is posted: the alert webhook.
    pub alerter: Option<std::sync::Arc<crate::alert::Alerter>>,
}

impl Password {
    pub fn secure_cookies(&self) -> bool {
        self.app_url.starts_with("https://")
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let qwen_api_key = non_empty("QWEN_API_KEY");
        let addr = non_empty("DANCHO_WEB_ADDR").unwrap_or_else(|| DEFAULT_ADDR.into());
        let moonshot_api_key = non_empty("MOONSHOT_API_KEY");
        let model = if moonshot_api_key.is_some() {
            crate::models::KIMI
        } else {
            crate::models::DEEPSEEK
        }
        .to_owned();
        let daily_images = match non_empty("DANCHO_WEB_DAILY_IMAGES") {
            Some(raw) => raw
                .parse()
                .with_context(|| format!("DANCHO_WEB_DAILY_IMAGES={raw} is not a count"))?,
            None => 10,
        };
        let daily_limit = match non_empty("DANCHO_WEB_DAILY_LIMIT") {
            Some(raw) => raw
                .parse()
                .with_context(|| format!("DANCHO_WEB_DAILY_LIMIT={raw} is not a count"))?,
            None => DEFAULT_DAILY_LIMIT,
        };
        let moonshot_low_balance = match non_empty("DANCHO_WEB_MOONSHOT_LOW_BALANCE") {
            Some(raw) => raw
                .parse()
                .ok()
                .filter(|usd: &f64| usd.is_finite() && *usd >= 0.0)
                .with_context(|| format!("DANCHO_WEB_MOONSHOT_LOW_BALANCE={raw} is not USD"))?,
            None => DEFAULT_LOW_BALANCE,
        };
        let report_at =
            non_empty("DANCHO_WEB_COST_REPORT_AT").unwrap_or_else(|| DEFAULT_REPORT_AT.into());
        let report_zone =
            non_empty("DANCHO_WEB_COST_REPORT_TZ").unwrap_or_else(|| DEFAULT_REPORT_TZ.into());
        let gemini_api_key = non_empty("GEMINI_API_KEY");
        let auth = auth_from_env()?;
        let google = google_from_env(&auth)?;
        let (embed, embed_model, embed_dims) =
            embedding_from_env(qwen_api_key.is_some(), gemini_api_key.is_some())?;
        let anthropic_api_key = non_empty("ANTHROPIC_API_KEY");
        let rerank = rerank_from_env(anthropic_api_key.is_some(), embed)?;
        Ok(Self {
            report_at: report_at.parse().with_context(|| {
                format!("DANCHO_WEB_COST_REPORT_AT={report_at} is not a time of day")
            })?,
            report_zone: jiff::tz::TimeZone::get(&report_zone).with_context(|| {
                format!("DANCHO_WEB_COST_REPORT_TZ={report_zone} is not a time zone")
            })?,
            addr: addr
                .parse()
                .with_context(|| format!("DANCHO_WEB_ADDR={addr} is not an address"))?,
            database: non_empty("DANCHO_WEB_DB").unwrap_or_else(|| DEFAULT_DB.into()),
            model,
            api_base: non_empty("DANCHO_WEB_API_BASE").unwrap_or_else(|| DEFAULT_API_BASE.into()),
            qwen_api_key,
            embed,
            embed_model,
            embed_dims,
            rerank,
            anthropic_api_key,
            moonshot_api_key,
            deepseek_api_key: non_empty("DEEPSEEK_API_KEY"),
            alert_webhook: non_empty("DANCHO_WEB_ALERT_WEBHOOK"),
            moonshot_low_balance,
            serper_api_key: non_empty("SERPER_API_KEY"),
            serpapi_api_key: non_empty("SERPAPI_API_KEY"),
            auth,
            daily_limit,
            admins: admins_from_env(),
            audit_token: non_empty("DANCHO_WEB_AUDIT_TOKEN"),
            audit_salt: non_empty("DANCHO_WEB_AUDIT_SALT"),
            docgen: non_empty("DANCHO_WEB_DOCGEN"),
            extract: non_empty("DANCHO_WEB_EXTRACT"),
            youtube: non_empty("DANCHO_WEB_YOUTUBE"),
            chorus: non_empty("DANCHO_WEB_CHORUS"),
            gemini_api_key,
            elevenlabs_api_key: non_empty("ELEVENLABS_API_KEY"),
            elevenlabs_voice: non_empty("ELEVENLABS_VOICE"),
            image_model: non_empty("DANCHO_WEB_IMAGE_MODEL")
                .unwrap_or_else(|| crate::images::DEFAULT_IMAGE_MODEL.into()),
            daily_images,
            transit: non_empty("DANCHO_WEB_TRANSIT"),
            public_url: non_empty("DANCHO_WEB_PUBLIC_URL")
                .map(|u| u.trim_end_matches('/').to_owned()),
            google,
            vision: non_empty("DANCHO_WEB_VISION"),
            vision_model: non_empty("DANCHO_WEB_VISION_MODEL"),
            vision_limits: vision_limits()?,
            research_cap: research_cap()?,
            proofread: proofread_from_env()?,
        })
    }
}

fn rerank_from_env(
    anthropic: bool,
    embed: Option<crate::retrieve::Backend>,
) -> Result<Option<crate::rerank::Choice>> {
    crate::rerank::Choice::choose(
        non_empty("DANCHO_WEB_RERANK").as_deref(),
        anthropic && !claude_only_proofreads(),
        non_empty("DEEPSEEK_API_KEY").is_some(),
        embed == Some(crate::retrieve::Backend::Qwen),
    )
}

fn embedding_from_env(
    qwen: bool,
    gemini: bool,
) -> Result<(Option<crate::retrieve::Backend>, String, usize)> {
    let embed =
        crate::retrieve::Backend::choose(non_empty("DANCHO_WEB_EMBED").as_deref(), qwen, gemini)?;
    let backend = embed.unwrap_or(crate::retrieve::Backend::Qwen);
    let model =
        non_empty("DANCHO_WEB_EMBED_MODEL").unwrap_or_else(|| backend.default_model().into());
    let dims = match non_empty("DANCHO_WEB_EMBED_DIMS") {
        Some(raw) => raw
            .parse()
            .with_context(|| format!("DANCHO_WEB_EMBED_DIMS={raw} is not a count"))?,
        None => backend.default_dims(),
    };
    if !backend.allows_dims(dims) {
        bail!("DANCHO_WEB_EMBED_DIMS={dims} is not a dimension this embedding model can return");
    }
    Ok((embed, model, dims))
}

fn research_cap() -> Result<f64> {
    let Some(raw) = non_empty("DANCHO_WEB_RESEARCH_USD") else {
        return Ok(crate::chat::RESEARCH_CAP_USD);
    };
    raw.parse()
        .ok()
        .filter(|usd: &f64| usd.is_finite() && *usd > 0.0)
        .with_context(|| format!("DANCHO_WEB_RESEARCH_USD={raw} is not USD"))
}

/// The reply proofreader and optional restriction on the Anthropic key.
#[derive(Debug, Clone)]
pub struct Proofread {
    /// `DANCHO_WEB_CLAUDE=proofread`: no Claude level, backup, call, vision or rerank.
    pub only: bool,
    /// Explicit model or the first available non-Anthropic provider.
    pub model: Option<String>,
}

fn admins_from_env() -> Vec<String> {
    non_empty("DANCHO_WEB_ADMINS")
        .map(|raw| {
            raw.split(',')
                .map(|name| name.trim().to_lowercase())
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn claude_only_proofreads() -> bool {
    non_empty("DANCHO_WEB_CLAUDE").as_deref() == Some("proofread")
}

fn proofread_from_env() -> Result<Proofread> {
    if let Some(other) = non_empty("DANCHO_WEB_CLAUDE").filter(|v| v != "proofread") {
        bail!("DANCHO_WEB_CLAUDE={other} is not proofread");
    }
    let model = proofread_model(
        non_empty("DANCHO_WEB_PROOFREAD_MODEL"),
        non_empty("DEEPSEEK_API_KEY").is_some(),
        non_empty("MOONSHOT_API_KEY").is_some(),
    )?;
    Ok(Proofread {
        only: claude_only_proofreads(),
        model,
    })
}

fn vision_limits() -> Result<crate::vision::Limits> {
    let mut limits = crate::vision::Limits::default();
    if let Some(raw) = non_empty("DANCHO_WEB_VISION_PAGES") {
        limits.file_pages = raw
            .parse()
            .with_context(|| format!("DANCHO_WEB_VISION_PAGES={raw} is not a count"))?;
    }
    for (name, field) in [
        ("DANCHO_WEB_VISION_FILE_USD", &mut limits.file_usd),
        ("DANCHO_WEB_VISION_DAILY_USD", &mut limits.daily_usd),
    ] {
        if let Some(raw) = non_empty(name) {
            *field = raw
                .parse()
                .ok()
                .filter(|usd: &f64| usd.is_finite() && *usd >= 0.0)
                .with_context(|| format!("{name}={raw} is not USD"))?;
        }
    }
    Ok(limits)
}

fn auth_from_env() -> Result<Auth> {
    if non_empty("DANCHO_WEB_DEV_AUTH").as_deref() == Some("1") {
        return Ok(Auth::Dev);
    }
    let app_url = non_empty("DANCHO_WEB_APP_URL").context(
        "DANCHO_WEB_APP_URL is not set. Set it to the frontend's origin, or set \
         DANCHO_WEB_DEV_AUTH=1 to run as one local user with no sign-in",
    )?;
    Ok(Auth::Password(Password {
        app_url: app_url.trim_end_matches('/').to_owned(),
        cookie_domain: non_empty("DANCHO_WEB_COOKIE_DOMAIN"),
        signup_code: non_empty("DANCHO_WEB_SIGNUP_CODE"),
        alerter: non_empty("DANCHO_WEB_ALERT_WEBHOOK")
            .map(|webhook| std::sync::Arc::new(crate::alert::Alerter::new(webhook))),
    }))
}

/// Google Drive needs an OAuth client, the Picker's browser key and project
/// number, and a key to encrypt refresh tokens with: all of them, or none.
fn google_from_env(auth: &Auth) -> Result<Option<crate::google::Google>> {
    const NAMES: [&str; 5] = [
        "GOOGLE_OAUTH_CLIENT_ID",
        "GOOGLE_OAUTH_CLIENT_SECRET",
        "GOOGLE_PICKER_API_KEY",
        "GOOGLE_CLOUD_PROJECT_NUMBER",
        "DANCHO_WEB_TOKEN_KEY",
    ];
    let values: Vec<Option<String>> = NAMES.iter().map(|name| non_empty(name)).collect();
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    let missing: Vec<&str> = NAMES
        .iter()
        .zip(&values)
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| *name)
        .collect();
    if !missing.is_empty() {
        anyhow::bail!(
            "Google Drive is half set up: {} not set",
            missing.join(", ")
        );
    }
    let [client_id, client_secret, picker_key, app_id, token_key] =
        <[Option<String>; 5]>::try_from(values).map_err(|_| anyhow::anyhow!("five settings"))?;
    let app_url = match auth {
        Auth::Password(password) => password.app_url.clone(),
        Auth::Dev => "http://localhost:3000".to_owned(),
    };
    Ok(Some(crate::google::Google {
        client_id: client_id.unwrap_or_default(),
        client_secret: client_secret.unwrap_or_default(),
        picker_key: picker_key.unwrap_or_default(),
        app_id: app_id.unwrap_or_default(),
        token_key: crate::google::token_key(&token_key.unwrap_or_default())?,
        redirect_url: format!("{app_url}/api/google/callback"),
        app_url,
        endpoints: crate::google::Endpoints::default(),
    }))
}

fn non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn proofread_model(
    explicit: Option<String>,
    deepseek: bool,
    moonshot: bool,
) -> Result<Option<String>> {
    use crate::models::{DEEPSEEK, KIMI};
    let model = explicit.or_else(|| {
        if deepseek {
            Some(DEEPSEEK.into())
        } else if moonshot {
            Some(KIMI.into())
        } else {
            None
        }
    });
    if let Some(model) = &model
        && crate::models::profile(model).is_none()
    {
        bail!("DANCHO_WEB_PROOFREAD_MODEL={model} is not a supported proofreader");
    }
    Ok(model)
}

#[cfg(test)]
mod proofread_tests {
    use super::*;
    #[test]
    fn defaults_use_available_non_anthropic_providers() {
        use crate::models::{BACKUP, DEEPSEEK, KIMI};
        for (deepseek, moonshot, expected) in [
            (true, true, Some(DEEPSEEK)),
            (true, false, Some(DEEPSEEK)),
            (false, true, Some(KIMI)),
            (false, false, None),
        ] {
            assert_eq!(
                proofread_model(None, deepseek, moonshot)
                    .unwrap()
                    .as_deref(),
                expected
            );
        }
        for model in [BACKUP, DEEPSEEK, KIMI] {
            assert_eq!(
                proofread_model(Some(model.into()), false, false)
                    .unwrap()
                    .as_deref(),
                Some(model)
            );
        }
        assert!(proofread_model(Some("unknown".into()), true, true).is_err());
    }
}

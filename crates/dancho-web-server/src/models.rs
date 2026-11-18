//! The three levels a person may pick: Light on Claude Haiku, Normal on Kimi
//! (or the Token Plan without a Moonshot key), and Ultra on Claude Opus. The
//! Claude ones, and Qwen's backup, need an Anthropic key; Qwen needs its own.

use dancho_protocol::ModelProfile;
use serde::Serialize;

/// Normal without a Moonshot key, and Kimi's backup: flat rate on the Token Plan.
pub const DEFAULT: &str = "qwen3.7-plus";

/// Paid per token on Moonshot's API. The Kimi Code subscription is licensed
/// only for coding agents, so it cannot serve this.
pub const KIMI: &str = "kimi-k3.1-pro";
/// What Normal asks Moonshot for: the same model served two to four times
/// faster, at twice the price (measured 2026-10-31: 10 s to the first word
/// instead of 41 s on a long Bulgarian answer).
pub const KIMI_HIGHSPEED: &str = "kimi-k3.1-pro-highspeed";
pub const MOONSHOT_API_BASE: &str = "https://api.moonshot.ai/v1";

/// Paid per token from Chief's own account, unlike the flat-rate plan.
pub const CLAUDE: &str = "claude-opus-5.5";

/// Answers when Qwen fails before anything was shown.
pub const BACKUP: &str = "claude-sonnet-5.5";

const LIGHT: &str = "claude-haiku-5.5";

/// Answers a call, whichever level is picked.
pub const CALL: &str = BACKUP;

const NAMES: [(&str, &str); 5] = [
    (LIGHT, "Claude Haiku 5.5"),
    (KIMI, "Kimi K3.1 Pro"),
    (DEFAULT, "Qwen 3.7 Plus"),
    (CLAUDE, "Claude Opus 5.5"),
    (BACKUP, "Claude Sonnet 5.5"),
];

/// Other Token Plan models Normal may run on, chosen with `DANCHO_WEB_MODEL`,
/// for measuring them against Kimi. Not all of them read photos.
const PLAN: [(&str, &str); 4] = [
    ("qwen3.8-max", "Qwen 3.8 Max"),
    ("qwen3.7-max", "Qwen 3.7 Max"),
    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
    ("glm-5.3", "GLM 5.3"),
];

fn name(key: &str) -> &'static str {
    NAMES
        .iter()
        .chain(&PLAN)
        .find(|n| n.0 == key)
        .map_or("", |n| n.1)
}

fn on_plan(key: &str) -> bool {
    key == DEFAULT || PLAN.iter().any(|p| p.0 == key)
}

pub fn profile(key: &str) -> Option<ModelProfile> {
    dancho_model::builtin_profile(key)
}

/// Normal is `normal`: [`KIMI`], or a Token Plan model, [`DEFAULT`] unless named.
fn levels(normal: &str) -> [(&'static str, Level); 3] {
    let normal = [KIMI]
        .into_iter()
        .chain(PLAN.iter().map(|p| p.0))
        .find(|&key| key == normal)
        .unwrap_or(DEFAULT);
    [
        (LIGHT, Level::Light),
        (normal, Level::Normal),
        (CLAUDE, Level::Ultra),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Light,
    Normal,
    Ultra,
}

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub key: &'static str,
    pub name: &'static str,
    pub level: Level,
    pub default: bool,
    pub expensive: bool,
    /// Named so a reply the backup wrote is labelled with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<Backup>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Backup {
    pub key: &'static str,
    pub name: &'static str,
}

/// What this deployment can serve: the keys it holds.
#[derive(Debug, Clone, Copy, Default)]
pub struct Offer {
    /// Claude may be picked; it needs its own key.
    pub claude: bool,
    /// Qwen may answer; it needs its own key.
    pub qwen: bool,
}

fn is_claude(key: &str) -> bool {
    profile(key).is_some_and(|p| p.provider == dancho_protocol::ProviderKind::Anthropic)
}

pub fn offered(normal: &str, offer: Offer) -> Vec<Choice> {
    levels(normal)
        .into_iter()
        .filter(|&(key, _)| available(key, offer))
        .map(|(key, level)| Choice {
            key,
            name: name(key),
            level,
            default: level == Level::Normal,
            expensive: key == CLAUDE,
            backup: backup(key, offer).map(|key| Backup {
                key,
                name: name(key),
            }),
        })
        .collect()
}

fn available(key: &str, offer: Offer) -> bool {
    (offer.claude || !is_claude(key)) && (offer.qwen || !on_plan(key))
}

pub fn is_offered(key: &str, normal: &str, offer: Offer) -> bool {
    available(key, offer) && levels(normal).iter().any(|&(offered, _)| offered == key)
}

/// A small model for reading sections of a long file. Haiku when Claude is
/// offered, otherwise the flat-rate default.
pub fn cheap(offer: Offer) -> &'static str {
    if offer.claude { LIGHT } else { DEFAULT }
}

/// Output tokens to request for a project chat, where a report can run long.
///
/// Claude's catalogue publishes a cap larger than the adapter's chat default.
/// Other models publish none here; a reply that still stops for length is
/// continued, rather than this process guessing a cap the provider would reject.
pub fn long_output_tokens(key: &str) -> Option<u32> {
    const CEILING: u32 = 64_000;
    profile(key)?
        .max_output_tokens
        .map(|tokens| tokens.min(CEILING))
}

/// The model that takes over when `key` fails, if any. Sonnet backs up
/// Normal; Qwen only when there is no Anthropic key.
pub fn backup(key: &str, offer: Offer) -> Option<&'static str> {
    match key {
        _ if offer.claude && (key == KIMI || on_plan(key)) => Some(BACKUP),
        KIMI if offer.qwen => Some(DEFAULT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(claude: bool, qwen: bool) -> Offer {
        Offer { claude, qwen }
    }

    #[test]
    fn every_model_is_in_the_catalogue_and_can_read_photos() {
        // The send path does not check for sight, so a blind model here would
        // fail partway into a reply.
        for key in NAMES.iter().map(|n| n.0) {
            assert!(profile(key).unwrap().image_input, "{key}");
        }
        let list = offered(DEFAULT, offer(false, true));
        assert_eq!(list.len(), 1);
        assert!(list[0].default && list[0].level == Level::Normal);
    }

    #[test]
    fn claude_levels_and_backup_need_a_key() {
        assert!(!is_offered(CLAUDE, DEFAULT, offer(false, true)));
        assert!(!is_offered(LIGHT, DEFAULT, offer(false, true)));
        assert!(is_offered(CLAUDE, DEFAULT, offer(true, true)));
        assert!(
            !is_offered(BACKUP, DEFAULT, offer(true, true)),
            "the backup is not a level"
        );
        assert!(!is_offered("qwen3.8-max", DEFAULT, offer(true, true)));
        assert_eq!(backup(DEFAULT, offer(false, true)), None);
        assert_eq!(backup(DEFAULT, offer(true, true)), Some(BACKUP));
        assert_eq!(long_output_tokens(CLAUDE), Some(64_000));
        assert_eq!(long_output_tokens(DEFAULT), None);
        assert_eq!(cheap(offer(true, true)), LIGHT);
        assert_eq!(cheap(offer(false, true)), DEFAULT);
        assert_eq!(backup(CLAUDE, offer(true, true)), None);
        let list = offered(DEFAULT, offer(true, true));
        let levels: Vec<Level> = list.iter().map(|c| c.level).collect();
        assert_eq!(levels, [Level::Light, Level::Normal, Level::Ultra]);
        assert_eq!(list.iter().filter(|c| c.expensive).count(), 1);
        assert!(list.iter().any(|c| c.key == CLAUDE && c.expensive));
        assert_eq!(list[1].backup.as_ref().unwrap().key, BACKUP);
    }

    #[test]
    fn kimi_is_normal_with_sonnet_behind_it() {
        assert_eq!(backup(KIMI, offer(true, true)), Some(BACKUP));
        assert_eq!(backup(BACKUP, offer(true, true)), None);
        let list = offered(KIMI, offer(false, true));
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].key, list[0].level), (KIMI, Level::Normal));
        assert_eq!(list[0].backup.as_ref().unwrap().key, DEFAULT);
        assert!(is_offered(KIMI, KIMI, offer(false, true)));
        assert!(
            !is_offered(DEFAULT, KIMI, offer(true, true)),
            "Qwen is only the backup"
        );
        assert!(!is_offered(KIMI, DEFAULT, offer(true, true)));
        assert_eq!(profile(KIMI).unwrap().provider_model, KIMI);
    }

    #[test]
    fn without_a_qwen_key_kimi_stands_alone() {
        assert!(!is_offered(DEFAULT, DEFAULT, offer(true, false)));
        assert!(is_offered(KIMI, KIMI, offer(true, false)));
        assert_eq!(backup(KIMI, offer(false, false)), None);
        assert_eq!(backup(KIMI, offer(true, false)), Some(BACKUP));
        let list = offered(KIMI, offer(false, false));
        assert_eq!(list.len(), 1);
        assert!(list[0].backup.is_none());
        assert!(
            offered(DEFAULT, offer(true, false))
                .iter()
                .all(|c| c.key != DEFAULT)
        );
    }

    #[test]
    fn any_token_plan_model_can_be_normal() {
        for (key, _) in PLAN {
            assert!(profile(key).is_some(), "{key}");
            assert!(is_offered(key, key, offer(true, true)), "{key}");
            assert!(
                !is_offered(key, key, offer(true, false)),
                "{key} needs the Qwen key"
            );
            assert_eq!(backup(key, offer(true, true)), Some(BACKUP));
        }
        assert!(
            !is_offered("glm-5.3", KIMI, offer(true, true)),
            "only the one named"
        );
    }
}

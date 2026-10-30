//! The three levels a person may pick: Light on Claude Haiku, Normal on Kimi
//! (or the Token Plan without a Moonshot key), and Ultra on Claude Opus. The
//! Claude ones, and Qwen's backup, need an Anthropic key.

use dancho_protocol::ModelProfile;
use serde::Serialize;

/// Normal without a Moonshot key, and Kimi's backup: flat rate on the Token Plan.
pub const DEFAULT: &str = "qwen3.7-plus";

/// Paid per token on Moonshot's API. The Kimi Code subscription is licensed
/// only for coding agents, so it cannot serve this.
pub const KIMI: &str = "kimi-k3.1-pro";
pub const MOONSHOT_API_BASE: &str = "https://api.moonshot.ai/v1";

/// Paid per token from Chief's own account, unlike the flat-rate plan.
pub const CLAUDE: &str = "claude-opus-5.5";

/// Answers when Qwen fails before anything was shown.
pub const BACKUP: &str = "claude-sonnet-5.5";

const LIGHT: &str = "claude-haiku-5.5";

const NAMES: [(&str, &str); 5] = [
    (LIGHT, "Claude Haiku 5.5"),
    (KIMI, "Kimi K3.1 Pro"),
    (DEFAULT, "Qwen 3.7 Plus"),
    (CLAUDE, "Claude Opus 5.5"),
    (BACKUP, "Claude Sonnet 5.5"),
];

fn name(key: &str) -> &'static str {
    NAMES.iter().find(|n| n.0 == key).map_or("", |n| n.1)
}

/// The pinned dino has no Kimi profile, so it is built here from Qwen's.
pub fn profile(key: &str) -> Option<ModelProfile> {
    if key != KIMI {
        return dancho_model::builtin_profile(key);
    }
    let mut profile = dancho_model::builtin_profile(DEFAULT)?;
    profile.key = KIMI.into();
    profile.provider_model = KIMI.into();
    profile.display_name = "Kimi K3.1 Pro (Moonshot)".into();
    profile.context_window_tokens = Some(1_048_576);
    profile.image_input = true;
    Some(profile)
}

/// Normal is `normal`, which is either [`KIMI`] or [`DEFAULT`].
fn levels(normal: &str) -> [(&'static str, Level); 3] {
    let normal = if normal == KIMI { KIMI } else { DEFAULT };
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

fn is_claude(key: &str) -> bool {
    profile(key).is_some_and(|p| p.provider == dancho_protocol::ProviderKind::Anthropic)
}

pub fn offered(normal: &str, claude: bool) -> Vec<Choice> {
    levels(normal)
        .into_iter()
        .filter(|&(key, _)| claude || !is_claude(key))
        .map(|(key, level)| Choice {
            key,
            name: name(key),
            level,
            default: level == Level::Normal,
            expensive: key == CLAUDE,
            backup: backup(key, claude).map(|key| Backup {
                key,
                name: name(key),
            }),
        })
        .collect()
}

pub fn is_offered(key: &str, normal: &str, claude: bool) -> bool {
    (claude || !is_claude(key)) && levels(normal).iter().any(|&(offered, _)| offered == key)
}

/// The model that takes over when `key` fails, if any.
pub fn backup(key: &str, claude: bool) -> Option<&'static str> {
    match key {
        KIMI => Some(DEFAULT),
        DEFAULT if claude => Some(BACKUP),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_in_the_catalogue_and_can_read_photos() {
        // The send path does not check for sight, so a blind model here would
        // fail partway into a reply.
        for key in NAMES.iter().map(|n| n.0) {
            assert!(profile(key).unwrap().image_input, "{key}");
        }
        let list = offered(DEFAULT, false);
        assert_eq!(list.len(), 1);
        assert!(list[0].default && list[0].level == Level::Normal);
    }

    #[test]
    fn claude_levels_and_backup_need_a_key() {
        assert!(!is_offered(CLAUDE, DEFAULT, false));
        assert!(!is_offered(LIGHT, DEFAULT, false));
        assert!(is_offered(CLAUDE, DEFAULT, true));
        assert!(
            !is_offered(BACKUP, DEFAULT, true),
            "the backup is not a level"
        );
        assert!(!is_offered("qwen3.8-max", DEFAULT, true));
        assert_eq!(backup(DEFAULT, false), None);
        assert_eq!(backup(DEFAULT, true), Some(BACKUP));
        assert_eq!(backup(CLAUDE, true), None);
        let list = offered(DEFAULT, true);
        let levels: Vec<Level> = list.iter().map(|c| c.level).collect();
        assert_eq!(levels, [Level::Light, Level::Normal, Level::Ultra]);
        assert_eq!(list.iter().filter(|c| c.expensive).count(), 1);
        assert!(list.iter().any(|c| c.key == CLAUDE && c.expensive));
        assert_eq!(list[1].backup.as_ref().unwrap().key, BACKUP);
    }

    #[test]
    fn kimi_is_normal_with_qwen_behind_it() {
        let list = offered(KIMI, false);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].key, list[0].level), (KIMI, Level::Normal));
        assert_eq!(list[0].backup.as_ref().unwrap().key, DEFAULT);
        assert!(is_offered(KIMI, KIMI, false));
        assert!(!is_offered(DEFAULT, KIMI, true), "Qwen is only the backup");
        assert!(!is_offered(KIMI, DEFAULT, true));
        assert_eq!(profile(KIMI).unwrap().provider_model, KIMI);
    }
}

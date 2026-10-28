//! The three levels a person may pick: Light on Claude Haiku, Normal on the
//! Token Plan, and Ultra on Claude Opus. The Claude ones, and Normal's backup,
//! need an Anthropic key.

use serde::Serialize;

pub const DEFAULT: &str = "qwen3.7-plus";

/// Paid per token from Chief's own account, unlike the flat-rate plan.
pub const CLAUDE: &str = "claude-opus-5.5";

/// Answers for Normal when Qwen fails before anything was shown.
pub const BACKUP: &str = "claude-sonnet-5.5";

const OFFERED: [(&str, &str, Level); 3] = [
    ("claude-haiku-5.5", "Claude Haiku 5.5", Level::Light),
    (DEFAULT, "Qwen 3.7 Plus", Level::Normal),
    (CLAUDE, "Claude Opus 5.5", Level::Ultra),
];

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
    dancho_model::builtin_profile(key)
        .is_some_and(|p| p.provider == dancho_protocol::ProviderKind::Anthropic)
}

pub fn offered(default: &str, claude: bool) -> Vec<Choice> {
    OFFERED
        .iter()
        .filter(|&&(key, _, _)| claude || !is_claude(key))
        .map(|&(key, name, level)| Choice {
            key,
            name,
            level,
            default: key == default,
            expensive: key == CLAUDE,
            backup: backup(key, claude).map(|key| Backup {
                key,
                name: "Claude Sonnet 5.5",
            }),
        })
        .collect()
}

pub fn is_offered(key: &str, claude: bool) -> bool {
    (claude || !is_claude(key)) && OFFERED.iter().any(|&(offered, _, _)| offered == key)
}

/// The model that takes over when `key` fails, if any.
pub fn backup(key: &str, claude: bool) -> Option<&'static str> {
    (claude && key == DEFAULT).then_some(BACKUP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_in_the_catalogue_and_can_read_photos() {
        // The send path does not check for sight, so a blind model here would
        // fail partway into a reply.
        for key in OFFERED.iter().map(|o| o.0).chain([BACKUP]) {
            let profile = dancho_model::builtin_profile(key).unwrap();
            assert!(profile.image_input, "{key}");
        }
        let list = offered(DEFAULT, false);
        assert_eq!(list.len(), 1);
        assert!(list[0].default && list[0].level == Level::Normal);
    }

    #[test]
    fn claude_levels_and_backup_need_a_key() {
        assert!(!is_offered(CLAUDE, false));
        assert!(!is_offered("claude-haiku-5.5", false));
        assert!(is_offered(CLAUDE, true));
        assert!(!is_offered(BACKUP, true), "the backup is not a level");
        assert!(!is_offered("qwen3.8-max", true));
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
}

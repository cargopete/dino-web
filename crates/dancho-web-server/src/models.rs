//! The two levels a person may pick: Normal on the Token Plan, and Ultra on
//! Claude when a key for it is set. Claude also answers for Normal when Qwen
//! fails before anything was shown.

use serde::Serialize;

pub const DEFAULT: &str = "qwen3.7-plus";

/// Paid per token from Chief's own account, unlike the flat-rate plan.
pub const CLAUDE: &str = "claude-opus-5.5";

const OFFERED: [(&str, &str, Level); 2] = [
    (DEFAULT, "Qwen 3.7 Plus", Level::Normal),
    (CLAUDE, "Claude Opus 5.5", Level::Ultra),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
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
}

pub fn offered(default: &str, claude: bool) -> Vec<Choice> {
    OFFERED
        .iter()
        .filter(|&&(key, _, _)| claude || key != CLAUDE)
        .map(|&(key, name, level)| Choice {
            key,
            name,
            level,
            default: key == default,
            expensive: key == CLAUDE,
        })
        .collect()
}

pub fn is_offered(key: &str, claude: bool) -> bool {
    (claude || key != CLAUDE) && OFFERED.iter().any(|&(offered, _, _)| offered == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_levels_are_in_the_catalogue_and_can_read_photos() {
        // The send path no longer checks for sight, so a blind model here would
        // fail partway into a reply.
        for (key, _, _) in OFFERED {
            let profile = dancho_model::builtin_profile(key).unwrap();
            assert!(profile.image_input, "{key}");
        }
        let list = offered(DEFAULT, false);
        assert_eq!(list.len(), 1);
        assert!(list[0].default && list[0].level == Level::Normal);
    }

    #[test]
    fn ultra_is_offered_only_with_a_key_and_is_marked_expensive() {
        assert!(!is_offered(CLAUDE, false));
        assert!(is_offered(CLAUDE, true));
        assert!(!is_offered("qwen3.8-max", true));
        let list = offered(DEFAULT, true);
        assert!(
            list.iter()
                .any(|c| c.key == CLAUDE && c.expensive && c.level == Level::Ultra)
        );
        assert_eq!(list.iter().filter(|c| c.expensive).count(), 1);
    }
}

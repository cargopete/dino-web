//! The chat models a person may pick: the Token Plan's, and Claude when a key
//! for it is set.

use serde::Serialize;

pub const DEFAULT: &str = "qwen3.7-plus";

/// Paid per token from Chief's own account, unlike the flat-rate plan.
pub const CLAUDE: &str = "claude-opus-5.5";

/// In the order offered. The first that can see is the default for photos.
const OFFERED: [(&str, &str); 6] = [
    ("qwen3.7-plus", "Qwen 3.7 Plus"),
    ("qwen3.8-max", "Qwen 3.8 Max"),
    ("qwen3.7-max", "Qwen 3.7 Max"),
    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
    ("glm-5.3", "GLM 5.3"),
    (CLAUDE, "Claude Opus 5.5"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub key: &'static str,
    pub name: &'static str,
    pub vision: bool,
    pub default: bool,
    pub expensive: bool,
}

pub fn offered(default: &str, claude: bool) -> Vec<Choice> {
    OFFERED
        .iter()
        .filter(|&&(key, _)| claude || key != CLAUDE)
        .map(|&(key, name)| Choice {
            key,
            name,
            vision: can_see(key),
            default: key == default,
            expensive: key == CLAUDE,
        })
        .collect()
}

pub fn is_offered(key: &str, claude: bool) -> bool {
    (claude || key != CLAUDE) && OFFERED.iter().any(|&(offered, _)| offered == key)
}

/// From the catalogue, so a profile that gains or loses images is followed.
pub fn can_see(key: &str) -> bool {
    dancho_model::builtin_profile(key).is_some_and(|profile| profile.image_input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_model_is_in_the_catalogue_and_one_is_default() {
        for (key, _) in OFFERED {
            assert!(dancho_model::builtin_profile(key).is_some(), "{key}");
        }
        let list = offered("qwen3.7-plus", false);
        assert_eq!(list.iter().filter(|c| c.default).count(), 1);
        assert!(list[0].vision, "the default can read photos");
        assert!(!can_see("glm-5.3"));
    }

    #[test]
    fn claude_is_offered_only_with_a_key_and_is_marked_expensive() {
        assert!(!is_offered(CLAUDE, false));
        assert!(offered(DEFAULT, false).iter().all(|c| c.key != CLAUDE));
        assert!(is_offered(CLAUDE, true));
        let list = offered(DEFAULT, true);
        assert!(list.iter().any(|c| c.key == CLAUDE && c.expensive));
        assert_eq!(list.iter().filter(|c| c.expensive).count(), 1);
    }
}

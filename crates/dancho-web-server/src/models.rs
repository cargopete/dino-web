//! The chat models a person may pick, all on the one Token Plan key.

use serde::Serialize;

pub const DEFAULT: &str = "qwen3.7-plus";

/// In the order offered. The first that can see is the default for photos.
const OFFERED: [(&str, &str); 5] = [
    ("qwen3.7-plus", "Qwen 3.7 Plus"),
    ("qwen3.8-max", "Qwen 3.8 Max"),
    ("qwen3.7-max", "Qwen 3.7 Max"),
    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
    ("glm-5.3", "GLM 5.3"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub key: &'static str,
    pub name: &'static str,
    pub vision: bool,
    pub default: bool,
}

pub fn offered(default: &str) -> Vec<Choice> {
    OFFERED
        .iter()
        .map(|&(key, name)| Choice {
            key,
            name,
            vision: can_see(key),
            default: key == default,
        })
        .collect()
}

pub fn is_offered(key: &str) -> bool {
    OFFERED.iter().any(|&(offered, _)| offered == key)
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
        let list = offered("qwen3.7-plus");
        assert_eq!(list.iter().filter(|c| c.default).count(), 1);
        assert!(list[0].vision, "the default can read photos");
        assert!(!can_see("glm-5.3"));
    }
}

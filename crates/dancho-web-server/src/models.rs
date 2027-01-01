//! Chat providers available to Smart routing.
use dancho_protocol::ModelProfile;

pub const KIMI: &str = "kimi-k3.1-pro";
pub const MOONSHOT_API_BASE: &str = "https://api.moonshot.ai/v1";
pub const BACKUP: &str = "claude-sonnet-5.5";
/// Sonnet 5.6 is the ceiling: no Opus is routed.
pub const SONNET: &str = "claude-sonnet-5.6";
pub const LIGHT: &str = "claude-haiku-5.5";
pub const DEEPSEEK: &str = "deepseek-flash";
pub const DEEPSEEK_API_BASE: &str = "https://api.deepseek.com/v1";

pub fn profile(key: &str) -> Option<ModelProfile> {
    if key == SONNET {
        let mut profile = dancho_model::builtin_profile(BACKUP)?;
        profile.key = SONNET.into();
        profile.provider_model = "claude-sonnet-5-6".into();
        profile.display_name = "Claude Sonnet 5.6".into();
        profile.context_window_tokens = Some(1_000_000);
        return Some(profile);
    }
    if key == BACKUP {
        let mut profile = dancho_model::builtin_profile(BACKUP)?;
        profile.provider_model = "claude-sonnet-5-6".into();
        return Some(profile);
    }
    match key {
        KIMI | LIGHT | DEEPSEEK => dancho_model::builtin_profile(key),
        _ => None,
    }
}

/// Provider-documented input windows, checked 2027-01-01 against the model lists.
pub fn context_window(key: &str) -> u32 {
    match key {
        KIMI | DEEPSEEK => 1_048_576,
        LIGHT | SONNET | BACKUP => 1_000_000,
        _ => profile(key)
            .and_then(|p| p.context_window_tokens)
            .unwrap_or(0),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Offer {
    pub claude: bool,
    pub moonshot: bool,
    pub deepseek: bool,
}

pub fn routable(key: &str, offer: Offer) -> bool {
    match key {
        KIMI => offer.moonshot,
        BACKUP | LIGHT | SONNET => offer.claude,
        DEEPSEEK => offer.deepseek,
        _ => false,
    }
}

pub fn cheap(offer: Offer) -> &'static str {
    if offer.deepseek { DEEPSEEK } else { KIMI }
}

pub fn is_light(key: &str) -> bool {
    matches!(key, LIGHT | DEEPSEEK)
}

pub fn long_output_tokens(key: &str) -> Option<u32> {
    profile(key)?
        .max_output_tokens
        .map(|tokens| tokens.min(64_000))
}

pub fn backup(key: &str, offer: Offer) -> Option<&'static str> {
    match key {
        KIMI if offer.deepseek => Some(DEEPSEEK),
        DEEPSEEK if offer.moonshot => Some(KIMI),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cheap_never_defaults_to_claude() {
        for mask in 0..8 {
            let offer = Offer {
                claude: mask & 1 != 0,
                moonshot: mask & 2 != 0,
                deepseek: mask & 4 != 0,
            };
            assert_eq!(cheap(offer), if offer.deepseek { DEEPSEEK } else { KIMI });
        }
    }

    #[test]
    fn backups_use_only_available_non_anthropic_providers() {
        for mask in 0..8 {
            let offer = Offer {
                claude: mask & 1 != 0,
                moonshot: mask & 2 != 0,
                deepseek: mask & 4 != 0,
            };
            assert_eq!(backup(KIMI, offer), offer.deepseek.then_some(DEEPSEEK));
            assert_eq!(backup(DEEPSEEK, offer), offer.moonshot.then_some(KIMI));
            assert_eq!(backup(BACKUP, offer), None);
            assert_eq!(backup(LIGHT, offer), None);
        }
    }

    #[test]
    fn chat_profiles_support_photos_and_standard_kimi() {
        for key in [KIMI, BACKUP, LIGHT, DEEPSEEK] {
            assert!(profile(key).unwrap().image_input);
        }
        assert_eq!(profile(KIMI).unwrap().provider_model, KIMI);
    }
}

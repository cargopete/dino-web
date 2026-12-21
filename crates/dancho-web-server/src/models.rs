//! Chat providers available to Smart routing.
use dancho_protocol::ModelProfile;

pub const KIMI: &str = "kimi-k3.1-pro";
pub const MOONSHOT_API_BASE: &str = "https://api.moonshot.ai/v1";
pub const BACKUP: &str = "claude-sonnet-5.5";
pub const LIGHT: &str = "claude-haiku-5.5";
pub const DEEPSEEK: &str = "deepseek-flash";
pub const DEEPSEEK_API_BASE: &str = "https://api.deepseek.com/v1";

pub fn profile(key: &str) -> Option<ModelProfile> {
    match key {
        KIMI | BACKUP | LIGHT | DEEPSEEK => dancho_model::builtin_profile(key),
        _ => None,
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
        BACKUP | LIGHT => offer.claude,
        DEEPSEEK => offer.deepseek,
        _ => false,
    }
}

pub fn cheap(offer: Offer) -> &'static str {
    if offer.deepseek {
        DEEPSEEK
    } else if offer.claude {
        LIGHT
    } else {
        KIMI
    }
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
        KIMI if offer.claude => Some(BACKUP),
        DEEPSEEK if offer.claude => Some(LIGHT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_profiles_support_photos_and_standard_kimi() {
        for key in [KIMI, BACKUP, LIGHT, DEEPSEEK] {
            assert!(profile(key).unwrap().image_input);
        }
        assert_eq!(profile(KIMI).unwrap().provider_model, KIMI);
    }
}

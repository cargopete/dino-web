//! What each reply cost, from its tokens at list price, in USD per million.
//!
//! As of October 2026: Anthropic's from platform.claude.com/docs/en/about-claude/pricing,
//! Qwen's from alibabacloud.com/help/en/model-studio/qwen3-7-plus (international,
//! prompts to 256K), Kimi's as in Dino's evals/MODEL-CHOICE.md.
//! Every provider counts reasoning inside output. Anthropic's cache writes cost
//! 1.25 times input but are reported as plain input, and Haiku's dearer rate for
//! prompts over 100K is not applied, so Claude's figures run slightly low.

use serde::Deserialize;
use serde::Serialize;

use crate::trace::Usage;

#[derive(Debug, Clone, Copy)]
struct Price {
    input: f64,
    cached_input: f64,
    output: f64,
    billed: bool,
}

const fn billed(input: f64, cached_input: f64, output: f64) -> Price {
    Price {
        input,
        cached_input,
        output,
        billed: true,
    }
}

const PRICES: [(&str, Price); 9] = [
    // Keep historical variants priced for saved traces.
    ("kimi-k3.1-pro-highspeed", billed(4.00, 0.20, 20.00)),
    ("kimi-k3.1-pro", billed(2.00, 0.20, 10.00)),
    ("kimi-k3.1-pro-ultra", billed(2.00, 0.20, 10.00)),
    // api-docs.deepseek.com/quick_start/pricing, 2026-12-02: the peak rate; off-peak is half.
    ("deepseek-flash", billed(0.30, 0.006, 1.20)),
    ("claude-haiku-5.5", billed(0.10, 0.01, 0.50)),
    ("claude-sonnet-5.5", billed(2.00, 0.20, 10.00)),
    ("claude-sonnet-5.6", billed(2.00, 0.20, 10.00)),
    ("claude-opus-5.5", billed(4.00, 0.20, 20.00)),
    // The Token Plan is a flat monthly fee: this is what the tokens would have
    // cost, not what they did.
    (
        "qwen3.7-plus",
        Price {
            input: 0.40,
            cached_input: 0.08,
            output: 1.60,
            billed: false,
        },
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub usd: f64,
    /// False for the flat-rate plan, whose `usd` is a list-price figure only.
    pub billed: bool,
}

/// None for a model with no price here.
#[allow(clippy::cast_precision_loss)]
pub fn cost(model: &str, usage: &Usage) -> Option<Cost> {
    // Optional plan overrides have zero marginal spend. No list estimate
    // is published here for these models.
    if matches!(
        model,
        "qwen3.8-max" | "qwen3.7-max" | "deepseek-v4-pro" | "glm-5.3"
    ) {
        return Some(Cost {
            usd: 0.0,
            billed: false,
        });
    }
    let (_, price) = PRICES.iter().find(|(key, _)| *key == model)?;
    let cached = usage.cached_input_tokens.min(usage.input_tokens);
    let usd = ((usage.input_tokens - cached) as f64 * price.input
        + cached as f64 * price.cached_input
        + usage.output_tokens as f64 * price.output)
        / 1_000_000.0;
    Some(Cost {
        usd,
        billed: price.billed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_input_is_priced_apart_from_the_rest() {
        let usage = Usage {
            input_tokens: 1_000_000,
            cached_input_tokens: 600_000,
            output_tokens: 100_000,
            reasoning_tokens: 50_000,
        };
        let kimi = cost("kimi-k3.1-pro", &usage).unwrap();
        // 0.4M at $2, 0.6M at $0.20, 0.1M at $10; reasoning is inside output.
        assert!((kimi.usd - 1.92).abs() < 1e-9, "{}", kimi.usd);
        assert!(kimi.billed);
        assert!((cost("kimi-k3.1-pro-highspeed", &usage).unwrap().usd - 3.72).abs() < 1e-9);
        assert!(!cost("qwen3.7-plus", &usage).unwrap().billed);
        assert_eq!(cost("", &usage), None);
    }

    #[test]
    fn every_offered_model_has_a_price() {
        for model in [
            crate::models::KIMI,
            "kimi-k3.1-pro-highspeed",
            "qwen3.7-plus",
            "claude-opus-5.5",
            crate::models::BACKUP,
            "claude-haiku-5.5",
            crate::models::DEEPSEEK,
            "kimi-k3.1-pro-ultra",
        ] {
            assert!(cost(model, &Usage::default()).is_some(), "{model}");
        }
    }
}

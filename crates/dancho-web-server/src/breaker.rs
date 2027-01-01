//! Per-provider circuit breaker with half-open recovery, and daily spend caps.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::models::{self, DEEPSEEK, KIMI, LIGHT, SONNET};

const TRIP_AFTER: u32 = 2;
const COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Anthropic,
    Moonshot,
    DeepSeek,
}

impl Provider {
    pub fn of(model: &str) -> Option<Self> {
        match model {
            LIGHT | SONNET | models::BACKUP => Some(Self::Anthropic),
            KIMI => Some(Self::Moonshot),
            DEEPSEEK => Some(Self::DeepSeek),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Moonshot => "moonshot",
            Self::DeepSeek => "deepseek",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Closed,
    Open { until: Instant },
    HalfOpen,
}

#[derive(Default)]
struct Slot {
    failures: u32,
    state: Option<State>,
}

#[derive(Default)]
pub struct Breaker {
    slots: Mutex<HashMap<Provider, Slot>>,
}

impl Breaker {
    pub fn allow(&self, provider: Provider) -> bool {
        self.allow_at(provider, Instant::now())
    }

    /// Like allow, but does not take the half-open probe.
    pub fn peek(&self, provider: Provider) -> bool {
        let slots = self.slots.lock().unwrap();
        match slots
            .get(&provider)
            .and_then(|s| s.state)
            .unwrap_or(State::Closed)
        {
            State::Closed => true,
            State::Open { until } => Instant::now() >= until,
            State::HalfOpen => false,
        }
    }

    fn allow_at(&self, provider: Provider, now: Instant) -> bool {
        let mut slots = self.slots.lock().unwrap();
        let slot = slots.entry(provider).or_default();
        match slot.state.unwrap_or(State::Closed) {
            State::Closed => true,
            State::Open { until } if now >= until => {
                slot.state = Some(State::HalfOpen);
                true
            }
            State::Open { .. } | State::HalfOpen => false,
        }
    }

    pub fn success(&self, provider: Provider) {
        let mut slots = self.slots.lock().unwrap();
        let slot = slots.entry(provider).or_default();
        slot.failures = 0;
        slot.state = Some(State::Closed);
    }

    pub fn failure(&self, provider: Provider) {
        self.failure_at(provider, Instant::now());
    }

    fn failure_at(&self, provider: Provider, now: Instant) {
        let mut slots = self.slots.lock().unwrap();
        let slot = slots.entry(provider).or_default();
        if slot.state == Some(State::HalfOpen) {
            slot.state = Some(State::Open {
                until: now + COOLDOWN,
            });
            return;
        }
        slot.failures += 1;
        if slot.failures >= TRIP_AFTER {
            slot.state = Some(State::Open {
                until: now + COOLDOWN,
            });
        }
    }

    pub fn status(&self, provider: Provider) -> &'static str {
        let slots = self.slots.lock().unwrap();
        match slots
            .get(&provider)
            .and_then(|s| s.state)
            .unwrap_or(State::Closed)
        {
            State::Closed => "closed",
            State::Open { .. } => "open",
            State::HalfOpen => "half_open",
        }
    }
}

pub fn daily_cap(provider: Provider) -> Option<f64> {
    let name = match provider {
        Provider::Anthropic => "DANCHO_WEB_SPEND_CAP_ANTHROPIC",
        Provider::Moonshot => "DANCHO_WEB_SPEND_CAP_MOONSHOT",
        Provider::DeepSeek => "DANCHO_WEB_SPEND_CAP_DEEPSEEK",
    };
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaker_trips_then_half_open_recovers() {
        let breaker = Breaker::default();
        let p = Provider::Anthropic;
        let t0 = Instant::now();
        assert!(breaker.allow_at(p, t0));
        breaker.failure_at(p, t0);
        assert!(breaker.allow_at(p, t0));
        breaker.failure_at(p, t0);
        assert!(!breaker.allow_at(p, t0));
        assert_eq!(breaker.status(p), "open");
        let later = t0 + COOLDOWN + Duration::from_secs(1);
        assert!(breaker.allow_at(p, later));
        assert_eq!(breaker.status(p), "half_open");
        assert!(!breaker.allow_at(p, later));
        breaker.success(p);
        assert!(breaker.allow_at(p, later));
        assert_eq!(breaker.status(p), "closed");
    }

    #[test]
    fn half_open_failure_opens_again() {
        let breaker = Breaker::default();
        let p = Provider::DeepSeek;
        let t0 = Instant::now();
        breaker.failure_at(p, t0);
        breaker.failure_at(p, t0);
        let later = t0 + COOLDOWN + Duration::from_secs(1);
        assert!(breaker.allow_at(p, later));
        breaker.failure_at(p, later);
        assert!(!breaker.allow_at(p, later));
        assert_eq!(breaker.status(p), "open");
    }
}

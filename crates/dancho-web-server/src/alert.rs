//! Telling Chief when every model has run out of money or quota.

use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use serde_json::json;

/// One message per stretch of outage, not one per question asked during it.
const QUIET: Duration = Duration::from_hours(1);

/// Whether a failure is the provider refusing to bill the account. Moonshot's
/// empty balance comes back as a 429 that dino does not count as a refusal.
pub fn spent(error: &str) -> bool {
    const MARKERS: [&str; 8] = [
        "refused the account",
        "insufficient balance",
        "exceeded_current_quota",
        "insufficient_quota",
        "exceeded your current quota",
        "arrearage",
        "allocationquota",
        "credit balance is too low",
    ];
    let error = error.to_ascii_lowercase();
    MARKERS.iter().any(|marker| error.contains(marker))
}

pub struct Alerter {
    client: reqwest::Client,
    webhook: String,
    last: Mutex<Option<Instant>>,
}

impl Alerter {
    pub fn new(webhook: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            webhook,
            last: Mutex::new(None),
        }
    }

    /// Posts to the Discord webhook in the background, unless it did so within the hour.
    pub fn send(&self, text: &str) {
        {
            let mut last = self.last.lock().expect("alert time");
            if last.is_some_and(|at| at.elapsed() < QUIET) {
                return;
            }
            *last = Some(Instant::now());
        }
        self.post(text);
    }

    /// Posts in the background, for a caller that keeps its own schedule.
    pub fn post(&self, text: &str) {
        let request = self.request(text);
        tokio::spawn(async move {
            match request
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
            {
                Ok(_) => tracing::info!("sent an alert"),
                Err(error) => tracing::warn!("an alert did not send: {error}"),
            }
        });
    }

    /// Posts and waits, for a caller that must know it arrived.
    pub async fn deliver(&self, text: &str) -> reqwest::Result<()> {
        self.request(text).send().await?.error_for_status()?;
        Ok(())
    }

    fn request(&self, text: &str) -> reqwest::RequestBuilder {
        self.client
            .post(&self.webhook)
            .timeout(Duration::from_secs(15))
            // A forgotten-password note is typed by anyone, so it pings no one.
            .json(&json!({ "content": text, "allowed_mentions": { "parse": [] } }))
    }
}

#[cfg(test)]
mod tests {
    use super::spent;

    #[test]
    fn spent_knows_each_provider_running_dry() {
        assert!(spent(
            "Qwen endpoint returned 429 Too Many Requests: {\"message\": \"Your account org-x is \
             suspended due to insufficient balance\", \"type\": \"exceeded_current_quota_error\"}"
        ));
        assert!(spent("the provider refused the account: Arrearage"));
        assert!(spent(
            "Your credit balance is too low to access the Anthropic API"
        ));
        assert!(!spent("model transport failed: connection reset"));
        assert!(!spent(
            "Qwen endpoint returned 429: rate limit reached, slow down"
        ));
    }
}

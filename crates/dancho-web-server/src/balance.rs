//! Moonshot's prepaid balance, and a warning well before it runs out.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use crate::alert::Alerter;

/// Spending moves the balance by cents an hour, so hourly is soon enough.
const EVERY: Duration = Duration::from_hours(1);
const REMIND: Duration = Duration::from_hours(24);

pub struct Moonshot {
    client: reqwest::Client,
    key: String,
    base: String,
}

impl Moonshot {
    pub fn new(key: String, base: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("a client with only a timeout builds");
        Self { client, key, base }
    }

    /// USD left, or why Moonshot did not say.
    pub async fn balance(&self) -> Result<f64, String> {
        let response = self
            .client
            .get(format!("{}/users/me/balance", self.base))
            .bearer_auth(&self.key)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let body: serde_json::Value = response
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        body["data"]["available_balance"]
            .as_f64()
            .ok_or_else(|| "no data.available_balance in the reply".into())
    }
}

/// Posts when the balance falls below `threshold`, then at most daily while it
/// stays there. A top-up above it starts the next fall afresh.
pub struct LowBalance {
    moonshot: Arc<Moonshot>,
    alerter: Alerter,
    threshold: f64,
    last: Mutex<Option<Instant>>,
}

impl LowBalance {
    /// Its own alerter, so this warning never silences the outage alert.
    pub fn new(moonshot: Arc<Moonshot>, alerter: Alerter, threshold: f64) -> Self {
        Self {
            moonshot,
            alerter,
            threshold,
            last: Mutex::new(None),
        }
    }

    pub async fn check(&self) -> Result<f64, String> {
        let balance = self.moonshot.balance().await?;
        let due = {
            let mut last = self.last.lock().expect("low balance time");
            if balance >= self.threshold {
                *last = None;
                false
            } else if last.is_some_and(|at| at.elapsed() < REMIND) {
                false
            } else {
                *last = Some(Instant::now());
                true
            }
        };
        if due {
            tracing::warn!(balance, "the Moonshot balance is low");
            self.alerter.post(&format!(
                "Moonshot balance is {balance:.2} USD, below {:.2}. Top it up, or Normal \
                 falls back to Qwen when it runs out.",
                self.threshold
            ));
        }
        Ok(balance)
    }

    pub async fn watch(self) {
        let mut every = tokio::time::interval(EVERY);
        loop {
            every.tick().await;
            if let Err(error) = self.check().await {
                tracing::warn!(%error, "could not read the Moonshot balance");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    use super::*;

    async fn serve(app: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn warns_once_per_fall_below_the_threshold() {
        let balance = Arc::new(Mutex::new(10.0_f64));
        let moonshot = serve(axum::Router::new().route(
            "/v1/users/me/balance",
            axum::routing::get({
                let balance = balance.clone();
                move |headers: axum::http::HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer sk-test");
                    let available = *balance.lock().unwrap();
                    axum::Json(serde_json::json!({
                        "code": 0,
                        "data": { "available_balance": available, "cash_balance": available },
                    }))
                }
            }),
        ))
        .await;
        let posts = Arc::new(AtomicUsize::new(0));
        let webhook = serve(axum::Router::new().route(
            "/hook",
            axum::routing::post({
                let posts = posts.clone();
                move |body: String| async move {
                    assert!(body.contains("below 5.00"), "{body}");
                    posts.fetch_add(1, Ordering::SeqCst);
                }
            }),
        ))
        .await;
        let moonshot = Arc::new(Moonshot::new("sk-test".into(), format!("{moonshot}/v1")));
        let low = LowBalance::new(moonshot, Alerter::new(format!("{webhook}/hook")), 5.0);

        let mut seen = Vec::new();
        for available in [10.0, 4.0, 3.0, 6.0, 4.5] {
            *balance.lock().unwrap() = available;
            assert_eq!(low.check().await, Ok(available));
            tokio::time::sleep(Duration::from_millis(100)).await;
            seen.push(posts.load(Ordering::SeqCst));
        }
        assert_eq!(seen, [0, 1, 1, 1, 2]);
    }
}

//! Moonshot's and DeepSeek's prepaid balances, and a warning well before either runs out.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use crate::alert::Alerter;

/// Spending moves the balance by cents an hour, so hourly is soon enough.
const EVERY: Duration = Duration::from_hours(1);
const REMIND: Duration = Duration::from_hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    Moonshot,
    DeepSeek,
}

pub struct Prepaid {
    client: reqwest::Client,
    key: String,
    base: String,
    provider: Provider,
}

impl Prepaid {
    fn new(key: String, base: String, provider: Provider) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("a client with only a timeout builds");
        Self {
            client,
            key,
            base,
            provider,
        }
    }

    pub fn moonshot(key: String, base: String) -> Self {
        Self::new(key, base, Provider::Moonshot)
    }

    pub fn deepseek(key: String, base: String) -> Self {
        Self::new(key, base, Provider::DeepSeek)
    }

    pub fn name(&self) -> &'static str {
        match self.provider {
            Provider::Moonshot => "Moonshot",
            Provider::DeepSeek => "DeepSeek",
        }
    }

    /// USD left, or why the provider did not say.
    pub async fn balance(&self) -> Result<f64, String> {
        let path = match self.provider {
            Provider::Moonshot => "users/me/balance",
            Provider::DeepSeek => "user/balance",
        };
        let response = self
            .client
            .get(format!("{}/{path}", self.base))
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
        match self.provider {
            Provider::Moonshot => body["data"]["available_balance"]
                .as_f64()
                .ok_or_else(|| "no data.available_balance in the reply".into()),
            Provider::DeepSeek => body["balance_infos"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|info| info["currency"] == "USD")
                .and_then(|info| info["total_balance"].as_str()?.parse().ok())
                .ok_or_else(|| "no USD total_balance in the reply".into()),
        }
    }
}

/// Posts when the balance falls below `threshold`, then at most daily while it
/// stays there. A top-up above it starts the next fall afresh.
pub struct LowBalance {
    account: Arc<Prepaid>,
    alerter: Alerter,
    threshold: f64,
    last: Mutex<Option<Instant>>,
}

impl LowBalance {
    /// Its own alerter, so this warning never silences the outage alert.
    pub fn new(account: Arc<Prepaid>, alerter: Alerter, threshold: f64) -> Self {
        Self {
            account,
            alerter,
            threshold,
            last: Mutex::new(None),
        }
    }

    pub async fn check(&self) -> Result<f64, String> {
        let balance = self.account.balance().await?;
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
            let name = self.account.name();
            tracing::warn!(balance, "the {name} balance is low");
            self.alerter.post(&format!(
                "{name} balance is {balance:.2} USD, below {:.2}. Top it up before it runs out; \
                 its models then fail over where they can.",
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
                tracing::warn!(%error, "could not read the {} balance", self.account.name());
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
        let moonshot = Arc::new(Prepaid::moonshot(
            "sk-test".into(),
            format!("{moonshot}/v1"),
        ));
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

    #[tokio::test]
    async fn reads_deepseeks_usd_balance() {
        let deepseek = serve(axum::Router::new().route(
            "/user/balance",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "is_available": true,
                    "balance_infos": [
                        { "currency": "CNY", "total_balance": "10.00" },
                        { "currency": "USD", "total_balance": "97.64" }
                    ],
                }))
            }),
        ))
        .await;
        let account = Prepaid::deepseek("sk-test".into(), deepseek);
        assert_eq!(account.balance().await, Ok(97.64));
        assert_eq!(account.name(), "DeepSeek");
    }
}

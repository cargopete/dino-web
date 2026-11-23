//! A page read in a real browser, for when the plain read is a shell a script
//! fills in. Only then: a site that answered 401 or 403 said no, and a browser
//! is not sent to ask again (#140).
//!
//! The browser goes through dino's guard, so a page cannot reach loopback, the
//! LAN or the tailnet any more than `web_fetch` can.

use std::sync::Arc;
use std::time::Duration;

use dino_browser::Chromium;
use dino_browser::Guard;
use serde_json::json;
use tokio::sync::Mutex;
use tokio::sync::OnceCell;
use tokio::sync::Semaphore;

use super::fetch::Page;

/// Tabs open at once, across every reply.
const TABS: usize = 3;
/// Open, settle and read, all told.
const LIMIT: Duration = Duration::from_secs(25);

struct Renderer {
    guard: Guard,
    browser: Mutex<Option<Chromium>>,
    tabs: Semaphore,
}

static RENDERER: OnceCell<Option<Renderer>> = OnceCell::const_new();

async fn renderer() -> Option<&'static Renderer> {
    RENDERER
        .get_or_init(|| async {
            if std::env::var_os("DANCHO_WEB_NO_BROWSER").is_some()
                || dino_browser::find_binary().is_none()
            {
                return None;
            }
            let guard = Guard::start(Arc::new(super::fetch::is_public)).await.ok()?;
            Some(Renderer {
                guard,
                browser: Mutex::new(None),
                tabs: Semaphore::new(TABS),
            })
        })
        .await
        .as_ref()
}

/// Whether there is a browser to render with on this machine.
pub async fn available() -> bool {
    renderer().await.is_some()
}

/// What the page shows once its scripts have run, or why it could not be read.
pub async fn render(url: &str, language: &str, cap: bool, min_text: usize) -> Result<Page, String> {
    let renderer = renderer().await.ok_or("no browser on this server")?;
    let _tab = renderer
        .tabs
        .acquire()
        .await
        .map_err(|_| "the browser is shutting down")?;
    let page = {
        let mut browser = renderer.browser.lock().await;
        if browser.as_ref().is_none_or(|b| !b.alive()) {
            *browser = Some(
                Chromium::launch_guarded(Some(renderer.guard))
                    .await
                    .map_err(|e| e.to_string())?,
            );
        }
        browser
            .as_ref()
            .expect("browser just started")
            .new_page()
            .await
            .map_err(|e| e.to_string())?
    };
    let read = async {
        page.call("Network.enable", json!({})).await?;
        page.call(
            "Network.setExtraHTTPHeaders",
            json!({ "headers": { "Accept-Language": language } }),
        )
        .await?;
        let landing = page.goto(url).await?;
        Ok::<_, dino_browser::Error>((landing, page.read().await?))
    };
    let result = tokio::time::timeout(LIMIT, read).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), page.close()).await;
    let (landing, reading) = result
        .map_err(|_| format!("the page did not finish drawing in {} s", LIMIT.as_secs()))?
        .map_err(|e| e.to_string())?;
    if let Some(status) = landing.status.filter(|status| *status >= 400) {
        return Err(format!("the page returned {status}"));
    }
    if reading.markdown.trim().chars().count() < min_text {
        return Err("the page gave almost no text even in a browser; use the search result's snippet or another source, \
                    and do not cite this page for what it did not show."
            .to_owned());
    }
    let image = reading
        .meta
        .get("og:image")
        .and_then(|value| value.as_str())
        .filter(|src| src.starts_with("https://") || src.starts_with("http://"))
        .map(str::to_owned);
    Ok(Page {
        url: reading.url,
        title: Some(reading.title).filter(|title| !title.is_empty()),
        text: if cap {
            super::readable::cap(reading.markdown)
        } else {
            reading.markdown
        },
        image,
    })
}

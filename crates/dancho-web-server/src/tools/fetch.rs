//! `web_fetch`: one page, as text, for a stranger's request.
//!
//! The server is the one fetching, so a URL is also a way into whatever network
//! the server sits on. Every hop is resolved first and refused unless all its
//! addresses are public, and the connection is pinned to the addresses checked,
//! so a second DNS answer cannot swap in a private one.

use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::Ipv6Addr;
use std::net::SocketAddr;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use reqwest::redirect;

const MAX_REDIRECTS: usize = 5;
const MAX_DOWNLOAD: usize = 2 * 1024 * 1024;
const MAX_TEXT: usize = 40 * 1024;
const TEXT_WIDTH: usize = 120;

pub struct Page {
    pub url: String,
    pub title: Option<String>,
    pub text: String,
}

pub async fn fetch(raw: &str) -> Result<Page, String> {
    let mut url = Url::parse(raw).map_err(|error| format!("not a URL: {error}"))?;
    for _ in 0..=MAX_REDIRECTS {
        let (host, addrs) = public_addrs(&url).await?;
        let client = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|error| format!("could not build a client: {error}"))?;
        let response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|error| format!("request failed: {error}"))?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or("redirect without a location")?;
            url = url
                .join(location)
                .map_err(|error| format!("bad redirect: {error}"))?;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!("the page returned {}", response.status()));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("text/html")
            .to_ascii_lowercase();
        let body = read_capped(response).await?;
        return to_page(url.as_str(), &content_type, &body);
    }
    Err(format!("more than {MAX_REDIRECTS} redirects"))
}

async fn public_addrs(url: &Url) -> Result<(String, Vec<SocketAddr>), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "only http and https are fetched, not {}",
            url.scheme()
        ));
    }
    let host = url.host_str().ok_or("the URL has no host")?.to_owned();
    let port = url.port_or_known_default().ok_or("the URL has no port")?;
    let lookup = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((lookup, port))
        .await
        .map_err(|error| format!("could not resolve {host}: {error}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("{host} resolves to nothing"));
    }
    if let Some(bad) = addrs.iter().find(|addr| !is_public(addr.ip())) {
        return Err(format!(
            "{host} resolves to {}, which is not public",
            bad.ip()
        ));
    }
    Ok((host, addrs))
}

async fn read_capped(response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("reading the page failed: {error}"))?;
        let room = MAX_DOWNLOAD - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() >= MAX_DOWNLOAD {
            break;
        }
    }
    Ok(body)
}

fn to_page(url: &str, content_type: &str, body: &[u8]) -> Result<Page, String> {
    let kind = content_type.split(';').next().unwrap_or_default().trim();
    let (title, text) = match kind {
        "text/html" | "application/xhtml+xml" => (
            html_title(body),
            html2text::from_read(body, TEXT_WIDTH)
                .map_err(|error| format!("the page could not be read as HTML: {error}"))?,
        ),
        _ if kind.starts_with("text/") || kind.ends_with("json") || kind.ends_with("xml") => {
            (None, String::from_utf8_lossy(body).into_owned())
        }
        _ => return Err(format!("{kind} is not a text page")),
    };
    Ok(Page {
        url: url.to_owned(),
        title,
        text: cap(text),
    })
}

fn cap(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n\n[page truncated]");
    }
    text
}

fn html_title(body: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&body[..body.len().min(64 * 1024)]);
    let lower = head.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let title = head[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!title.is_empty()).then_some(title)
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first == 0x2001 && v6.segments()[1] == 0x0db8)
                || is_nat64(v6))
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

/// `64:ff9b::/96` reaches IPv4 through a translator, possibly a private address.
fn is_nat64(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[0] == 0x64 && s[1] == 0xff9b && s[2..6].iter().all(|&x| x == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_special_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn refuses_loopback_and_other_schemes() {
        let error = fetch("http://127.0.0.1:8787/api/health")
            .await
            .err()
            .unwrap();
        assert!(error.contains("not public"), "{error}");
        let error = fetch("http://localhost/").await.err().unwrap();
        assert!(error.contains("not public"), "{error}");
        let error = fetch("file:///etc/passwd").await.err().unwrap();
        assert!(error.contains("only http and https"), "{error}");
    }

    #[test]
    fn reads_html_title_and_refuses_binary() {
        let page = to_page(
            "https://x.example/",
            "text/html; charset=utf-8",
            b"<html><head><title>\n  Hello  world </title></head><body><p>Body text</p></body></html>",
        )
        .unwrap();
        assert_eq!(page.title.as_deref(), Some("Hello world"));
        assert!(page.text.contains("Body text"));
        assert!(to_page("https://x.example/a.png", "image/png", b"\x89PNG").is_err());
    }

    #[test]
    fn caps_long_text_on_a_char_boundary() {
        let text = cap("é".repeat(MAX_TEXT));
        assert!(text.ends_with("[page truncated]"));
    }
}

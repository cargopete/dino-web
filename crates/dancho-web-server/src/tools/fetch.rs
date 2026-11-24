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

use encoding_rs::Encoding;
use encoding_rs::UTF_8;
use futures_util::StreamExt;
use reqwest::Url;
use reqwest::redirect;

use super::readable;

const MAX_REDIRECTS: usize = 5;
const MAX_DOWNLOAD: usize = 2 * 1024 * 1024;
/// A cut PDF or spreadsheet cannot be read at all, so it gets more room than a page.
const MAX_FILE: usize = 20 * 1024 * 1024;
/// A page with less readable text than this was not really read: a shell that
/// a script fills in. parliament.bg gave 52 characters and was cited for the
/// Constitution.
const MIN_PAGE: usize = 200;
/// How long a site may take to start answering. Of 124 pages read in production
/// the slowest took 5.3 s in all; an airline's took the whole 20 and failed.
const FIRST_BYTE: Duration = Duration::from_secs(8);

/// What a fetch brought back: a page's text, or a PDF or spreadsheet still to be read.
pub enum Fetched {
    Page(Page),
    File {
        url: String,
        bytes: Vec<u8>,
        media_type: &'static str,
        /// The name the server gave it, if any.
        filename: Option<String>,
    },
}

pub struct Page {
    pub url: String,
    pub title: Option<String>,
    pub text: String,
    /// Its `og:image`, made absolute, when it is a web address.
    pub image: Option<String>,
}

/// Hosts that answer an automated reader with 401 or 403 whatever it sends, so
/// there is no point spending a 20-second fetch to discover it. Not a policy
/// and not exhaustive; it only saves time on the ones seen doing it, and the
/// page is still cited from its search snippet. Extend it as more turn up.
const KNOWN_BLOCKERS: &[&str] = &["reuters.com", "apnews.com"];

fn blocks_automated_reads(host: &str) -> bool {
    KNOWN_BLOCKERS
        .iter()
        .any(|root| host == *root || host.ends_with(&format!(".{root}")))
}

/// What to tell the model when a page will not be read, so it falls back to the
/// snippet or another source rather than retrying the same site.
fn blocked(host: &str, status: Option<reqwest::StatusCode>) -> String {
    match status {
        Some(status) => format!(
            "the page returned {status}; {host} blocks automated reading. \
             Use the search result's snippet, or find the same story elsewhere by its headline or the \
             source it cites, rather than retrying it or searching this site again."
        ),
        None => format!(
            "{host} blocks automated reading, so fetching it will not work. \
             Use the search result's snippet, or find the same story elsewhere by its headline or the \
             source it cites, rather than retrying it or searching this site again."
        ),
    }
}

/// `language` is the Accept-Language to send: a shop with several storefronts
/// otherwise answers in whichever it guesses, prices included.
pub async fn fetch(raw: &str, language: &str) -> Result<Fetched, String> {
    fetch_with(raw, language, Reach::ANSWER).await
}

/// How much a fetch keeps.
#[derive(Clone, Copy)]
pub struct Reach {
    page: usize,
    file: usize,
    /// Cut a page's text to what a reply can use.
    cap: bool,
    /// Word and slide files too, which a reply's reader does not take.
    office: bool,
}

impl Reach {
    const ANSWER: Self = Self {
        page: MAX_DOWNLOAD,
        file: MAX_FILE,
        cap: true,
        office: false,
    };
    /// A page or file kept as a project source, read whole.
    pub const SOURCE: Self = Self {
        page: 16 * 1024 * 1024,
        file: crate::images::MAX_PROJECT_FILE_BYTES,
        cap: false,
        office: true,
    };
}

pub async fn fetch_with(raw: &str, language: &str, reach: Reach) -> Result<Fetched, String> {
    let mut url = Url::parse(raw).map_err(|error| format!("not a URL: {error}"))?;
    if let Some(host) = url.host_str()
        && blocks_automated_reads(host)
    {
        return Err(blocked(host, None));
    }
    for _ in 0..=MAX_REDIRECTS {
        let (host, addrs) = public_addrs(&url).await?;
        let client = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|error| format!("could not build a client: {error}"))?;
        let request = client
            .get(url.clone())
            .header(reqwest::header::ACCEPT_LANGUAGE, language)
            .send();
        let response = tokio::time::timeout(FIRST_BYTE, request)
            .await
            .map_err(|_| format!("no answer in {} s", FIRST_BYTE.as_secs()))?
            .map_err(|error| format!("request failed: {error}"))?;
        if response.status().is_redirection() {
            let location = location(response.headers()).ok_or("redirect without a location")?;
            url = url
                .join(location)
                .map_err(|error| format!("bad redirect: {error}"))?;
            continue;
        }
        if !response.status().is_success() {
            let status = response.status();
            // 401/403 is a bot block, 429 a rate limit, 451 a legal block:
            // retrying the same site will not help, so send the model elsewhere.
            if matches!(status.as_u16(), 401 | 403 | 429 | 451) {
                let host = url.host_str().unwrap_or(raw);
                return Err(blocked(host, Some(status)));
            }
            return Err(format!("the page returned {status}"));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("text/html")
            .to_ascii_lowercase();
        if let Some(media_type) = file_kind(&url, &content_type, reach.office) {
            let filename = attachment_name(response.headers());
            let (bytes, cut) = read_capped(response, reach.file).await?;
            if cut {
                return Err(format!(
                    "the file is over {} MB, too large to read",
                    reach.file / (1024 * 1024)
                ));
            }
            return Ok(Fetched::File {
                url: url.to_string(),
                bytes,
                media_type,
                filename,
            });
        }
        let (body, _) = read_capped(response, reach.page).await?;
        let page = to_page(&url, &content_type, &body, reach.cap);
        let html = content_type.starts_with("text/html")
            || content_type.starts_with("application/xhtml+xml");
        if page.is_err() && html && super::render::available().await {
            return super::render::render(url.as_str(), language, reach.cap, MIN_PAGE)
                .await
                .map(Fetched::Page);
        }
        return page.map(Fetched::Page);
    }
    Err(format!("more than {MAX_REDIRECTS} redirects"))
}

/// A page's HTML as it came, in its own encoding decoded, for a reader that
/// parses the markup itself. Only public addresses, as for `fetch`.
pub async fn fetch_html(raw: &str, user_agent: &str) -> Result<String, String> {
    let mut url = Url::parse(raw).map_err(|error| format!("not a URL: {error}"))?;
    for _ in 0..=MAX_REDIRECTS {
        let (host, addrs) = public_addrs(&url).await?;
        let client = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .user_agent(user_agent)
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|error| format!("could not build a client: {error}"))?;
        let response = client
            .get(url.clone())
            .header(reqwest::header::ACCEPT_LANGUAGE, "bg-BG,bg;q=0.9")
            .send()
            .await
            .map_err(|error| format!("request failed: {error}"))?;
        if response.status().is_redirection() {
            let location = location(response.headers()).ok_or("redirect without a location")?;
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
        let (body, _) = read_capped(response, MAX_DOWNLOAD).await?;
        return Ok(decode(&content_type, &body));
    }
    Err(format!("more than {MAX_REDIRECTS} redirects"))
}

/// The `filename*` or `filename` of a Content-Disposition, without its path.
fn attachment_name(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let value = std::str::from_utf8(
        headers
            .get(reqwest::header::CONTENT_DISPOSITION)?
            .as_bytes(),
    )
    .ok()?;
    let mut plain = None;
    for part in value.split(';').map(str::trim) {
        if let Some(encoded) = part.strip_prefix("filename*=") {
            let encoded = encoded.split_once("''").map_or(encoded, |(_, name)| name);
            if let Ok(name) = percent_decode(encoded) {
                return clean_name(&name);
            }
        } else if let Some(name) = part.strip_prefix("filename=") {
            plain = clean_name(name.trim_matches('"'));
        }
    }
    plain
}

fn clean_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn percent_decode(text: &str) -> Result<String, std::string::FromUtf8Error> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out)
}

/// Where a redirect leads. Bulgarian sites send a Cyrillic address as raw
/// UTF-8, which `HeaderValue::to_str` refuses.
fn location(headers: &reqwest::header::HeaderMap) -> Option<&str> {
    std::str::from_utf8(headers.get(reqwest::header::LOCATION)?.as_bytes()).ok()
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

/// The body up to `limit` bytes, and whether there was more.
async fn read_capped(response: reqwest::Response, limit: usize) -> Result<(Vec<u8>, bool), String> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("reading the page failed: {error}"))?;
        let room = limit - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if chunk.len() > room {
            return Ok((body, true));
        }
    }
    Ok((body, false))
}

fn to_page(url: &Url, content_type: &str, body: &[u8], cap: bool) -> Result<Page, String> {
    let kind = content_type.split(';').next().unwrap_or_default().trim();
    let mut image = None;
    let (title, text) = match kind {
        "text/html" | "application/xhtml+xml" => {
            let html = decode(content_type, body);
            let text = readable::readable(&html, url)?;
            let scrap = text.trim();
            if scrap.chars().count() < MIN_PAGE {
                let gave = if scrap.is_empty() {
                    String::new()
                } else {
                    format!(" All it gave: {scrap}")
                };
                return Err(format!(
                    "the page gave almost no text, so it probably needs a browser to draw it; \
                     use the search result's snippet or another source, and do not cite this \
                     page for what it did not show.{gave}"
                ));
            }
            image = html_image(&html, url);
            (html_title(&html), text)
        }
        _ if kind.starts_with("text/") || kind.ends_with("json") || kind.ends_with("xml") => {
            (None, decode(content_type, body))
        }
        _ => return Err(format!("{kind} is not a text page")),
    };
    Ok(Page {
        url: url.to_string(),
        title,
        text: if cap { readable::cap(text) } else { text },
        image,
    })
}

/// A PDF or spreadsheet, by its type or else by its name: bnb.bg serves its
/// .xlsx series as text/plain.
fn file_kind(url: &Url, content_type: &str, office: bool) -> Option<&'static str> {
    use crate::docs::{DOCX, ODS, PPTX, XLS, XLSX};
    let kind = content_type.split(';').next().unwrap_or_default().trim();
    let named = url
        .path()
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match (kind, named.as_str()) {
        ("application/pdf", _) | (_, "pdf") => Some("application/pdf"),
        (XLSX, _) | (_, "xlsx") => Some(XLSX),
        (XLS, _) | (_, "xls") => Some(XLS),
        (ODS, _) | (_, "ods") => Some(ODS),
        (DOCX, _) | (_, "docx") if office => Some(DOCX),
        (PPTX, _) | (_, "pptx") if office => Some(PPTX),
        _ => None,
    }
}

/// The body as text, in the encoding the server or the page names. Older
/// Bulgarian sites such as lex.bg are windows-1251, which read as UTF-8 is a
/// page of replacement characters.
fn decode(content_type: &str, body: &[u8]) -> String {
    let named = content_type
        .split(';')
        .skip(1)
        .find_map(|part| part.trim().strip_prefix("charset="))
        .and_then(|label| Encoding::for_label(label.trim_matches(['"', '\'']).as_bytes()))
        .or_else(|| meta_charset(body));
    named.unwrap_or(UTF_8).decode(body).0.into_owned()
}

/// The `charset=` a page's own `<meta>` gives, for a server that names none.
fn meta_charset(body: &[u8]) -> Option<&'static Encoding> {
    let head = String::from_utf8_lossy(&body[..body.len().min(4096)]).to_ascii_lowercase();
    let at = head.find("charset=")? + "charset=".len();
    let label: String = head[at..]
        .trim_start_matches(['"', '\''])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    Encoding::for_label(label.as_bytes())
}

fn html_title(html: &str) -> Option<String> {
    let mut end = html.len().min(64 * 1024);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let head = &html[..end];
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

/// The picture the page names for sharing, which on a shop's product page is the
/// product. Only an `http(s)` address is kept, never a `data:` or `javascript:` one.
fn html_image(html: &str, base: &Url) -> Option<String> {
    let mut end = html.len().min(64 * 1024);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let head = &html[..end];
    let lower = head.to_ascii_lowercase();
    let wanted = [
        "og:image",
        "og:image:url",
        "og:image:secure_url",
        "twitter:image",
    ];
    let mut from = 0;
    while let Some(at) = lower[from..].find("<meta") {
        let start = from + at;
        let close = start + lower[start..].find('>')?;
        let tag = &head[start..close];
        from = close;
        let names =
            ["property", "name"].map(|key| attribute(tag, key).map(str::to_ascii_lowercase));
        if !names.iter().flatten().any(|n| wanted.contains(&n.as_str())) {
            continue;
        }
        let Some(content) = attribute(tag, "content") else {
            continue;
        };
        let decoded = content.replace("&amp;", "&");
        let Ok(url) = base.join(decoded.trim()) else {
            continue;
        };
        if matches!(url.scheme(), "http" | "https") {
            return Some(url.to_string());
        }
    }
    None
}

/// One attribute's value in a tag, quoted either way, its name in any case.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name) {
        let start = from + at;
        from = start + name.len();
        let before = lower[..start].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = lower[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let value_at = tag.len() - rest.trim_start().len();
        let quote = tag[value_at..].chars().next()?;
        if quote == '"' || quote == '\'' {
            let body = &tag[value_at + 1..];
            return body.find(quote).map(|end| &body[..end]);
        }
        let body = &tag[value_at..];
        return Some(body.split_whitespace().next().unwrap_or_default());
    }
    None
}

pub(super) fn is_public(ip: IpAddr) -> bool {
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
    fn a_cyrillic_redirect_is_followed() {
        let mut headers = reqwest::header::HeaderMap::new();
        let raw = "https://nova.bg/news/view/2026/11/02/557750/президентски-избори/";
        headers.insert(
            reqwest::header::LOCATION,
            reqwest::header::HeaderValue::from_bytes(raw.as_bytes()).unwrap(),
        );
        let base = Url::parse("https://nova.bg/news/view/2026/11/02/557750/").unwrap();
        let next = base.join(location(&headers).unwrap()).unwrap();
        assert!(next.path().ends_with("/557750/%D0%BF%D1%80%D0%B5%D0%B7%D0%B8%D0%B4%D0%B5%D0%BD%D1%82%D1%81%D0%BA%D0%B8-%D0%B8%D0%B7%D0%B1%D0%BE%D1%80%D0%B8/"));
    }

    #[test]
    fn files_are_known_by_type_or_by_name() {
        let at = |path: &str| Url::parse(&format!("https://www.bnb.bg{path}")).unwrap();
        let xlsx = at("/bnb_download/dep_q_dyn_type_eur_bg.xlsx");
        assert_eq!(
            file_kind(&xlsx, "text/plain", false),
            Some(crate::docs::XLSX)
        );
        assert_eq!(
            file_kind(&at("/a"), "application/pdf; qs=0.1", false),
            Some("application/pdf")
        );
        assert_eq!(
            file_kind(&at("/report.PDF"), "application/octet-stream", false),
            Some("application/pdf")
        );
        assert_eq!(file_kind(&at("/index.htm"), "text/html", false), None);
        let docx = at("/notes.docx");
        assert_eq!(file_kind(&docx, "application/octet-stream", false), None);
        assert_eq!(
            file_kind(&docx, "application/octet-stream", true),
            Some(crate::docs::DOCX)
        );
    }

    #[test]
    fn a_page_names_its_picture() {
        let base = Url::parse("https://shop.example/bg/sofa-riga").unwrap();
        let page = |head: &str| {
            html_image(
                &format!("<html><head>{head}</head><body></body></html>"),
                &base,
            )
        };
        assert_eq!(
            page(r#"<meta property="og:image" content="/img/riga.jpg?w=800&amp;h=600">"#)
                .as_deref(),
            Some("https://shop.example/img/riga.jpg?w=800&h=600")
        );
        assert_eq!(
            page("<META CONTENT='https://cdn.example/a.png' NAME='twitter:image'>").as_deref(),
            Some("https://cdn.example/a.png")
        );
        assert_eq!(
            page(
                r#"<meta property="og:title" content="Riga"><meta property="og:image" content="javascript:alert(1)">"#
            ),
            None
        );
        assert_eq!(page(r#"<meta name="description" content="x.jpg">"#), None);
    }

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
    async fn a_known_blocker_is_not_even_fetched() {
        let error = fetch("https://www.reuters.com/world/", "bg")
            .await
            .err()
            .unwrap();
        assert!(error.contains("blocks automated reading"), "{error}");
        assert!(blocks_automated_reads("reuters.com"));
        assert!(blocks_automated_reads("www.apnews.com"));
        assert!(!blocks_automated_reads("notreuters.com"));
        assert!(!blocks_automated_reads("example.com"));
    }

    #[tokio::test]
    async fn refuses_loopback_and_other_schemes() {
        let error = fetch("http://127.0.0.1:8787/api/health", "bg")
            .await
            .err()
            .unwrap();
        assert!(error.contains("not public"), "{error}");
        let error = fetch("http://localhost/", "bg").await.err().unwrap();
        assert!(error.contains("not public"), "{error}");
        let error = fetch("file:///etc/passwd", "bg").await.err().unwrap();
        assert!(error.contains("only http and https"), "{error}");
    }

    #[test]
    fn reads_html_title_and_refuses_binary() {
        let html = format!(
            "<html><head><title>\n  Hello  world </title></head><body><p>Body text. {}</p></body></html>",
            "More of it. ".repeat(20)
        );
        let page = to_page(
            &Url::parse("https://x.example/").unwrap(),
            "text/html; charset=utf-8",
            html.as_bytes(),
            true,
        )
        .unwrap();
        assert_eq!(page.title.as_deref(), Some("Hello world"));
        assert!(page.text.contains("Body text"));
        let png = Url::parse("https://x.example/a.png").unwrap();
        assert!(to_page(&png, "image/png", b"\x89PNG", true).is_err());
    }

    #[test]
    fn a_windows_1251_page_is_read_in_its_own_letters() {
        let html = format!(
            "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1251\">\
             <title>Закон за държавния служител</title></head><body><p>{}</p></body></html>",
            "Държавен служител е лице, което заема платена щатна длъжност. ".repeat(6)
        );
        let (body, _, _) = encoding_rs::WINDOWS_1251.encode(&html);
        let url = Url::parse("https://lex.example/law").unwrap();
        for content_type in ["text/html; charset=windows-1251", "text/html"] {
            let page = to_page(&url, content_type, &body, true).unwrap();
            assert_eq!(page.title.as_deref(), Some("Закон за държавния служител"));
            assert!(
                page.text.contains("Държавен служител е лице"),
                "{}",
                page.text
            );
            assert!(!page.text.contains('\u{fffd}'));
        }
    }

    #[tokio::test]
    #[ignore = "reaches the internet and needs a browser"]
    async fn a_page_drawn_by_script_is_read_in_a_browser() {
        let Ok(Fetched::Page(page)) = fetch("https://www.ebag.bg/", "bg").await else {
            panic!("ebag.bg was not read");
        };
        assert!(page.text.chars().count() > 200, "{}", page.text);
    }

    #[test]
    fn a_page_with_next_to_no_text_is_not_a_page_read() {
        let error = to_page(
            &Url::parse("https://spa.example/const").unwrap(),
            "text/html; charset=utf-8",
            b"<html><head><title>Parliament.bg</title></head><body><div id=\"app\">Loading</div></body></html>",
            true,
        )
        .err()
        .unwrap();
        assert!(error.contains("almost no text"), "{error}");
        assert!(error.ends_with("Loading"), "{error}");
        // A short plain file is all there is of it, and is read.
        let toml = Url::parse("https://raw.example/Cargo.toml").unwrap();
        assert!(to_page(&toml, "text/plain", b"[package]", true).is_ok());
    }
}

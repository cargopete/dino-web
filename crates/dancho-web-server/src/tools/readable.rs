//! A fetched page cut down to what a person would read: navigation, scripts,
//! banners, footers and reference lists dropped, links kept where they name
//! something, and the rest capped.

use std::collections::HashMap;
use std::collections::HashSet;

use ego_tree::NodeId;
use ego_tree::iter::Edge;
use html5ever::QualName;
use html5ever::local_name;
use html5ever::ns;
use reqwest::Url;
use scraper::ElementRef;
use scraper::Html;
use scraper::Node;
use scraper::node::Element;
use scraper::node::Text;

/// Roughly 5K tokens of Bulgarian. Of the shop, news, recipe, weather and
/// forum pages measured for #57 all but one fit whole once extracted; the cap
/// bites on long encyclopaedia articles and pages padded with legal text.
pub const MAX_CHARS: usize = 15_000;
/// Lines are not wrapped: the model does not need them, and a wrap can split a URL.
const TEXT_WIDTH: usize = 1000;
/// Left with less than this, and a tenth of what it had, the pruning has eaten
/// the page, and the whole body is read instead.
const MIN_READABLE: usize = 200;

const DROPPED: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "iframe", "object", "embed", "canvas",
    "video", "audio", "picture", "img", "source", "link", "meta", "button", "input", "select",
    "textarea", "option", "nav", "aside", "dialog",
];

const DROPPED_ROLES: &[&str] = &[
    "navigation",
    "banner",
    "contentinfo",
    "dialog",
    "alertdialog",
    "complementary",
    "search",
    "menu",
    "menubar",
];

/// Whole words of a class or id that mark page furniture rather than content.
const BOILERPLATE: &[&str] = &[
    "cookie",
    "cookies",
    "consent",
    "gdpr",
    "newsletter",
    "subscribe",
    "popup",
    "modal",
    "overlay",
    "social",
    "share",
    "sharing",
    "navbar",
    "menu",
    "megamenu",
    "submenu",
    "sidebar",
    "breadcrumb",
    "breadcrumbs",
    "related",
    "recommended",
    "upsell",
    "crosssell",
    "advert",
    "ads",
    "filter",
    "filters",
    "facets",
    "pagination",
    "reference",
    "references",
    "reflist",
    "editsection",
    "navbox",
    "catlinks",
];

const BLOCKS: &[&str] = &[
    "address",
    "article",
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "li",
    "main",
    "ol",
    "p",
    "section",
    "table",
    "td",
    "th",
    "tr",
    "ul",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// The page's readable text, uncapped.
pub fn readable(html: &str, base: &Url) -> Result<String, String> {
    let mut doc = Html::parse_document(html);
    let body = find_body(&doc);
    let lengths = text_lengths(&doc, body);
    let total = lengths.get(&body).copied().unwrap_or(0);
    let mut dropped = Vec::new();
    collect_dropped(&doc, body, false, (&lengths, total), &mut dropped);
    for id in dropped {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.detach();
        }
    }
    let lengths = text_lengths(&doc, body);
    let left = lengths.get(&body).copied().unwrap_or(0);
    if left < MIN_READABLE && left * 10 < total {
        let mut whole = Html::parse_document(html);
        let body = find_body(&whole);
        return finish(&mut whole, body, base);
    }
    let root = content_root(&doc, body, &lengths);
    finish(&mut doc, root, base)
}

fn finish(doc: &mut Html, root: NodeId, base: &Url) -> Result<String, String> {
    let lengths = text_lengths(doc, root);
    rewrite_links(doc, root, base, &lengths);
    mark_struck(doc, root);
    flatten_tables(doc, root);
    render(doc, root)
}

/// The first `MAX_CHARS` characters, cut at a line end where one is near, with
/// a note saying how much was left out.
pub fn cap(text: String) -> String {
    let total = text.chars().count();
    if total <= MAX_CHARS {
        return text;
    }
    let end = text
        .char_indices()
        .nth(MAX_CHARS)
        .map_or(text.len(), |(index, _)| index);
    let end = text[..end]
        .rfind('\n')
        .filter(|&line| line * 10 >= end * 9)
        .unwrap_or(end);
    let kept = text[..end].chars().count();
    format!(
        "{}\n\n[Page shortened: the first {kept} of {total} characters are shown and the last {} \
         left out. For one item or section, read its own page.]",
        text[..end].trim_end(),
        total - kept
    )
}

fn render(doc: &Html, root: NodeId) -> Result<String, String> {
    let fragment = doc
        .tree
        .get(root)
        .and_then(ElementRef::wrap)
        .map(|element| element.html())
        .ok_or("the page has no body")?;
    let text = html2text::config::plain_no_decorate()
        .unicode_strikeout(false)
        .string_from_read(fragment.as_bytes(), TEXT_WIDTH)
        .map_err(|error| format!("the page could not be read as HTML: {error}"))?;
    Ok(tidy(&text))
}

fn find_body(doc: &Html) -> NodeId {
    let root = doc.root_element();
    root.descendants()
        .find(|node| {
            node.value()
                .as_element()
                .is_some_and(|element| element.name() == "body")
        })
        .map_or(root.id(), |node| node.id())
}

/// Characters of visible text under every node from `root` down.
fn text_lengths(doc: &Html, root: NodeId) -> HashMap<NodeId, usize> {
    let mut lengths = HashMap::new();
    let Some(root) = doc.tree.get(root) else {
        return lengths;
    };
    let mut stack = vec![0];
    for edge in root.traverse() {
        match edge {
            Edge::Open(node) => {
                let own = node
                    .value()
                    .as_text()
                    .map_or(0, |text| text.trim().chars().count());
                stack.push(own);
            }
            Edge::Close(node) => {
                let len = stack.pop().unwrap_or(0);
                lengths.insert(node.id(), len);
                if let Some(parent) = stack.last_mut() {
                    *parent += len;
                }
            }
        }
    }
    lengths
}

fn collect_dropped(
    doc: &Html,
    id: NodeId,
    in_content: bool,
    (lengths, total): (&HashMap<NodeId, usize>, usize),
    out: &mut Vec<NodeId>,
) {
    let Some(node) = doc.tree.get(id) else {
        return;
    };
    for child in node.children() {
        match child.value() {
            Node::Comment(_) => out.push(child.id()),
            Node::Element(element) => {
                let name = element.name();
                let in_content = in_content || matches!(name, "main" | "article");
                // A wrapper whose class happens to say "sidebar" can hold the whole page.
                let small = lengths.get(&child.id()).copied().unwrap_or(0) * 2 < total;
                if is_dropped(element, in_content) || (is_boilerplate(element) && small) {
                    out.push(child.id());
                } else {
                    collect_dropped(doc, child.id(), in_content, (lengths, total), out);
                }
            }
            _ => {}
        }
    }
}

fn is_dropped(element: &Element, in_content: bool) -> bool {
    let name = element.name();
    DROPPED.contains(&name)
        || (!in_content && matches!(name, "header" | "footer"))
        || element.attr("hidden").is_some()
        || element.attr("aria-hidden") == Some("true")
        || element
            .attr("role")
            .is_some_and(|role| DROPPED_ROLES.contains(&role.trim()))
        || element.attr("style").is_some_and(|style| {
            let style: String = style.split_whitespace().collect();
            style.contains("display:none") || style.contains("visibility:hidden")
        })
}

fn is_boilerplate(element: &Element) -> bool {
    element
        .attr("class")
        .into_iter()
        .chain(element.attr("id"))
        .flat_map(|value| value.split(|c: char| !c.is_ascii_alphanumeric()))
        .any(|word| BOILERPLATE.contains(&word.to_ascii_lowercase().as_str()))
}

/// `main`, or the one `article`, when it holds a fair share of the page, and
/// otherwise the whole body: a shop's price and its description are often
/// siblings, and choosing the denser one alone loses the price.
fn content_root(doc: &Html, body: NodeId, lengths: &HashMap<NodeId, usize>) -> NodeId {
    let len = |id: &NodeId| lengths.get(id).copied().unwrap_or(0);
    let total = len(&body);
    let Some(node) = doc.tree.get(body) else {
        return body;
    };
    let named = |wanted: &str| -> Vec<NodeId> {
        node.descendants()
            .filter(|node| {
                node.value().as_element().is_some_and(|element| {
                    element.name() == wanted
                        || (wanted == "main" && element.attr("role") == Some("main"))
                })
            })
            .map(|node| node.id())
            .collect()
    };
    if let Some(main) = named("main").into_iter().max_by_key(len)
        && len(&main) * 4 >= total
    {
        return main;
    }
    if let [article] = named("article")[..]
        && len(&article) * 4 >= total
    {
        return article;
    }
    body
}

/// Keeps a link where it names something on its own, such as a heading, a
/// list entry or a product card, and drops it from running prose, where the
/// words say enough and the URLs would double a Wikipedia article.
fn rewrite_links(doc: &mut Html, root: NodeId, base: &Url, lengths: &HashMap<NodeId, usize>) {
    let anchors: Vec<NodeId> = doc
        .tree
        .get(root)
        .into_iter()
        .flat_map(|node| node.descendants())
        .filter(|node| {
            node.value()
                .as_element()
                .is_some_and(|element| element.name() == "a")
        })
        .map(|node| node.id())
        .collect();
    let mut page = base.clone();
    page.set_fragment(None);
    let mut seen = HashSet::new();
    for id in anchors {
        let target = link_target(doc, id, base, lengths)
            .filter(|url| *url != page && seen.insert(url.to_string()));
        let label = target.as_ref().and_then(|_| label_node(doc, id));
        let Some(mut anchor) = doc.tree.get_mut(id) else {
            continue;
        };
        if let Node::Element(element) = anchor.value() {
            element.attrs.retain(|(name, _)| &*name.local != "href");
        }
        let (Some(url), Some(label)) = (target, label) else {
            continue;
        };
        let Some(mut label) = doc.tree.get_mut(label) else {
            continue;
        };
        let close = text(&format!("]({})", display_url(&url)));
        if label.value().is_text() {
            label.insert_before(text("["));
            label.insert_after(close);
        } else {
            label.prepend(text("["));
            label.append(close);
        }
    }
}

fn link_target(
    doc: &Html,
    id: NodeId,
    base: &Url,
    lengths: &HashMap<NodeId, usize>,
) -> Option<Url> {
    let len = |id: NodeId| lengths.get(&id).copied().unwrap_or(0);
    let node = doc.tree.get(id)?;
    let href = node.value().as_element()?.attr("href")?;
    let mut url = base.join(href.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || len(id) < 3 {
        return None;
    }
    url.set_fragment(None);
    let standalone = node.ancestors().find_map(|ancestor| {
        let name = ancestor.value().as_element()?.name();
        if HEADINGS.contains(&name) {
            Some(true)
        } else if BLOCKS.contains(&name) {
            Some(len(id) * 10 >= len(ancestor.id()) * 9)
        } else {
            None
        }
    });
    (has_blocks(doc, id) || standalone.unwrap_or(true)).then_some(url)
}

fn has_blocks(doc: &Html, id: NodeId) -> bool {
    doc.tree.get(id).is_some_and(|node| {
        node.descendants().skip(1).any(|node| {
            node.value()
                .as_element()
                .is_some_and(|element| BLOCKS.contains(&element.name()))
        })
    })
}

/// What the link's brackets go around: the whole anchor when it is inline,
/// and a card's heading, or else its first words.
fn label_node(doc: &Html, id: NodeId) -> Option<NodeId> {
    if !has_blocks(doc, id) {
        return Some(id);
    }
    let node = doc.tree.get(id)?;
    let is_heading = |node: &ego_tree::NodeRef<Node>| {
        node.value()
            .as_element()
            .is_some_and(|element| HEADINGS.contains(&element.name()))
    };
    let is_words = |node: &ego_tree::NodeRef<Node>| {
        node.value()
            .as_text()
            .is_some_and(|text| !text.trim().is_empty())
    };
    node.descendants()
        .find(is_heading)
        .or_else(|| node.descendants().find(is_words))
        .map(|node| node.id())
}

/// Cyrillic paths stay readable instead of tripling in length as `%D0%..`;
/// ASCII escapes such as `%20` and `%29` are left alone so the Markdown holds.
fn display_url(url: &Url) -> String {
    let raw = url.as_str().as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let decoded = (raw[i] == b'%')
            .then(|| raw.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())
            .filter(|&byte| byte >= 0x80);
        if let Some(byte) = decoded {
            out.push(byte);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| url.to_string())
}

/// A shop's old price is struck through; without a mark it reads as a second price.
fn mark_struck(doc: &mut Html, root: NodeId) {
    let struck: Vec<NodeId> = doc
        .tree
        .get(root)
        .into_iter()
        .flat_map(|node| node.descendants())
        .filter(|node| {
            node.value()
                .as_element()
                .is_some_and(|element| matches!(element.name(), "s" | "del" | "strike"))
        })
        .map(|node| node.id())
        .collect();
    for id in struck {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.prepend(text("~~"));
            node.append(text("~~"));
        }
    }
}

/// Borders and column padding were half of a Wikipedia infobox; a row as one
/// line of cells between `|` says the same.
fn flatten_tables(doc: &mut Html, root: NodeId) {
    let parts: Vec<(NodeId, bool, bool)> = doc
        .tree
        .get(root)
        .into_iter()
        .flat_map(|node| node.descendants())
        .filter_map(|node| {
            let name = node.value().as_element()?.name();
            let cell = matches!(name, "td" | "th");
            let row = matches!(
                name,
                "table" | "thead" | "tbody" | "tfoot" | "tr" | "caption"
            );
            let after_cell = cell
                && node
                    .prev_siblings()
                    .any(|sibling| sibling.value().is_element());
            (cell || row).then_some((node.id(), cell, after_cell))
        })
        .collect();
    for (id, cell, after_cell) in parts {
        let Some(mut node) = doc.tree.get_mut(id) else {
            continue;
        };
        if after_cell {
            node.prepend(text(" | "));
        }
        if let Node::Element(element) = node.value() {
            let local = if cell {
                local_name!("span")
            } else {
                local_name!("div")
            };
            element.name = QualName::new(None, ns!(html), local);
        }
    }
}

fn text(value: &str) -> Node {
    Node::Text(Text { text: value.into() })
}

/// Trailing padding off every line, no line twice in a row (a shop repeats its
/// discount badge on every gallery slide), and at most one blank line in a row.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = None;
    for line in text.lines().map(str::trim_end) {
        if last == Some(line) || (line.is_empty() && last.is_none()) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
        last = Some(line);
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(html: &str) -> String {
        readable(
            html,
            &Url::parse("https://shop.example/divani/bergen").unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn a_product_page_keeps_its_name_price_and_dimensions_and_loses_the_furniture() {
        let text = read(include_str!("fixtures/product.html"));
        for kept in [
            "# Ъглов диван Берген",
            "~~829 €~~ 499 €",
            "Ширина: 210 см",
            "Пакет 1 | 125/75/60 см | 29 кг",
            "Монтаж 15 €",
        ] {
            assert!(text.contains(kept), "{kept} missing from:\n{text}");
        }
        for gone in [
            "Бисквитки",
            "Всички категории",
            "Абонирай се",
            "Подобни продукти",
            "Диван Делано",
            "© Мебели",
            "gtag(",
            ".price{",
        ] {
            assert!(!text.contains(gone), "{gone} left in:\n{text}");
        }
        assert_eq!(text.matches("-39 %").count(), 1, "{text}");
    }

    #[test]
    fn a_category_page_keeps_each_card_with_its_link_and_price() {
        let text = read(include_str!("fixtures/category.html"));
        assert!(
            text.contains("### [Диван Берген](https://shop.example/divani/bergen-2)"),
            "{text}"
        );
        assert!(
            text.contains("### [Диван Марс](https://shop.example/divani/mars)"),
            "{text}"
        );
        assert!(text.contains("584 €"), "{text}");
        assert!(!text.contains("Филтри"), "{text}");
    }

    #[test]
    fn an_article_is_read_from_main_with_prose_links_as_plain_words() {
        let text = read(include_str!("fixtures/article.html"));
        assert!(
            text.starts_with("# Балотажът започна с по-ниска активност"),
            "{text}"
        );
        assert!(text.contains("според Тренд е 4,1%"), "{text}");
        assert!(!text.contains("https://news.example/trend"), "{text}");
        assert!(
            text.contains("[Активността на първия тур](https://shop.example/parvi-tur)"),
            "{text}"
        );
        for gone in ["Последни новини", "Приемам", "[1]", "Източници"]
        {
            assert!(!text.contains(gone), "{gone} left in:\n{text}");
        }
    }

    #[test]
    fn links_are_absolute_readable_and_given_once() {
        let text = read(
            "<body><ul><li><a href='/продукти/маса'>Маса Алина</a></li>\
             <li><a href='/продукти/маса'>Маса Алина</a></li>\
             <li><a href='javascript:void(0)'>Отвори</a></li>\
             <li><a href='#top'>Нагоре към началото</a></li>\
             <li><a href='?page=2'>2</a></li></ul>\
             <p>Достатъчно текст, за да не се чете цялата страница наново, още и още думи, \
             които запълват мястото, докато стигнат границата от двеста знака, още малко и \
             още малко, почти сме там, вече сме там.</p></body>",
        );
        assert_eq!(
            text.matches("[Маса Алина](https://shop.example/продукти/маса)")
                .count(),
            1,
            "{text}"
        );
        assert!(text.contains("* Отвори"), "{text}");
        assert!(text.contains("* Нагоре към началото"), "{text}");
        assert!(!text.contains("page=2"), "{text}");
    }

    #[test]
    fn a_page_the_pruning_would_empty_is_read_whole() {
        let text = read("<body><nav><h1>Цена 120 €</h1></nav></body>");
        assert!(text.contains("Цена 120 €"), "{text}");
    }

    #[test]
    fn the_cap_says_how_much_was_left_out() {
        let line = "Ред от една дълга страница.\n";
        let text = line.repeat(MAX_CHARS / line.chars().count() + 100);
        let total = text.chars().count();
        let capped = cap(text);
        let note = capped.rsplit("\n\n").next().unwrap();
        let kept = capped.chars().count() - note.chars().count() - 2;
        assert!(kept <= MAX_CHARS && kept > MAX_CHARS * 9 / 10, "{kept}");
        assert!(note.contains(&format!("of {total} characters")), "{note}");
        assert!(
            capped[..capped.len() - note.len()]
                .trim_end()
                .ends_with('.')
        );
        assert_eq!(cap("кратко".into()), "кратко");
    }
}

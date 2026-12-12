//! What is done to a finished reply's text before it is stored.

use std::fmt::Write as _;

use crate::db::Source;
use crate::lang::Lang;

const OPEN: &str = "<suggestions>";
const CLOSE: &str = "</suggestions>";
pub const MAX_SUGGESTIONS: usize = 4;
const MAX_SUGGESTION_CHARS: usize = 80;

const TOPIC_OPEN: &str = "<topic>";
const TOPIC_CLOSE: &str = "</topic>";
const MAX_TOPIC_CHARS: usize = 80;

/// Takes a `<topic>New title</topic>` tag out of the reply, wherever it is:
/// the model's title for a chat whose subject has just changed.
pub fn split_topic(text: &str) -> (String, Option<String>) {
    let Some(start) = text.find(TOPIC_OPEN) else {
        return (text.to_owned(), None);
    };
    let rest = &text[start + TOPIC_OPEN.len()..];
    let (inner, after) = rest.find(TOPIC_CLOSE).map_or((rest, ""), |end| {
        (&rest[..end], &rest[end + TOPIC_CLOSE.len()..])
    });
    let topic = inner.split_whitespace().collect::<Vec<_>>().join(" ");
    let topic = (!topic.is_empty() && topic.chars().count() <= MAX_TOPIC_CHARS).then_some(topic);
    let text = format!("{}{}", text[..start].trim_end(), after.trim_end());
    (text.trim_end().to_owned(), topic)
}

/// Takes every `<suggestions>a | b</suggestions>` block off the reply. Kimi
/// sometimes writes one block per suggestion rather than one for all.
pub fn split_suggestions(text: &str) -> (String, Vec<String>) {
    let mut kept = String::with_capacity(text.len());
    let mut suggestions: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        kept.push_str(&rest[..start]);
        let inner = &rest[start + OPEN.len()..];
        // An unclosed block ends where the next one opens, or with the reply.
        let (inner, after) = match (inner.find(CLOSE), inner.find(OPEN)) {
            (Some(end), next) if next.is_none_or(|next| end < next) => {
                (&inner[..end], &inner[end + CLOSE.len()..])
            }
            (_, Some(next)) => (&inner[..next], &inner[next..]),
            (_, None) => (inner, ""),
        };
        for suggestion in suggestion_parts(inner)
            .into_iter()
            .map(|s| s.trim().trim_start_matches(['-', '*']).trim())
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_SUGGESTION_CHARS)
        {
            if !suggestions.iter().any(|s| s == suggestion) {
                suggestions.push(suggestion.to_owned());
            }
        }
        rest = after;
    }
    kept.push_str(rest);
    suggestions.truncate(MAX_SUGGESTIONS);
    (kept.trim_end().to_owned(), suggestions)
}

/// A block's suggestions, split on newlines and on each `|` that is not part
/// of maths: `$…$`, or an absolute value such as `ln|x|` written tight.
fn suggestion_parts(block: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut maths = false;
    let mut skip_to = 0;
    for (i, c) in block.char_indices() {
        if i < skip_to {
            continue;
        }
        match c {
            '$' => maths = !maths,
            '\n' => {
                parts.push(&block[start..i]);
                start = i + 1;
                maths = false;
            }
            '|' if !maths => {
                let after = &block[i + 1..];
                let tight_close = after.find(['|', '\n']).filter(|&end| {
                    end > 0
                        && end <= 30
                        && after[end..].starts_with('|')
                        && !after[end + 1..].starts_with(char::is_alphanumeric)
                        && !after.starts_with(char::is_whitespace)
                        && !after[..end].ends_with(char::is_whitespace)
                });
                if let Some(end) = tight_close {
                    skip_to = i + 1 + end + 1;
                } else {
                    parts.push(&block[start..i]);
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    parts.push(&block[start..]);
    parts
}

/// Turns a bare `[3]` into `[3](url of source 3)`. Some models cite by number
/// alone, which the browser cannot follow, and some give a target that is none
/// of the sources, such as `[3](contract.pdf)` or a made-up URL, which is
/// pointed at source 3 too.
pub fn link_citations(text: &str, sources: &[Source]) -> String {
    if sources.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            out.push_str(line);
        } else {
            let mut linked = String::with_capacity(line.len());
            link_line(line, sources, &mut linked);
            out.push_str(&without_repeated_citations(&linked));
        }
    }
    out
}

/// Numbers the linked citations in the order the reply first gives them, as
/// the sources are listed under it, so a reader meets 1, 2, 3 rather than 17
/// and then 12. Sources the reply never cites keep their order after the rest.
/// Call it after [`link_citations`], which has made every number a link.
pub fn renumber(text: &str, sources: &[Source]) -> (String, Vec<Source>) {
    let mut order: Vec<usize> = Vec::new();
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced {
            for (_, _, k) in cited(line, sources) {
                if !order.contains(&k) {
                    order.push(k);
                }
            }
        }
    }
    if order.iter().enumerate().all(|(i, &k)| i == k) {
        return (text.to_owned(), sources.to_vec());
    }
    let uncited: Vec<usize> = (0..sources.len()).filter(|k| !order.contains(k)).collect();
    order.extend(uncited);
    let mut new = vec![0; sources.len()];
    for (place, &k) in order.iter().enumerate() {
        new[k] = place;
    }
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            out.push_str(line);
            continue;
        }
        let mut copied = 0;
        for (start, close, k) in cited(line, sources) {
            out.push_str(&line[copied..start]);
            let _ = write!(out, "[{}", new[k] + 1);
            copied = close;
        }
        out.push_str(&line[copied..]);
    }
    let sources = order.into_iter().map(|k| sources[k].clone()).collect();
    (out, sources)
}

/// Each `[n](url of source n)` in a line, as (start, index of its `]`, n - 1).
pub(crate) fn cited(line: &str, sources: &[Source]) -> Vec<(usize, usize, usize)> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let digits = bytes[i + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let close = i + 1 + digits;
        if (1..=3).contains(&digits)
            && bytes.get(close) == Some(&b']')
            && bytes.get(close + 1) == Some(&b'(')
            && let Ok(n) = line[i + 1..close].parse::<usize>()
            && let Some(source) = n.checked_sub(1).and_then(|k| sources.get(k))
            && line[close + 2..].starts_with(&format!("{})", source.url))
        {
            found.push((i, close, n - 1));
        }
        i = close.max(i + 1);
    }
    found
}

/// Takes the links off citations of pages that failed to load in this reply:
/// the claim was never checked against them. A page read in the same reply
/// under the same title, such as the same law on another site, takes the
/// citation instead. Gives the text and the URLs whose links came off.
pub fn uncite_failed(text: &str, sources: &[Source], failed: &[String]) -> (String, Vec<String>) {
    let dropped: Vec<&Source> = sources
        .iter()
        .filter(|s| !s.read && failed.contains(&s.url) && text.contains(&format!("]({})", s.url)))
        .collect();
    if dropped.is_empty() {
        return (text.to_owned(), Vec::new());
    }
    let mut out = text.to_owned();
    for source in &dropped {
        let target = format!("]({})", source.url);
        let instead = sources
            .iter()
            .position(|s| s.read && same_title(&s.title, &source.title));
        let mut rebuilt = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(at) = rest.find(&target) {
            let Some(open) = rest[..at].rfind('[') else {
                break;
            };
            let label = &rest[open + 1..at];
            let numbered = !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit());
            let before = &rest[..open];
            match instead {
                Some(k) if numbered => {
                    let _ = write!(rebuilt, "{before}[{}]({})", k + 1, sources[k].url);
                }
                Some(k) => {
                    let _ = write!(rebuilt, "{before}[{label}]({})", sources[k].url);
                }
                None if numbered => rebuilt.push_str(before.trim_end_matches(' ')),
                None => {
                    rebuilt.push_str(before);
                    rebuilt.push_str(label);
                }
            }
            rest = &rest[at + target.len()..];
        }
        rebuilt.push_str(rest);
        out = rebuilt;
    }
    (out, dropped.iter().map(|s| s.url.clone()).collect())
}

/// Two page titles name one document: the same words, or one holding all of
/// the other's when that has three or more.
fn same_title(a: &str, b: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    !short.is_empty()
        && (short == long || (short.len() >= 3 && short.iter().all(|w| long.contains(w))))
}

/// The pages `text` links to that the model knew only from a search result's
/// line: it cited them without having read them.
pub fn cited_unread<'a>(text: &str, sources: &'a [Source]) -> Vec<&'a str> {
    sources
        .iter()
        .filter(|source| !source.read && links(text, &source.url))
        .map(|source| source.url.as_str())
        .collect()
}

/// Whether `text` gives `url`, as a link's target or bare; a longer address
/// that begins the same is another page.
pub fn links(text: &str, url: &str) -> bool {
    text.match_indices(url).any(|(at, _)| {
        let mut after = text[at + url.len()..].chars();
        match after.next() {
            Some('.' | '?' | ':') => !after.next().is_some_and(char::is_alphanumeric),
            Some(c) => !(c.is_alphanumeric() || "/-_%=&#~+".contains(c)),
            None => true,
        }
    })
}

/// Whether a reply says something an unread page would have to bear out: a
/// number in its own words, or that it was checked or confirmed.
pub fn needs_reading(text: &str) -> bool {
    says_checked(text)
        || text.lines().any(|line| {
            let line = line.trim_start();
            let unlisted = line.trim_start_matches(|c: char| c.is_ascii_digit());
            let line = unlisted.strip_prefix(". ").unwrap_or(line);
            // A link's address and a citation's number are not figures.
            line.split("](").enumerate().any(|(i, part)| {
                let part = match (i, part.split_once(')')) {
                    (0, _) | (_, None) => part,
                    (_, Some((_, rest))) => rest,
                };
                let part = part
                    .rsplit_once('[')
                    .filter(|(_, label)| label.bytes().all(|b| b.is_ascii_digit()))
                    .map_or(part, |(before, _)| before);
                part.split_whitespace()
                    .filter(|word| !word.contains("://"))
                    .any(|word| word.contains(|c: char| c.is_ascii_digit()))
            })
        })
}

/// Whether a reply may be saying it checked or confirmed something.
pub fn says_checked(text: &str) -> bool {
    const SAYS_CHECKED: &[&str] = &[
        "confirm",
        "verif",
        "checked",
        "official",
        "потвърд",
        "провер",
        "официалн",
    ];
    let lower = text.to_lowercase();
    SAYS_CHECKED.iter().any(|word| lower.contains(word))
}

/// Adds the line naming the pages whose figures are unchecked.
pub fn say_unchecked(text: &mut String, urls: &[&str], lang: Lang) {
    let pages: Vec<String> = urls
        .iter()
        .map(|url| {
            let host = reqwest::Url::parse(url).ok().and_then(|u| {
                u.host_str()
                    .map(|h| h.trim_start_matches("www.").to_owned())
            });
            format!("[{}]({url})", host.as_deref().unwrap_or(url))
        })
        .collect();
    text.truncate(text.trim_end().len());
    text.push_str(&lang.unread_pages(&pages.join(", ")));
}

/// A stored reply without that line, and the pages it named, so that a
/// continued reply says it once, at its end.
pub fn take_unchecked(text: &str) -> (String, Vec<&str>) {
    let found = [Lang::En, Lang::Bg]
        .iter()
        .filter_map(|lang| text.rfind(lang.unread_lead()))
        .max()
        .filter(|&at| !text[at..].trim_start().contains("\n\n"));
    let Some(at) = found else {
        return (text.to_owned(), Vec::new());
    };
    // An address may hold brackets, so one ends only where the list goes on or stops.
    let named = text[at..]
        .split("](")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find("), [").or_else(|| rest.find("). "))?;
            Some(&rest[..end])
        })
        .collect();
    (text[..at].to_owned(), named)
}

/// Drops a numbered citation whose URL the same line already links by name,
/// as in `[See the sofa](u) [3](u)`, which shows one page twice, and one that
/// repeats the citation just before it, as in `[1](u) [1](u)`.
fn without_repeated_citations(line: &str) -> String {
    // Each link as (start, end past its `)`, label, target).
    let mut links: Vec<(usize, usize, &str, &str)> = Vec::new();
    let mut from = 0;
    while let Some(at) = line[from..].find("](").map(|at| from + at) {
        let target_start = at + 2;
        let Some(end) = line[target_start..].find(')').map(|e| target_start + e) else {
            break;
        };
        if let Some(start) = line[..at].rfind('[') {
            links.push((
                start,
                end + 1,
                &line[start + 1..at],
                &line[target_start..end],
            ));
        }
        from = end + 1;
    }
    let numbered = |label: &str| !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit());
    let named: Vec<&str> = links
        .iter()
        .filter(|(_, _, label, _)| !numbered(label))
        .map(|&(_, _, _, target)| target)
        .collect();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut previous: Option<(usize, &str, &str)> = None;
    for &(start, end, label, target) in &links {
        let repeats = previous.is_some_and(|(prev_end, prev_label, prev_target)| {
            prev_label == label && prev_target == target && line[prev_end..start].trim().is_empty()
        });
        if numbered(label) && (named.contains(&target) || repeats) && start >= copied {
            out.push_str(line[copied..start].trim_end_matches(' '));
            copied = end;
        }
        previous = Some((end, label, target));
    }
    out.push_str(&line[copied..]);
    out
}

fn link_line(line: &str, sources: &[Source], out: &mut String) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let digits = bytes[i + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let close = i + 1 + digits;
        let before = line[..i].chars().next_back();
        let numbered = (1..=3).contains(&digits)
            && bytes.get(close) == Some(&b']')
            && !before.is_some_and(char::is_alphanumeric);
        if numbered {
            let n: usize = line[i + 1..close].parse().unwrap_or(0);
            // A target that is a source keeps its URL and takes that source's
            // number; any other target, or none, is pointed at source n.
            let (end, linked) = if bytes.get(close + 1) == Some(&b'(') {
                match line[close + 2..].find(')').map(|at| close + 2 + at) {
                    Some(at) => match source_index(&line[close + 2..at], sources) {
                        Some(k) if k + 1 == n => (None, None),
                        Some(k) => (Some(at), Some((k + 1, &sources[k]))),
                        None => (Some(at), numbered_source(n, sources)),
                    },
                    None => (None, None),
                }
            } else {
                (Some(close), numbered_source(n, sources))
            };
            if let (Some(end), Some((number, source))) = (end, linked) {
                out.push_str(&line[copied..i]);
                let _ = write!(out, "[{number}]({})", source.url);
                copied = end + 1;
            }
        }
        i = close.max(i + 1);
    }
    out.push_str(&line[copied..]);
}

fn source_index(target: &str, sources: &[Source]) -> Option<usize> {
    sources.iter().position(|s| s.url == target.trim())
}

fn numbered_source(n: usize, sources: &[Source]) -> Option<(usize, &Source)> {
    n.checked_sub(1)
        .and_then(|k| sources.get(k))
        .map(|source| (n, source))
}

/// Russian words Kimi slips into Bulgarian that are not Bulgarian words too.
const RUSSIAN: &[&str] = &[
    "есть",
    "тоже",
    "очень",
    "сейчас",
    "здесь",
    "если",
    "потому",
    "только",
    "сегодня",
    "спасибо",
    "хорошо",
    "конечно",
    "всегда",
    "нибудь",
    "чтобы",
];

/// Words a reply should not contain: any that mixes Latin and Cyrillic letters,
/// like "Изbral", and in a Bulgarian reply any in a CJK script, in Russian (with
/// ы, э or ё, which Bulgarian lacks, or on the [`RUSSIAN`] list) or a
/// [`latin_filler`] word. An English reply may quote Japanese or Chinese on purpose.
pub fn foreign_words(text: &str, lang: Lang) -> Vec<String> {
    let mut found: Vec<String> = if lang == Lang::Bg {
        latin_filler(text)
    } else {
        Vec::new()
    };
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let cjk = word.chars().any(is_cjk);
        let cyrillic = word.chars().any(is_cyrillic);
        let latin = word.chars().any(|c| c.is_ascii_alphabetic());
        let bg = lang == Lang::Bg;
        let russian = bg
            && cyrillic
            && (word
                .chars()
                .any(|c| matches!(c, 'ы' | 'э' | 'ё' | 'Ы' | 'Э' | 'Ё'))
                || RUSSIAN.contains(&word.to_lowercase().as_str()));
        if ((cjk && bg) || (cyrillic && latin) || russian) && !found.iter().any(|f| f == word) {
            found.push(word.to_owned());
        }
    }
    found
}

/// The language a reply is written in, by its letters, else the one it was asked in.
/// A Bulgarian answer to an English interface is still held to Bulgarian (#400).
pub fn written_in(text: &str, asked: Lang) -> Lang {
    let cyrillic = text.chars().filter(|&c| is_cyrillic(c)).count();
    let latin = text.chars().filter(char::is_ascii_alphabetic).count();
    if cyrillic > 0 && cyrillic >= 2 * latin {
        Lang::Bg
    } else if latin > 0 && latin >= 2 * cyrillic {
        Lang::En
    } else {
        asked
    }
}

/// Lower-case Latin-letter words set in running Bulgarian, like "а netto резултатът":
/// a Cyrillic word on each side with only spaces between. A name or brand has a
/// capital, and a gloss, code, formula or link is set off by punctuation.
fn latin_filler(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut words: Vec<(usize, &str)> = Vec::new();
        let mut start = None;
        for (at, c) in line.char_indices().chain([(line.len(), ' ')]) {
            match (c.is_alphanumeric(), start) {
                (true, None) => start = Some(at),
                (false, Some(from)) => {
                    words.push((from, &line[from..at]));
                    start = None;
                }
                _ => {}
            }
        }
        let spaced = |a: (usize, &str), b: (usize, &str)| {
            line[a.0 + a.1.len()..b.0].chars().all(|c| c == ' ')
        };
        let cyrillic = |w: &str| w.chars().all(is_cyrillic);
        for i in 1..words.len().saturating_sub(1) {
            let word = words[i].1;
            let filler = word.len() >= 3 && word.bytes().all(|b| b.is_ascii_lowercase());
            if filler
                && cyrillic(words[i - 1].1)
                && cyrillic(words[i + 1].1)
                && spaced(words[i - 1], words[i])
                && spaced(words[i], words[i + 1])
                && !found.iter().any(|f| f == word)
            {
                found.push(word.to_owned());
            }
        }
    }
    found
}

/// Lower-case English words in a Bulgarian reply, which a call reads out in
/// English. A capital marks a name or brand, which is said as it is written.
pub fn spoken_latin(text: &str, lang: Lang) -> Vec<String> {
    if lang != Lang::Bg {
        return Vec::new();
    }
    let mut found: Vec<String> = Vec::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let english = word.len() >= 4 && word.bytes().all(|b| b.is_ascii_lowercase());
        if english && !found.iter().any(|f| f == word) {
            found.push(word.to_owned());
        }
    }
    found
}

/// The lines holding any of `words`, in order and without repeats.
/// Spells the Latin letters of a half-Cyrillic word in Cyrillic, "мrazове" as
/// "мразове", for when the repair model's answer could not be used. A word with
/// a letter of no single reading (q, w, x, y) is left alone.
pub fn cyrillic_spelling(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut fixed: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut flush = |word: &mut String, out: &mut String| {
        let mixed = word.chars().any(is_cyrillic) && word.chars().any(|c| c.is_ascii_alphabetic());
        match mixed.then(|| spelled(word)).flatten() {
            Some(spelling) => {
                if !fixed.contains(word) {
                    fixed.push(word.clone());
                }
                out.push_str(&spelling);
            }
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    (out, fixed)
}

fn spelled(word: &str) -> Option<String> {
    const PAIRS: [(&str, char); 9] = [
        ("sht", 'щ'),
        ("sh", 'ш'),
        ("ch", 'ч'),
        ("zh", 'ж'),
        ("ts", 'ц'),
        ("yu", 'ю'),
        ("ya", 'я'),
        ("ju", 'ю'),
        ("ja", 'я'),
    ];
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    'next: while i < chars.len() {
        let c = chars[i];
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let upper = c.is_ascii_uppercase();
        let case = |l: char| {
            if upper {
                l.to_uppercase().next().unwrap_or(l)
            } else {
                l
            }
        };
        for (latin, letter) in PAIRS {
            let n = latin.len();
            if i + n <= chars.len()
                && chars[i..i + n].iter().all(char::is_ascii_alphabetic)
                && chars[i..i + n]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase()
                    == latin
            {
                out.push(case(letter));
                i += n;
                continue 'next;
            }
        }
        let letter = match c.to_ascii_lowercase() {
            'a' => 'а',
            'b' => 'б',
            'c' => 'ц',
            'd' => 'д',
            'e' => 'е',
            'f' => 'ф',
            'g' => 'г',
            'h' => 'х',
            'i' => 'и',
            'j' => 'й',
            'k' => 'к',
            'l' => 'л',
            'm' => 'м',
            'n' => 'н',
            'o' => 'о',
            'p' => 'п',
            'r' => 'р',
            's' => 'с',
            't' => 'т',
            'u' => 'у',
            'v' => 'в',
            'z' => 'з',
            _ => return None,
        };
        out.push(case(letter));
        i += 1;
    }
    Some(out)
}

/// The two Bulgarian rules a reply can be held to without a dictionary: "във"/"със"
/// before a word starting with в/ф or с/з, and „…“ for straight quotes around Cyrillic.
/// Code, fenced or inline, is left alone.
pub fn bulgarian_typography(text: &str) -> String {
    let mut fenced = false;
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                return line.to_owned();
            }
            if fenced {
                return line.to_owned();
            }
            line.split('`')
                .enumerate()
                .map(|(i, piece)| {
                    if i % 2 == 0 {
                        quotes(&prepositions(piece))
                    } else {
                        piece.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("`")
        })
        .collect();
    lines.join("\n")
}

/// One correction a proofreader proposed: `text` as it stands, `context` around it.
#[derive(Debug, serde::Deserialize)]
pub struct Proof {
    #[serde(alias = "old")]
    pub text: String,
    #[serde(default)]
    pub context: String,
    #[serde(alias = "new")]
    pub fix: String,
}

/// The first complete JSON array of corrections in an answer, wherever prose
/// or other brackets stand before or after it.
pub fn parse_proofs(answer: &str) -> Option<Vec<Proof>> {
    answer.match_indices('[').find_map(|(at, _)| {
        serde_json::Deserializer::from_str(&answer[at..])
            .into_iter::<Vec<Proof>>()
            .next()?
            .ok()
    })
}

/// Whether the person asked for a copy as written, which no one may correct: a
/// copying verb together with a cue that it must stay exact. Either alone is an
/// ordinary question («какво значи дословно…»).
pub fn asks_verbatim(question: &str) -> bool {
    let q = question.to_lowercase();
    let has = |cues: &[&str]| cues.iter().any(|cue| q.contains(cue));
    let copies = has(&[
        "препиши",
        "преписва",
        "копирай",
        "повтори",
        "напиши",
        "copy",
        "repeat",
        "transcribe",
        "type out",
        "reproduce",
    ]);
    let exactly = has(&[
        "дословно",
        "дума по дума",
        "точно както",
        "както е",
        "без да поправяш",
        "без да редактираш",
        "без промени",
        "word for word",
        "verbatim",
        "exactly as written",
        "exactly as it is",
    ]);
    copies && exactly
}

/// The lines of a question long enough to be a passage the person pasted in
/// (the caller keeps those that also stand in the reply).
pub fn pasted_lines(question: &str) -> Vec<&str> {
    question
        .lines()
        .map(str::trim)
        .filter(|line| line.chars().count() >= 20)
        .collect()
}

/// Whether a correction lands in a passage the person pasted: `pasted` holds their
/// long lines that stand verbatim in the reply. The proof's `context` is matched when
/// it has one, otherwise its `text` as a whole word. An empty `text` never is.
pub fn is_pasted(pasted: &[&str], proof: &Proof) -> bool {
    if proof.text.trim().is_empty() {
        return false;
    }
    pasted.iter().any(|line| {
        if proof.context.trim().is_empty() {
            contains_word(line, &proof.text)
        } else {
            line.contains(proof.context.as_str())
        }
    })
}

/// Whether `word` stands in `line` with no letter or digit against either end.
fn contains_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// Puts the proofreader's corrections into `text` where each is unambiguous and
/// touches only words: never code, links, numbers or Markdown. Returns the text
/// and what was changed and refused, as "old → new".
pub fn apply_proofs(text: &str, proofs: &[Proof]) -> (String, Vec<String>, Vec<String>) {
    let guarded = guarded_spans(text);
    let mut placed: Vec<(usize, usize, &str)> = Vec::new();
    let (mut applied, mut refused) = (Vec::new(), Vec::new());
    for proof in proofs {
        let said = format!("{} → {}", proof.text, proof.fix);
        let at = safe_fix(&proof.text, &proof.fix)
            .then(|| locate(text, proof))
            .flatten();
        let Some(start) = at else {
            refused.push(said);
            continue;
        };
        let end = start + proof.text.len();
        let clash = guarded.iter().any(|&(s, e)| start < e && s < end)
            || placed.iter().any(|&(s, e, _)| start < e && s < end);
        if clash {
            refused.push(said);
            continue;
        }
        placed.push((start, end, &proof.fix));
        applied.push(said);
    }
    placed.sort_by_key(|&(start, _, _)| std::cmp::Reverse(start));
    let mut out = text.to_owned();
    for (start, end, fix) in placed {
        out.replace_range(start..end, fix);
    }
    (out, applied, refused)
}

fn locate(text: &str, proof: &Proof) -> Option<usize> {
    if !proof.context.is_empty()
        && let Some(inner) = proof.context.find(&proof.text)
        && text.matches(proof.context.as_str()).count() == 1
        && let Some(at) = text.find(&proof.context)
    {
        return Some(at + inner);
    }
    (text.matches(proof.text.as_str()).count() == 1).then(|| text.find(&proof.text))?
}

/// A fix changes words alone: the same digits and Markdown, no new Latin letters, no essay.
fn safe_fix(old: &str, new: &str) -> bool {
    let kept = |c: char| c.is_ascii_digit() || "[]()`*#|$_<>/\\".contains(c);
    let latin = |s: &str| s.chars().filter(char::is_ascii_alphabetic).count();
    !old.trim().is_empty()
        && old != new
        && old.chars().count() <= 80
        && new.chars().count() <= old.chars().count() * 2 + 20
        && old
            .chars()
            .filter(|&c| kept(c))
            .eq(new.chars().filter(|&c| kept(c)))
        && latin(new) <= latin(old)
        && !old.contains('\n')
        && !new.contains('\n')
}

/// Byte ranges no correction may touch: fenced and inline code, links and URLs.
fn guarded_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut offset = 0;
    let mut fence: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            match fence.take() {
                Some(start) => spans.push((start, offset + line.len())),
                None => fence = Some(offset),
            }
        } else if fence.is_none() {
            let mut tick = None;
            for (i, c) in line.char_indices() {
                if c == '`' {
                    match tick.take() {
                        Some(start) => spans.push((offset + start, offset + i + 1)),
                        None => tick = Some(i),
                    }
                }
            }
        }
        offset += line.len();
    }
    if let Some(start) = fence {
        spans.push((start, text.len()));
    }
    for marker in ["](", "http://", "https://"] {
        let mut from = 0;
        while let Some(found) = text[from..].find(marker) {
            let start = from + found;
            let end = text[start..]
                .find(|c: char| c.is_whitespace() || c == ')')
                .map_or(text.len(), |e| start + e + 1);
            spans.push((start, end.min(text.len())));
            from = start + marker.len();
        }
    }
    spans
}

/// [`bulgarian_typography`] on every Bulgarian string in a made file's outline,
/// leaving paths, kinds and spreadsheet formulas alone.
pub fn bulgarian_typography_in(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text)
            if !text.starts_with('=')
                && text.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) =>
        {
            *text = bulgarian_typography(text);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(bulgarian_typography_in),
        serde_json::Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                if !matches!(
                    key.as_str(),
                    "path" | "image_path" | "kind" | "type" | "url"
                ) {
                    bulgarian_typography_in(field);
                }
            }
        }
        _ => {}
    }
}

fn prepositions(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        out.push(c);
        let alone = i == 0 || !chars[i - 1].is_alphanumeric();
        let next = chars
            .get(i + 2)
            .map(|n| n.to_lowercase().next().unwrap_or(*n));
        if alone && chars.get(i + 1) == Some(&' ') {
            match (c, next) {
                ('в' | 'В', Some('в' | 'ф')) => out.push_str("ъв"),
                ('с' | 'С', Some('с' | 'з')) => out.push_str("ъс"),
                _ => {}
            }
        }
    }
    out
}

fn quotes(text: &str) -> String {
    let parts: Vec<&str> = text.split('"').collect();
    if parts.len() < 3 || parts.len().is_multiple_of(2) {
        return text.to_owned();
    }
    let mut out = String::from(parts[0]);
    for pair in parts[1..].chunks(2) {
        let (inside, after) = (pair[0], pair[1]);
        if inside.chars().any(is_cyrillic) && !inside.starts_with(' ') && !inside.ends_with(' ') {
            out.push('„');
            out.push_str(inside);
            out.push('“');
        } else {
            out.push('"');
            out.push_str(inside);
            out.push('"');
        }
        out.push_str(after);
    }
    out
}

pub fn lines_with<'a>(text: &'a str, words: &[String]) -> Vec<&'a str> {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        if words.iter().any(|w| line.contains(w.as_str())) && !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}')
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{AC00}'..='\u{D7AF}'
        | '\u{F900}'..='\u{FAFF}')
}

/// How a call reply to speech not meant for Dancho begins; the browser keeps it unspoken.
pub const NOT_FOR_ME: &str = "[not for me]";

/// What a call reply says aloud once its [`NOT_FOR_ME`] mark is taken off,
/// or `None` when it was meant for the person.
pub fn not_for_me(text: &str) -> Option<&str> {
    text.trim_start()
        .strip_prefix(NOT_FOR_ME)
        .map(str::trim_start)
}

/// Phrases of a reply that says it does not know, or hands the checking back.
const HEDGES: &[&str] = &[
    "не съм сигур",
    "не съм проверявал",
    "не съм го проверявал",
    "не съм проверил",
    "не мога да потвърдя",
    "да потвърдите",
    "да потвърдиш",
    "проверете",
    "уточнете с",
    "уточни с",
    "not sure",
    "haven't checked",
    "have not checked",
    "can't confirm",
    "cannot confirm",
    "double-check",
    "confirm with",
    "check with",
];

/// Whether a reply hedges in words a search might have spared it.
pub fn hedges(text: &str) -> bool {
    let text = text.to_lowercase();
    HEDGES.iter().any(|hedge| text.contains(hedge))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulgarian_prepositions_and_quotes_are_set_right() {
        assert_eq!(
            bulgarian_typography(
                "Живея в Варна, пия кафе с захар. В Враца е студено, с сестра ми."
            ),
            "Живея във Варна, пия кафе със захар. Във Враца е студено, със сестра ми."
        );
        assert_eq!(
            bulgarian_typography("Наречен \"Стела\" сорт"),
            "Наречен „Стела“ сорт"
        );
        // Already right, not a preposition, English quotes, or code: left as they are.
        let kept = "във Варна, със захар, в София, Шахът в стил, \"Wizz Air\", `в Варна` и\n```\nс сол \"x\"\n```";
        assert_eq!(bulgarian_typography(kept), kept);
    }

    /// `BG_EVAL=scripts/bg-eval cargo test proofs_on_the_eval_set -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the local eval set"]
    fn proofs_on_the_eval_set() {
        let dir = std::path::PathBuf::from(std::env::var("BG_EVAL").unwrap());
        let run: std::collections::HashMap<String, Vec<Proof>> = serde_json::from_str(
            &std::fs::read_to_string(dir.join("runs/claude-opus-5-5.json")).unwrap(),
        )
        .unwrap();
        let replies = std::fs::read_to_string(dir.join("replies.jsonl")).unwrap();
        let (mut applied, mut refused) = (0, Vec::new());
        for line in replies.lines() {
            let reply: serde_json::Value = serde_json::from_str(line).unwrap();
            let Some(proofs) = run.get(reply["id"].as_str().unwrap()) else {
                continue;
            };
            let (_, done, not) = apply_proofs(reply["content"].as_str().unwrap(), proofs);
            applied += done.len();
            refused.extend(not);
        }
        println!("applied {applied}, refused {}", refused.len());
        for r in refused {
            println!("  refused {r}");
        }
    }

    #[test]
    fn a_proofreaders_fixes_change_only_the_words_it_marked() {
        let proof = |text: &str, context: &str, fix: &str| Proof {
            text: text.into(),
            context: context.into(),
            fix: fix.into(),
        };
        let reply = "Изварата е най-близко по вкус. Задушени праз е хубав. Пиши `саденци` в [саденци](https://x.bg/саденци). Цена 12 лв.";
        let (text, applied, refused) = apply_proofs(
            reply,
            &[
                proof("най-близко", "Изварата е най-близко по вкус", "най-близка"),
                proof("Задушени", "", "Задушен"),
                proof("саденци", "", "фиданки"),
                proof("12 лв", "Цена 12 лв", "13 лв"),
                proof("хубав", "", "good"),
            ],
        );
        assert_eq!(
            text,
            "Изварата е най-близка по вкус. Задушен праз е хубав. Пиши `саденци` в [саденци](https://x.bg/саденци). Цена 12 лв."
        );
        assert_eq!(applied, ["най-близко → най-близка", "Задушени → Задушен"]);
        // Appears more than once, changes a number, brings in English.
        assert_eq!(refused.len(), 3, "{refused:?}");
    }

    #[test]
    fn a_made_files_bulgarian_gets_the_same_typography() {
        let mut outline = serde_json::json!({
            "title": "Пътуване в Варна",
            "blocks": [
                {"type": "paragraph", "text": "Сортът \"Стела\" е с сладък вкус."},
                {"type": "image", "path": "/files/в в"},
            ],
            "sheets": [{"rows": [["Общо", "=SUM(\"в в\")", "\"Wizz Air\""]]}],
        });
        bulgarian_typography_in(&mut outline);
        assert_eq!(outline["title"], "Пътуване във Варна");
        assert_eq!(
            outline["blocks"][0]["text"],
            "Сортът „Стела“ е със сладък вкус."
        );
        assert_eq!(outline["blocks"][1]["path"], "/files/в в");
        assert_eq!(outline["sheets"][0]["rows"][0][1], "=SUM(\"в в\")");
        assert_eq!(outline["sheets"][0]["rows"][0][2], "\"Wizz Air\"");
    }

    #[test]
    fn a_half_latin_word_is_spelled_in_cyrillic() {
        let (text, fixed) = cyrillic_spelling("когато силните мrazове отминат, Изbral и Шushчe");
        assert_eq!(text, "когато силните мразове отминат, Избрал и Шушче");
        assert_eq!(fixed, ["мrazове", "Изbral", "Шushчe"]);
        // A whole Latin word, a name or a letter of two readings stays as it was.
        let kept = "Clean the iPhone, вxод и netto";
        assert_eq!(cyrillic_spelling(kept), (kept.to_owned(), Vec::new()));
    }

    #[test]
    fn a_reply_not_for_dancho_is_marked_and_a_hedge_is_found() {
        assert_eq!(
            not_for_me("  [not for me] Това за мен ли е?"),
            Some("Това за мен ли е?")
        );
        assert_eq!(not_for_me("[not for me]"), Some(""));
        assert_eq!(not_for_me("Утре е слънчево."), None);
        assert!(hedges("Звучи познато, но не съм го проверявал."));
        assert!(hedges(
            "Не съм сигурна, потвърдете с НОИ или проверете на сайта."
        ));
        assert!(hedges("I'm not sure; check with NOI."));
        assert!(!hedges("Срокът е 30 дни от раждането, според НОИ."));
    }

    fn source(url: &str) -> Source {
        Source {
            title: String::new(),
            url: url.into(),
            snippet: String::new(),
            ..Source::default()
        }
    }

    #[test]
    fn citations_are_numbered_as_they_are_met() {
        let sources = vec![source("u1"), source("u2"), source("u3"), source("u4")];
        let (text, kept) = renumber(
            "Rent [3](u3), deposit [1](u1).\n```\n[3](u3)\n```\nAgain [3](u3), see [x](u2).",
            &sources,
        );
        assert_eq!(
            text,
            "Rent [1](u3), deposit [2](u1).\n```\n[3](u3)\n```\nAgain [1](u3), see [x](u2)."
        );
        let urls: Vec<&str> = kept.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(urls, ["u3", "u1", "u2", "u4"]);
        let (same, kept) = renumber("A [1](u1) b [2](u2).", &sources);
        assert_eq!(same, "A [1](u1) b [2](u2).");
        assert_eq!(kept.len(), 4);
    }

    #[test]
    fn a_page_that_failed_to_load_loses_its_citation() {
        let mut lex = source("https://lex.bg/c");
        lex.title = "КОНСТИТУЦИЯ НА РЕПУБЛИКА БЪЛГАРИЯ".into();
        lex.read = true;
        let mut parliament = source("https://parliament.bg/const");
        parliament.title = "Конституция на Република България".into();
        let other = source("https://apis.bg/x");
        let sources = vec![lex, parliament, other];
        let failed = vec![
            "https://parliament.bg/const".to_owned(),
            "https://apis.bg/x".to_owned(),
        ];
        let (text, dropped) = uncite_failed(
            "Чл. 93 [2](https://parliament.bg/const). [Конституция](https://parliament.bg/const). Друго [3](https://apis.bg/x).",
            &sources,
            &failed,
        );
        assert_eq!(
            text,
            "Чл. 93 [1](https://lex.bg/c). [Конституция](https://lex.bg/c). Друго."
        );
        assert_eq!(dropped.len(), 2);
    }

    #[test]
    fn a_cited_page_that_was_only_a_search_result_is_named() {
        let read = Source {
            read: true,
            ..source("https://a.example/read")
        };
        let sources = [
            read,
            source("https://b.example/snippet"),
            source("https://c.example/unused"),
        ];
        let text = "One [1](https://a.example/read), two [2](https://b.example/snippet).";
        assert_eq!(cited_unread(text, &sources), ["https://b.example/snippet"]);
    }

    #[test]
    fn a_page_given_as_a_bare_address_counts_as_cited() {
        let sources = [source("https://b.example/a")];
        for text in ["See https://b.example/a.", "<https://b.example/a>"] {
            assert_eq!(
                cited_unread(text, &sources),
                ["https://b.example/a"],
                "{text}"
            );
        }
        for text in ["https://b.example/a.html", "https://b.example/a/more"] {
            assert!(cited_unread(text, &sources).is_empty(), "{text}");
        }
    }

    #[test]
    fn the_unchecked_line_comes_off_with_the_pages_it_named() {
        let pages = ["https://a.example/X_(y)", "https://b.example/z"];
        for lang in [Lang::En, Lang::Bg] {
            let mut text = "It is 5.".to_owned();
            say_unchecked(&mut text, &pages, lang);
            assert_eq!(
                take_unchecked(&text),
                ("It is 5.".to_owned(), pages.to_vec())
            );
        }
    }

    #[test]
    fn only_a_number_or_a_claim_of_checking_needs_the_page() {
        for text in [
            "Wages were 1 438 € [1](https://a.example/2026).",
            "- inflation: 6,0%",
            "Потвърдено на сайта [1](https://a.example/x).",
        ] {
            assert!(needs_reading(text), "{text}");
        }
        for text in [
            "The shop sells sofas [1](https://a.example/p/2026).",
            "1. See [the site](https://a.example/9)\n2. https://a.example/10",
        ] {
            assert!(!needs_reading(text), "{text}");
        }
    }

    #[test]
    fn a_citation_takes_the_number_of_the_source_it_links() {
        let sources = vec![
            source("https://darik.bg/world"),
            source("https://darik.bg/a"),
            source("https://darik.bg/b"),
        ];
        assert_eq!(
            link_citations(
                "Story four [2](https://darik.bg/a). Story five [2](https://darik.bg/b).",
                &sources
            ),
            "Story four [2](https://darik.bg/a). Story five [3](https://darik.bg/b)."
        );
        assert_eq!(
            link_citations("Made up [1](https://elsewhere.example/x).", &sources),
            "Made up [1](https://darik.bg/world)."
        );
    }

    #[test]
    fn a_named_link_is_not_cited_again() {
        let sources = vec![
            source("https://mondo.bg/divani"),
            source("https://mondo.bg/riga"),
        ];
        assert_eq!(
            link_citations(
                "- **Riga**: [Виж модела](https://mondo.bg/riga) [2](https://mondo.bg/riga)\n- Sidney [1]\n",
                &sources
            ),
            "- **Riga**: [Виж модела](https://mondo.bg/riga)\n- Sidney [1](https://mondo.bg/divani)\n"
        );
        assert_eq!(
            link_citations("[Riga](https://mondo.bg/riga) is plush [1].", &sources),
            "[Riga](https://mondo.bg/riga) is plush [1](https://mondo.bg/divani)."
        );
    }

    #[test]
    fn topic_comes_out_wherever_it_is() {
        let (text, topic) = split_topic(
            "Answer.\n<suggestions>a | b</suggestions>\n<topic> Калории\n за деня </topic>\n",
        );
        assert_eq!(text, "Answer.\n<suggestions>a | b</suggestions>");
        assert_eq!(topic.as_deref(), Some("Калории за деня"));
        let (text, topic) =
            split_topic("Answer.\n<topic>Sofas</topic>\n<suggestions>a</suggestions>");
        assert_eq!(text, "Answer.\n<suggestions>a</suggestions>");
        assert_eq!(topic.as_deref(), Some("Sofas"));
        assert_eq!(
            split_topic("Answer.\n<topic> </topic>"),
            ("Answer.".to_owned(), None)
        );
        assert_eq!(split_topic("No tag."), ("No tag.".to_owned(), None));
    }

    #[test]
    fn suggestions_come_off_the_end() {
        let (text, s) =
            split_suggestions("Answer.\n\n<suggestions>Да | Не, благодаря |  </suggestions>\n");
        assert_eq!(text, "Answer.");
        assert_eq!(s, vec!["Да", "Не, благодаря"]);
        let (text, s) = split_suggestions("No block here.");
        assert_eq!((text.as_str(), s.len()), ("No block here.", 0));
        // A block the model never closed still comes off.
        let (text, s) = split_suggestions("A.\n<suggestions>\n- one\n- two");
        assert_eq!((text.as_str(), s), ("A.", vec!["one".into(), "two".into()]));
    }

    #[test]
    fn an_absolute_value_in_a_suggestion_is_not_split() {
        let (_, s) = split_suggestions(
            "A.\n<suggestions>Why is ln|x| needed? | What is $|a|b|$? | Next</suggestions>",
        );
        assert_eq!(s, vec!["Why is ln|x| needed?", "What is $|a|b|$?", "Next"]);
        let (_, s) = split_suggestions("A.\n<suggestions>one|two|three</suggestions>");
        assert_eq!(s, vec!["one", "two", "three"]);
    }

    #[test]
    fn a_citation_given_twice_in_a_row_is_kept_once() {
        let sources = vec![source("https://a.example/")];
        let text = link_citations(
            "Fact [1](https://a.example/) [1](https://a.example/).\n",
            &sources,
        );
        assert_eq!(text, "Fact [1](https://a.example/).\n");
    }

    #[test]
    fn one_block_per_suggestion_comes_off_whole() {
        let (text, s) = split_suggestions(
            "A.\n\n<suggestions>Аз съм майстор</suggestions>\n<suggestions>Продавам жилище</suggestions>\n<suggestions>Обясни с пример | Аз съм майстор</suggestions>",
        );
        assert_eq!(text, "A.");
        assert_eq!(
            s,
            vec!["Аз съм майстор", "Продавам жилище", "Обясни с пример"]
        );
        let (text, s) = split_suggestions("A.\n<suggestions>one\n<suggestions>two</suggestions>");
        assert_eq!((text.as_str(), s), ("A.", vec!["one".into(), "two".into()]));
    }

    #[test]
    fn bare_citations_become_links_and_others_are_left_alone() {
        let sources = [source("https://a.example/"), source("https://b.example/")];
        assert_eq!(
            link_citations("Sunny [1][2], see [1](https://a.example/).", &sources),
            "Sunny [1](https://a.example/)[2](https://b.example/), see [1](https://a.example/)."
        );
        assert_eq!(
            link_citations("x[1] and [9] and [12345]", &sources),
            "x[1] and [9] and [12345]"
        );
        assert_eq!(
            link_citations("```\nv[1] [1]\n```\n[2]", &sources),
            "```\nv[1] [1]\n```\n[2](https://b.example/)"
        );
        assert_eq!(
            link_citations("Цена [1].", &sources),
            "Цена [1](https://a.example/)."
        );
        assert_eq!(
            link_citations(
                "Чл. 155 [1](kt.pdf, с. 69), [2](#), [1](https://kt.pdf#page=3), но [1](https://b.example/).",
                &sources
            ),
            "Чл. 155 [1](https://a.example/), [2](https://b.example/), [1](https://a.example/), но [2](https://b.example/)."
        );
    }

    #[test]
    fn english_words_in_a_bulgarian_call_are_found() {
        assert_eq!(
            spoken_latin(
                "Дава се като infusion в болница, с Pitocin, 5 mg.",
                Lang::Bg
            ),
            ["infusion"]
        );
        assert!(spoken_latin("Give it as an infusion.", Lang::En).is_empty());
    }

    #[test]
    fn russian_words_in_bulgarian_are_found() {
        assert_eq!(
            foreign_words("Тоест, то есть това е это просто.", Lang::Bg),
            ["есть", "это"]
        );
        assert!(foreign_words("It is то есть in Russian.", Lang::En).is_empty());
    }

    #[test]
    fn a_latin_word_in_running_bulgarian_is_found_and_a_set_off_one_is_not() {
        assert_eq!(
            foreign_words(
                "Дишането дава енергия, а netto резултатът са две АТФ.",
                Lang::Bg
            ),
            ["netto"]
        );
        for kept in [
            "Митохондриите (mitochondria) са в клетката.",
            "Виж файла photosynthesis-notes.md за схемата.",
            "Изпълни `cargo test` в папката.",
            "Пазарувай от eBag или от Kaufland.",
            "Формулата $ax + b$ е линейна.",
            "Тежи 5 kg на кутия.",
            "```\nа netto резултатът\n```",
        ] {
            assert!(foreign_words(kept, Lang::Bg).is_empty(), "{kept}");
        }
        assert!(foreign_words("а netto резултатът", Lang::En).is_empty());
    }

    #[test]
    fn mixed_and_cjk_words_are_found_and_names_are_not() {
        let text =
            "Изbral съм дати.\nЗа да锁定 (заключиш) цените.\nWizz Air и Booking.com са добре.";
        let words = foreign_words(text, Lang::Bg);
        assert_eq!(words, vec!["Изbral", "да锁定"]);
        assert_eq!(lines_with(text, &words).len(), 2);
        assert!(foreign_words("Летище BGY, Terravision за €5.", Lang::Bg).is_empty());
    }

    #[test]
    fn every_word_left_on_the_admin_table_is_found() {
        for (text, word) in [
            ("когато силните мrazове отминат", "мrazове"),
            ("Изbral съм дати.", "Изbral"),
            ("относителна грешка, то есть около 1,6%.", "есть"),
            ("За да锁定 (заключиш) тези цени.", "да锁定"),
            ("а netto резултатът са две молекули АТФ", "netto"),
            ("Изпраща push нотификации и SMS-и.", "push"),
            ("Основни contendents са партиите.", "contendents"),
            ("се дава като infusion в болница", "infusion"),
            ("риска от загуба на compliance видимост", "compliance"),
        ] {
            assert_eq!(foreign_words(text, Lang::Bg), [word], "{text}");
        }
        for kept in [
            "Виж [Reuters](https://www.reuters.com/us-pushes-restore-gas) за повече.",
            "Купи от IKEA или от Decathlon, по 5 kg на кутия.",
            "Пусни `npm run build` и после `git push`.",
            "Скоростта е 30 km/h, а мощността 2 kW.",
        ] {
            assert!(foreign_words(kept, Lang::Bg).is_empty(), "{kept}");
        }
    }

    #[test]
    fn a_reply_is_judged_by_its_own_letters() {
        assert_eq!(written_in("Добре, ето отговорът.", Lang::En), Lang::Bg);
        assert_eq!(written_in("Fine, here it is.", Lang::Bg), Lang::En);
        assert_eq!(written_in("42", Lang::Bg), Lang::Bg);
    }

    #[test]
    fn an_english_reply_flags_mixed_words_but_keeps_quoted_cjk() {
        let text =
            "Данчо is a diminutive of Данail (Daniel). In Japanese, danchō (団長) means leader.";
        assert_eq!(foreign_words(text, Lang::En), vec!["Данail"]);
    }
}

//! Reading a whole project file by sections, then reducing those notes.
//!
//! A reply can only read a handful of 12,000-character parts itself. A summary
//! of a textbook built that way stops after the opening and still looks done.
//! This cuts the file at chapter headings and page boundaries, so a later pass
//! can take notes on every section and say which pages that covered.

use std::fmt::Write as _;

/// About one chapter, or a run of pages when the file has no headings.
const SECTION_CHARS: usize = 24_000;
/// Notes past this are merged. Forty sections is a few minutes on a small
/// model and stays inside one reply's context once reduced.
pub const MAX_SECTIONS: usize = 40;
/// A continuation has to share at least this many characters before it is
/// treated as a repeat of the text already written.
pub const MIN_OVERLAP: usize = 24;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    /// The Markdown heading level, or 0 for a run of pages or the text before
    /// the first heading.
    pub level: usize,
    pub first_page: Option<i64>,
    pub last_page: Option<i64>,
    /// The numbers the book prints on those pages, where it prints them.
    pub first_label: Option<String>,
    pub last_label: Option<String>,
    pub text: String,
}

/// One section's note, or why that section could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub failed: bool,
}

/// Whether the question needs the whole file rather than a passage or two.
const WHOLE_DOCUMENT: &[&str] = &[
    "whole book",
    "entire book",
    "whole textbook",
    "entire textbook",
    "whole document",
    "entire document",
    "whole file",
    "entire file",
    "every chapter",
    "all chapters",
    "each chapter",
    "all the chapters",
    "every section",
    "all sections",
    "summarise the book",
    "summarize the book",
    "summary of the book",
    "summarise the whole",
    "summarize the whole",
    "summarise this book",
    "summarize this book",
    "summarise every",
    "summarize every",
    "цялата книга",
    "целия учебник",
    "цялото съдържание",
    "всяка глава",
    "всички глави",
    "всяка част",
    "обобщи книгата",
    "обобщи целия",
    "обобщи цялата",
    "резюме на книгата",
];

/// Whether the question needs the whole file rather than a passage or two.
pub fn wants_whole_document(question: &str) -> bool {
    let q = question.to_lowercase();
    if WHOLE_DOCUMENT.iter().any(|phrase| q.contains(phrase)) {
        return true;
    }
    let study = q.contains("study guide") || q.contains("конспект");
    let scope = [
        "whole", "every", "entire", "book", "textbook", "цял", "книг",
    ]
    .iter()
    .any(|word| q.contains(word));
    study && scope
}

/// The file the question names, or the longest one when it names none.
pub fn pick_file<'a>(files: &'a [(String, i64)], question: &str) -> Option<&'a (String, i64)> {
    let q = question.to_lowercase();
    let named = files.iter().find(|(name, _)| {
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        let stem = stem.to_lowercase();
        stem.chars().count() >= 4 && q.contains(&stem)
    });
    named.or_else(|| files.iter().max_by_key(|(_, chars)| *chars))
}

/// The file cut into chapters, or into page-sized runs when it has none.
pub fn sections(text: &str) -> Vec<Section> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = Section::default();
    let mut page = None;
    let flush = |cur: &mut Section, out: &mut Vec<Section>| {
        if cur.text.trim().is_empty() {
            cur.text.clear();
            return;
        }
        out.push(std::mem::take(cur));
    };
    let continued = |title: &str| {
        if title.is_empty() {
            String::new()
        } else {
            format!("{title} (continued)")
        }
    };
    for line in text.lines() {
        if let Some(number) = crate::projects::page_marker(line) {
            if cur.text.chars().count() >= SECTION_CHARS {
                let title = cur.title.clone();
                flush(&mut cur, &mut out);
                cur.title = continued(&title);
                cur.first_page = Some(number);
            }
            page = Some(number);
            if cur.first_page.is_none() {
                cur.first_page = page;
            }
            cur.last_page = page;
            push_line(&mut cur, line);
            continue;
        }
        if is_heading(line) && !cur.text.trim().is_empty() {
            let carried = take_trailing_marker(&mut cur);
            flush(&mut cur, &mut out);
            if let Some((marker, number)) = carried {
                push_line(&mut cur, &marker);
                cur.first_page = Some(number);
                cur.last_page = Some(number);
                page = Some(number);
            } else {
                cur.first_page = page;
                cur.last_page = page;
            }
            cur.title = heading_text(line);
            push_line(&mut cur, line);
            continue;
        } else if cur.title.is_empty() && is_heading(line) {
            cur.title = heading_text(line);
            cur.first_page = cur.first_page.or(page);
            cur.last_page = cur.last_page.or(page);
        }
        if cur.first_page.is_none() {
            cur.first_page = page;
        }
        if page.is_some() {
            cur.last_page = page;
        }
        for piece in chunks(line, SECTION_CHARS) {
            if cur.text.chars().count() + piece.chars().count() > SECTION_CHARS.saturating_mul(2) {
                let title = cur.title.clone();
                flush(&mut cur, &mut out);
                cur.title = continued(&title);
                cur.first_page = page;
                cur.last_page = page;
            }
            push_line(&mut cur, piece);
        }
    }
    flush(&mut cur, &mut out);
    let labels: std::collections::HashMap<i64, String> =
        crate::projects::page_labels(text).into_iter().collect();
    let mut out = cap(out);
    for section in &mut out {
        section.first_label = section.first_page.and_then(|p| labels.get(&p).cloned());
        section.last_label = section.last_page.and_then(|p| labels.get(&p).cloned());
    }
    out
}

/// Every heading of the file with the text under it, up to the next heading
/// of any level, and the pages from it to the end of its last subsection.
pub fn outline_sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut cur = Section::default();
    let mut page = None;
    for line in text.lines() {
        if let Some(number) = crate::projects::page_marker(line) {
            page = Some(number);
            cur.first_page = cur.first_page.or(page);
            cur.last_page = page;
            push_line(&mut cur, line);
            continue;
        }
        let Some((level, title)) = crate::projects::heading(line) else {
            push_line(&mut cur, line);
            continue;
        };
        let mut next = Section {
            title: title.to_owned(),
            level,
            first_page: page,
            last_page: page,
            ..Section::default()
        };
        // A page that opens with this heading is its own, not the one before's.
        if let Some(marker) = take_page_opening(&mut cur) {
            push_line(&mut next, &marker);
        }
        if !cur.title.is_empty() || letters(&cur.text) >= FRONT_MATTER_LETTERS {
            out.push(cur);
        }
        cur = next;
        push_line(&mut cur, line);
    }
    if !cur.title.is_empty() || letters(&cur.text) >= FRONT_MATTER_LETTERS {
        out.push(cur);
    }
    let own: Vec<Option<i64>> = out.iter().map(|section| section.last_page).collect();
    for index in 0..out.len() {
        let level = out[index].level;
        let end = out[index + 1..]
            .iter()
            .position(|later| level == 0 || later.level <= level)
            .map_or(out.len(), |offset| index + 1 + offset);
        out[index].last_page = own[index..end].iter().flatten().max().copied();
    }
    let labels: std::collections::BTreeMap<i64, String> =
        crate::projects::page_labels(text).into_iter().collect();
    for section in &mut out {
        section.first_label = section.first_page.and_then(|p| label_at(&labels, p));
        section.last_label = section.last_page.and_then(|p| label_at(&labels, p));
    }
    out
}

/// A page's printed number, or for a page without a marker of its own, the
/// number counted on from the printed page before it.
fn label_at(labels: &std::collections::BTreeMap<i64, String>, page: i64) -> Option<String> {
    if let Some(label) = labels.get(&page) {
        return Some(label.clone());
    }
    let (before, label) = labels.range(..page).next_back()?;
    let printed: i64 = label.parse().ok()?;
    Some((printed + page - before).to_string())
}

/// Text before the first heading shorter than this is a title page, not a part.
const FRONT_MATTER_LETTERS: usize = 200;

fn letters(text: &str) -> usize {
    text.lines()
        .filter(|line| crate::projects::page_marker(line).is_none())
        .flat_map(str::chars)
        .filter(|c| c.is_alphabetic())
        .count()
}

/// Takes a page marker off the end of a section, with the blank lines after it.
fn take_page_opening(section: &mut Section) -> Option<String> {
    let lines: Vec<&str> = section.text.lines().collect();
    // The reader's notes on a page, such as `[look: figure]`, come before its text.
    let at = lines
        .iter()
        .rposition(|line| !(line.trim().is_empty() || line.trim().starts_with("[look:")))?;
    let opened = crate::projects::page_marker(lines[at])?;
    let marker = lines[at..]
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let rest = lines[..at].join("\n");
    let before = rest.lines().rev().find_map(crate::projects::page_marker);
    // Pages with no text have no marker, and still belong to the section before.
    section.last_page = if section.title.is_empty() {
        before
    } else {
        before
            .or(section.first_page)
            .map(|page| page.max(opened - 1))
    };
    if section.title.is_empty() && section.last_page.is_none() {
        section.first_page = None;
    }
    section.text = rest;
    Some(marker)
}

/// A chapter or section the question names, such as "4" of "chapter 4" or "4.1".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub number: String,
    /// Named as a chapter, so a heading that says "Chapter 4" is preferred
    /// to a preface's "4. About the authors".
    pub chapter: bool,
}

const CHAPTER_WORDS: &[&str] = &[
    "chapter",
    "chapters",
    "ch",
    "глава",
    "глави",
    "главите",
    "главата",
    "unit",
    "units",
    "lesson",
    "lessons",
    "урок",
    "уроци",
    "тема",
    "теми",
];
const SECTION_WORDS: &[&str] = &[
    "section",
    "sections",
    "sec",
    "subsection",
    "subsections",
    "§",
    "раздел",
    "раздели",
    "разделите",
    "раздела",
    "параграф",
    "параграфи",
];
const JOINS: &[&str] = &["and", "&", "и", "or", "или", ",", "plus"];
const RANGES: &[&str] = &["to", "through", "thru", "до", "-"];

/// The chapters and sections a question names. With `bare`, numbers count
/// without a word before them, as in the tool's `sections` argument.
pub fn wanted(question: &str, bare: bool) -> Vec<Wanted> {
    let text = question
        .to_lowercase()
        .replace(['–', '—'], "-")
        .replace('§', "§ ");
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<Wanted> = Vec::new();
    // Some(None) takes numbers of either kind; Some(Some(true)) chapters.
    let mut kind: Option<Option<bool>> = bare.then_some(None);
    let mut index = 0;
    while index < words.len() {
        let word = words[index].trim_matches(|c: char| ",;:()[]\"'.".contains(c));
        if CHAPTER_WORDS.contains(&word) {
            kind = Some(Some(true));
            index += 1;
            continue;
        }
        if SECTION_WORDS.contains(&word) {
            kind = Some(Some(false));
            index += 1;
            continue;
        }
        let Some(chapter) = kind else {
            index += 1;
            continue;
        };
        let (taken, next) = numbers_from(&words, index, chapter, &mut out);
        index = if taken { next } else { index + 1 };
        if !bare {
            kind = None;
        }
    }
    out
}

/// The run of numbers starting at `index`, as "1 and 2", "3-5" or "4.1 to
/// 4.10", and where it ends.
fn numbers_from(
    words: &[&str],
    mut index: usize,
    chapter: Option<bool>,
    out: &mut Vec<Wanted>,
) -> (bool, usize) {
    let mut range = false;
    let mut took = false;
    while index < words.len() {
        let word = words[index]
            .trim_start_matches('(')
            .trim_end_matches(|c: char| ",;:).".contains(c));
        let word = word
            .strip_suffix("'s")
            .or_else(|| word.strip_suffix("’s"))
            .unwrap_or(word);
        if let Some((from, to)) = word
            .split_once('-')
            .filter(|(a, b)| is_number(a) && is_number(b))
        {
            push_wanted(out, from, chapter);
            expand(out, to, chapter);
            took = true;
            range = false;
        } else if is_number(word) {
            if range {
                expand(out, word, chapter);
            } else {
                push_wanted(out, word, chapter);
            }
            took = true;
            range = false;
        } else if took && RANGES.contains(&word) {
            range = true;
        } else if !(took && JOINS.contains(&word)) {
            break;
        }
        index += 1;
    }
    (took, index)
}

fn is_number(word: &str) -> bool {
    let word = word.trim_end_matches('.');
    word.starts_with(|c: char| c.is_ascii_digit())
        && word.chars().all(|c| c.is_ascii_digit() || c == '.')
        && !word.contains("..")
        && word.len() <= 12
}

fn push_wanted(out: &mut Vec<Wanted>, number: &str, chapter: Option<bool>) {
    let number = number.trim_end_matches('.').to_owned();
    let chapter = chapter.unwrap_or(!number.contains('.'));
    if !out.iter().any(|w| w.number == number) {
        out.push(Wanted { number, chapter });
    }
}

/// Every number from the last one taken to this one, as "4.1-4.10" or "3 to 5" means.
fn expand(out: &mut Vec<Wanted>, to: &str, chapter: Option<bool>) {
    let to = to.trim_end_matches('.');
    let split = |n: &str| {
        n.rsplit_once('.')
            .map_or((String::new(), n.to_owned()), |(a, b)| {
                (format!("{a}."), b.to_owned())
            })
    };
    if let Some(from) = out.last().map(|w| w.number.clone()) {
        let ((head_a, a), (head_b, b)) = (split(&from), split(to));
        if let (true, Ok(a), Ok(b)) = (head_a == head_b, a.parse::<u32>(), b.parse::<u32>())
            && a < b
            && b - a <= 60
        {
            for n in a + 1..=b {
                push_wanted(out, &format!("{head_a}{n}"), chapter);
            }
            return;
        }
    }
    push_wanted(out, to, chapter);
}

/// The word a heading opens with, such as "chapter", and the rest after it.
fn strip_word(lower: &str) -> (Option<&'static str>, &str) {
    for word in CHAPTER_WORDS.iter().chain(SECTION_WORDS) {
        if let Some(after) = lower.strip_prefix(word).filter(|a| a.starts_with(' ')) {
            return (Some(word), after.trim_start());
        }
    }
    (None, lower)
}

/// A heading's number, and whether it is worded as a chapter.
fn heading_number(title: &str) -> (bool, Option<String>) {
    let lower = title.to_lowercase();
    let (word, rest) = strip_word(&lower);
    let number: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let number = number.trim_end_matches('.');
    let worded = word.is_some_and(|w| CHAPTER_WORDS.contains(&w));
    (
        worded,
        (!number.is_empty() && number.starts_with(|c: char| c.is_ascii_digit()))
            .then(|| number.to_owned()),
    )
}

/// How many of the task's longer words the headings it picks name: with two
/// books holding a §5.3, only the subject tells which one is meant (#323).
pub fn subject_score(sections: &[Section], task: &str, named: Option<&str>) -> usize {
    let wanted = match named {
        Some(named) => wanted(named, true),
        None => wanted(task, false),
    };
    let picked = select(sections, &wanted);
    if picked.is_empty() {
        return 0;
    }
    let titles: String = picked
        .iter()
        .map(|&i| sections[i].title.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let mut seen: Vec<String> = Vec::new();
    for word in task.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        // A stem, so "series" finds "Series" and "редове" finds "редовете".
        let stem: String = word.chars().take(6).collect();
        if word.chars().count() >= 4 && !seen.contains(&stem) && titles.contains(&stem) {
            seen.push(stem);
        }
    }
    seen.len()
}

/// The sections the question names, each with its subsections, in order.
/// Empty when it names none, or none the outline has.
pub fn select(sections: &[Section], wanted: &[Wanted]) -> Vec<usize> {
    let numbers: Vec<(bool, Option<String>)> = sections
        .iter()
        .map(|section| heading_number(&section.title))
        .collect();
    let mut keep = vec![false; sections.len()];
    for want in wanted {
        let mut worded: Vec<usize> = (0..sections.len())
            .filter(|&i| {
                want.chapter && numbers[i].0 && numbers[i].1.as_deref() == Some(&want.number)
            })
            .collect();
        // The chapter itself, not its answers' "Chapter 4" in the back matter.
        if let Some(top) = worded.iter().map(|&i| sections[i].level).min() {
            worded.retain(|&i| sections[i].level == top);
        }
        let roots = if worded.is_empty() {
            let deeper = format!("{}.", want.number);
            (0..sections.len())
                .filter(|&i| {
                    sections[i].level > 0
                        && numbers[i]
                            .1
                            .as_deref()
                            .is_some_and(|n| n == want.number || n.starts_with(&deeper))
                })
                .collect()
        } else {
            worded
        };
        for root in roots {
            keep[root] = true;
            let level = sections[root].level;
            for later in root + 1..sections.len() {
                if sections[later].level <= level {
                    break;
                }
                keep[later] = true;
            }
        }
    }
    (0..sections.len()).filter(|&i| keep[i]).collect()
}

/// "chapter 4" or "sections 4.1, 4.2", for the report's opening line.
pub fn scope_label(wanted: &[Wanted]) -> String {
    let (chapters, sections): (Vec<&Wanted>, Vec<&Wanted>) = wanted.iter().partition(|w| w.chapter);
    let list = |items: &[&Wanted], one: &str, many: &str| {
        let numbers: Vec<&str> = items.iter().map(|w| w.number.as_str()).collect();
        match numbers.len() {
            0 => None,
            1 => Some(format!("{one} {}", numbers[0])),
            _ => Some(format!("{many} {}", numbers.join(", "))),
        }
    };
    [
        list(&chapters, "chapter", "chapters"),
        list(&sections, "section", "sections"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" and ")
}

/// What one note-taking call reads: the sections it writes a note on, by
/// index, and their text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub members: Vec<usize>,
    pub text: String,
}

/// The chosen sections packed in order into at most [`MAX_SECTIONS`] calls.
/// A section longer than one call is read over several.
pub fn groups(sections: &[Section], chosen: &[usize]) -> Vec<Group> {
    let total: usize = chosen
        .iter()
        .map(|&i| sections[i].text.chars().count())
        .sum();
    let mut limit = SECTION_CHARS.max(total / MAX_SECTIONS + 1);
    loop {
        let packed = pack(sections, chosen, limit);
        if packed.len() <= MAX_SECTIONS {
            return packed;
        }
        limit += limit / 4;
    }
}

fn pack(sections: &[Section], chosen: &[usize], limit: usize) -> Vec<Group> {
    let empty = || Group {
        members: Vec::new(),
        text: String::new(),
    };
    let mut out = Vec::new();
    let mut cur = empty();
    let mut size = 0;
    for &index in chosen {
        for piece in pieces(&sections[index].text, limit) {
            let chars = piece.chars().count();
            if size > 0 && size + chars > limit {
                out.push(std::mem::replace(&mut cur, empty()));
                size = 0;
            }
            if cur.members.last() != Some(&index) {
                cur.members.push(index);
            }
            if !cur.text.is_empty() {
                cur.text.push('\n');
            }
            cur.text.push_str(&piece);
            size += chars + 1;
        }
    }
    if !cur.members.is_empty() {
        out.push(cur);
    }
    out
}

/// The text cut at line ends into pieces of at most `limit` characters.
fn pieces(text: &str, limit: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut size = 0;
    for line in text.lines() {
        for piece in chunks(line, limit) {
            let chars = piece.chars().count();
            if size > 0 && size + chars + 1 > limit {
                out.push(String::new());
                size = 0;
            }
            let last = out.last_mut().expect("never empty");
            if !last.is_empty() {
                last.push('\n');
            }
            last.push_str(piece);
            size += chars + 1;
        }
    }
    out
}

/// The line a note on the `n`th heading of a call begins with.
pub fn marker(n: usize) -> String {
    format!("@{n}")
}

/// A call's reply cut into its notes by the marker each begins with. A
/// heading the reply skipped has none.
pub fn split_notes(reply: &str, count: usize) -> Vec<Option<String>> {
    let mut notes: Vec<Option<String>> = vec![None; count];
    let mut at: Option<usize> = None;
    for line in reply.lines() {
        let bare = line.trim().trim_start_matches(['*', '#', ' ', '[', '-']);
        let digits: String = bare
            .strip_prefix('@')
            .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect())
            .unwrap_or_default();
        if let Some(n) = digits
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=count).contains(n))
        {
            at = Some(n - 1);
            let rest = bare[1 + digits.len()..]
                .trim_start_matches(['*', ']', ':', '.', ')', ' '])
                .trim();
            notes[n - 1] = Some(rest.to_owned());
            continue;
        }
        if let Some(note) = at.and_then(|i| notes[i].as_mut()) {
            if !note.is_empty() {
                note.push('\n');
            }
            note.push_str(line);
        }
    }
    notes
        .into_iter()
        .map(|note| note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()))
        .collect()
}

/// Words a note on one heading may take, so a whole book's notes still fit
/// beside the reply.
pub fn note_words(headings: usize) -> usize {
    (12_000 / headings.max(1)).clamp(40, 160)
}

/// Whether the person wants every section rather than the gist: then the
/// reply is checked for a part on each heading read.
pub fn wants_every_section(question: &str, scoped: bool) -> bool {
    let q = question.to_lowercase();
    EVERY_SECTION.iter().any(|phrase| q.contains(phrase))
        || scoped && (q.contains("study guide") || q.contains("конспект"))
}

const EVERY_SECTION: &[&str] = &[
    "every section",
    "each section",
    "all sections",
    "all the sections",
    "every subsection",
    "each subsection",
    "all subsections",
    "all the subsections",
    "section by section",
    "всеки раздел",
    "всички раздели",
    "всеки параграф",
    "всички параграфи",
    "всяка тема",
    "всички теми",
];

/// Whether a question names chapters or sections and wants them read whole:
/// a study guide to chapter 4 is not one or two passages.
pub fn wants_named_parts(question: &str) -> bool {
    let q = question.to_lowercase();
    let overview = ["study guide", "конспект", "summar", "обобщ", "резюме"];
    (overview.iter().any(|word| q.contains(word))
        || EVERY_SECTION.iter().any(|phrase| q.contains(phrase)))
        && !wanted(question, false).is_empty()
}

/// What the reply is given: a note on every heading read, under that
/// heading, with the pages the file's own page marks give it.
pub fn report(name: &str, sections: &[Section], read: &Read) -> String {
    let chosen = &read.chosen;
    let notes = &read.notes;
    let n = chosen.len();
    let failed = chosen.iter().filter(|&&i| notes[i].failed).count();
    let done = n.saturating_sub(failed);
    let picked: Vec<Section> = chosen.iter().map(|&i| sections[i].clone()).collect();
    let outlined = sections.iter().any(|section| section.level > 0);
    let unit = if outlined { "headings" } else { "sections" };
    let range = range_label(&picked);
    let mut out = match &read.scope {
        Some(scope) => format!(
            "[Coverage of \"{name}\", {scope}: {done} of {n} {unit}, {range}. Every heading the \
             file has there is below, with its subsections; the rest of the file was not read.]"
        ),
        None => format!(
            "[Coverage of \"{name}\": {done} of {n} {unit}, {range}. This is the whole file, not a sample.]"
        ),
    };
    if let Some(asked) = &read.unmatched {
        let _ = write!(
            out,
            "\n[The file has no heading for {asked}, so the whole file was read.]"
        );
    }
    if failed > 0 {
        let _ = write!(
            out,
            "\n[{failed} {unit} could not be read. Their pages are listed so they are not skipped in silence.]"
        );
    }
    let top = picked
        .iter()
        .map(|section| section.level)
        .filter(|level| *level > 0)
        .min()
        .unwrap_or(1);
    for (k, &index) in chosen.iter().enumerate() {
        let section = &sections[index];
        let title = match (section.title.is_empty(), outlined) {
            (false, _) => section.title.clone(),
            (true, true) => "Opening pages".to_owned(),
            (true, false) => format!("Part {}", k + 1),
        };
        let hashes = "#".repeat((2 + section.level.saturating_sub(top)).min(6));
        let note = &notes[index];
        let note = if note.failed {
            format!("[No note: {}]", note.text)
        } else {
            note.text.clone()
        };
        let cite = if read.cite {
            format!(" [source {SOURCE_MARK}{k}{SOURCE_MARK}]")
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "\n\n{hashes} {title} ({}){cite}\n{note}",
            pages_of(section)
        );
    }
    if read.cite {
        out.push_str(
            "\n\n[Each heading is a source: cite what you take from it with its number, as [3]. \
             The person never sees these notes, so the answer does not mention them or this coverage.]",
        );
    }
    if read.every && outlined {
        out.push_str(
            "\n\n[End of coverage. The answer needs a part on every heading above, in this order, \
             under the heading's own wording, with the pages given beside it. Those pages come \
             from the file's page marks: copy them, and give no other page numbers for a heading. \
             Do not walk the file again with read_project_file.]",
        );
    } else {
        out.push_str(
            "\n\n[End of coverage. Write the answer from these notes and say which pages it \
             covers, taking each heading's pages from beside it. Do not walk the file again \
             with read_project_file.]",
        );
    }
    out
}

/// Stands for a heading's source number in a report until the reply knows
/// how many sources came before it.
const SOURCE_MARK: char = '\u{1}';

/// Puts the source numbers into a report made with [`Read::cite`]: the k-th
/// heading becomes source `first + k`.
pub fn number_sources(report: &str, first: usize) -> String {
    let mut out = String::with_capacity(report.len());
    let mut parts = report.split(SOURCE_MARK);
    out.push_str(parts.next().unwrap_or_default());
    while let (Some(k), Some(rest)) = (parts.next(), parts.next()) {
        let n = k.parse::<usize>().map_or(0, |k| first + k);
        let _ = write!(out, "{n}{rest}");
    }
    out
}

/// What a cover read: the sections in scope, by index, and a note on each.
#[derive(Debug, Clone, Default)]
pub struct Read {
    /// Each heading is given a source number to cite it by.
    pub cite: bool,
    pub chosen: Vec<usize>,
    /// One per section of the file; only those chosen are read.
    pub notes: Vec<Note>,
    pub scope: Option<String>,
    /// Chapters asked for that no heading carries.
    pub unmatched: Option<String>,
    pub every: bool,
}

/// What a heading is found by in a reply: its words without its number, so
/// "4.1. Related Rates*" is found in "## Related rates (pp. 342–353)".
fn heading_key(title: &str) -> String {
    let (_, number) = heading_number(title);
    let lower = title.to_lowercase();
    let (_, rest) = strip_word(&lower);
    let rest = number
        .as_deref()
        .and_then(|n| rest.strip_prefix(n))
        .unwrap_or(rest);
    rest.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The headings a reply has no part on yet, in order.
pub fn missing<'a>(headings: &'a [String], reply: &str) -> Vec<&'a str> {
    let said: String = reply
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    headings
        .iter()
        .filter(|title| {
            let key = heading_key(title);
            key.chars().count() >= 4 && !said.contains(&key)
        })
        .map(String::as_str)
        .collect()
}

pub fn range_label(sections: &[Section]) -> String {
    let first = sections.iter().find(|section| section.first_page.is_some());
    let last = sections
        .iter()
        .rev()
        .find(|section| section.last_page.is_some());
    match (first, last) {
        (Some(first), Some(last)) => span(
            (first.first_page, first.first_label.as_deref()),
            (last.last_page, last.last_label.as_deref()),
        )
        .unwrap_or_else(|| "the whole file".into()),
        _ => "the whole file".into(),
    }
}

pub fn pages_of(section: &Section) -> String {
    span(
        (section.first_page, section.first_label.as_deref()),
        (
            section.last_page.or(section.first_page),
            section
                .last_label
                .as_deref()
                .or(section.first_label.as_deref().filter(|_| {
                    section
                        .last_page
                        .is_none_or(|p| Some(p) == section.first_page)
                })),
        ),
    )
    .unwrap_or_else(|| "no page numbers".into())
}

/// Pages as the book prints them, with the PDF's own numbers beside, so a
/// long answer cites the range the notes give rather than one it guesses.
fn span(
    (start, start_label): (Option<i64>, Option<&str>),
    (end, end_label): (Option<i64>, Option<&str>),
) -> Option<String> {
    let (start, end) = (start?, end?);
    let index = if start == end {
        format!("page {start}")
    } else {
        format!("pages {start}–{end}")
    };
    Some(match (start_label, end_label) {
        (Some(a), Some(b)) if start == end || a == b => format!("printed page {a}, PDF {index}"),
        (Some(a), Some(b)) => format!("printed pages {a}–{b}, PDF {index}"),
        _ => index,
    })
}

/// Drops a repeated opening of `next` that copies `so_far`, either from the
/// start of the reply or from the sentence it was cut off on.
pub fn drop_overlap<'a>(so_far: &str, next: &'a str) -> &'a str {
    let so_far = so_far.trim_end();
    let trimmed = next.trim_start();
    if so_far.is_empty() || trimmed.is_empty() {
        return next;
    }
    let lead = next.len() - trimmed.len();
    let skip = shared_prefix(so_far, trimmed).max(tail_overlap(so_far, trimmed));
    if skip == 0 {
        return next;
    }
    let at = lead + byte_of(trimmed, skip);
    &next[at..]
}

fn take_trailing_marker(section: &mut Section) -> Option<(String, i64)> {
    let text = section.text.trim_end().to_owned();
    if let Some(number) = crate::projects::page_marker(text.trim()) {
        section.text.clear();
        section.first_page = None;
        section.last_page = None;
        section.title.clear();
        return Some((text, number));
    }
    let (rest, last) = text.rsplit_once('\n')?;
    let number = crate::projects::page_marker(last)?;
    if rest.trim().is_empty() {
        return None;
    }
    rest.clone_into(&mut section.text);
    section.last_page = rest
        .lines()
        .rev()
        .find_map(crate::projects::page_marker)
        .or(section.first_page);
    Some((last.to_owned(), number))
}

fn shared_prefix(so_far: &str, next: &str) -> usize {
    let n = so_far
        .chars()
        .zip(next.chars())
        .take_while(|(a, b)| a == b)
        .count();
    usize::from(n >= MIN_OVERLAP) * n
}

fn tail_overlap(so_far: &str, next: &str) -> usize {
    let tail: String = so_far.chars().rev().take(800).collect();
    let tail: Vec<char> = tail.chars().rev().collect();
    let next: Vec<char> = next.chars().collect();
    let mut best = 0;
    for start in 0..tail.len() {
        let n = tail.len() - start;
        if n < MIN_OVERLAP || n > next.len() || n <= best {
            continue;
        }
        if tail[start..].iter().zip(&next).all(|(a, b)| a == b) {
            best = n;
        }
    }
    best
}

fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(index, _)| index)
}

fn push_line(section: &mut Section, line: &str) {
    if !section.text.is_empty() {
        section.text.push('\n');
    }
    section.text.push_str(line);
}

fn chunks(line: &str, size: usize) -> Vec<&str> {
    if line.chars().count() <= size {
        return vec![line];
    }
    let mut out = Vec::new();
    let mut rest = line;
    while rest.chars().count() > size {
        let end = byte_of(rest, size);
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

const HEADING_STARTS: &[&str] = &[
    "chapter ",
    "глава ",
    "раздел ",
    "част ",
    "урок ",
    "lesson ",
    "unit ",
    "section ",
    "тема ",
];

fn is_heading(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with('#') {
        let text = trimmed.trim_start_matches('#').trim();
        return (1..=80).contains(&text.chars().count());
    }
    let text = heading_text(line);
    let chars = text.chars().count();
    if !(4..=80).contains(&chars) {
        return false;
    }
    let lower = text.to_lowercase();
    HEADING_STARTS.iter().any(|start| lower.starts_with(start))
}

fn heading_text(line: &str) -> String {
    line.trim().trim_start_matches('#').trim().to_owned()
}

fn cap(mut sections: Vec<Section>) -> Vec<Section> {
    while sections.len() > MAX_SECTIONS {
        let mut best = 0;
        let mut best_size = usize::MAX;
        for index in 0..sections.len() - 1 {
            let size =
                sections[index].text.chars().count() + sections[index + 1].text.chars().count();
            if size < best_size {
                best = index;
                best_size = size;
            }
        }
        let next = sections.remove(best + 1);
        let cur = &mut sections[best];
        if cur.title.is_empty() {
            cur.title = next.title;
        } else if !next.title.is_empty() && !cur.title.contains(&next.title) {
            cur.title = format!("{} / {}", cur.title, next.title);
        }
        cur.last_page = next.last_page.or(cur.last_page);
        if !cur.text.is_empty() && !next.text.is_empty() {
            cur.text.push('\n');
        }
        cur.text.push_str(&next.text);
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_give_printed_and_pdf_pages() {
        let text =
            "[page 349: p. 341]\n# 4.1 Related Rates\nRates.\n[page 350: p. 342]\nMore rates.";
        let cut = sections(text);
        assert_eq!(
            pages_of(&cut[0]),
            "printed pages 341–342, PDF pages 349–350"
        );
        assert_eq!(
            range_label(&cut),
            "printed pages 341–342, PDF pages 349–350"
        );
        assert_eq!(pages_of(&sections("[page 2]\nNo labels.")[0]), "page 2");
    }

    fn book() -> String {
        "\
[page 1]
Глава 1. Клетки
Мембраната държи клетката.
[page 2]
Още за мембраната.
[page 3]
Глава 2. Енергия
Митохондриите правят АТФ.
[page 4]
Още за енергията.
"
        .into()
    }

    #[test]
    fn chapters_keep_their_pages() {
        let sections = sections(&book());
        assert_eq!(sections.len(), 2, "{sections:?}");
        assert_eq!(sections[0].title, "Глава 1. Клетки");
        assert_eq!(
            (sections[0].first_page, sections[0].last_page),
            (Some(1), Some(2))
        );
        assert!(sections[0].text.contains("Още за мембраната."));
        assert_eq!(sections[1].title, "Глава 2. Енергия");
        assert_eq!(
            (sections[1].first_page, sections[1].last_page),
            (Some(3), Some(4))
        );
        assert_eq!(range_label(&sections), "pages 1–4");
    }

    #[test]
    fn a_book_with_many_chapters_is_merged_not_dropped() {
        let mut text = String::new();
        for page in 1..=50 {
            let _ = writeln!(text, "[page {page}]\nГлава {page}. Тема\nКратко.");
        }
        let sections = sections(&text);
        assert_eq!(sections.len(), MAX_SECTIONS);
        let joined = sections
            .iter()
            .map(|section| section.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("Глава 1. Тема"), "{joined}");
        assert!(joined.contains("Глава 50. Тема"), "{joined}");
        assert_eq!(range_label(&sections), "pages 1–50");
    }

    #[test]
    fn the_subject_tells_two_books_with_the_same_sections_apart() {
        let book = |a: &str, b: &str| {
            vec![
                Section {
                    title: "5 Chapter".into(),
                    level: 1,
                    ..Section::default()
                },
                Section {
                    title: format!("5.3 {a}"),
                    level: 2,
                    ..Section::default()
                },
                Section {
                    title: format!("5.4 {b}"),
                    level: 2,
                    ..Section::default()
                },
            ]
        };
        let integrals = book(
            "The Fundamental Theorem of Calculus",
            "Integration Formulas",
        );
        let series = book("The Divergence and Integral Tests", "Comparison Tests");
        let task = "Study guide for the sequences and series chapter: convergence tests, 5.3-5.4";
        assert!(
            subject_score(&series, task, Some("5.3-5.4"))
                > subject_score(&integrals, task, Some("5.3-5.4"))
        );
    }

    #[test]
    fn a_cited_report_numbers_its_headings_after_the_sources_before() {
        let sections = vec![
            Section {
                title: "1 One".into(),
                level: 1,
                first_page: Some(3),
                last_page: Some(4),
                ..Section::default()
            },
            Section {
                title: "2 Two".into(),
                level: 1,
                first_page: Some(5),
                last_page: Some(9),
                ..Section::default()
            },
        ];
        let read = Read {
            cite: true,
            chosen: vec![0, 1],
            notes: vec![
                Note {
                    text: "a".into(),
                    failed: false,
                },
                Note {
                    text: "b".into(),
                    failed: false,
                },
            ],
            ..Read::default()
        };
        let numbered = number_sources(&report("b.pdf", &sections, &read), 3);
        assert!(numbered.contains("[source 3]\na"), "{numbered}");
        assert!(numbered.contains("[source 4]\nb"), "{numbered}");
        assert!(!numbered.contains(SOURCE_MARK));
    }

    #[test]
    fn the_report_names_every_section_and_a_failure() {
        let sections = sections(&book());
        let notes = vec![
            Note {
                text: "Мембрана.".into(),
                failed: false,
            },
            Note {
                text: "the model returned nothing".into(),
                failed: true,
            },
        ];
        let read = Read {
            chosen: vec![0, 1],
            notes,
            ..Read::default()
        };
        let report = report("Учебник.pdf", &sections, &read);
        assert!(report.contains("1 of 2 sections, pages 1–4"), "{report}");
        assert!(report.contains("## Глава 1. Клетки (pages 1–2)\nМембрана."));
        assert!(report.contains("## Глава 2. Енергия"));
        assert!(report.contains("not skipped in silence"));
        assert!(report.contains("whole file, not a sample"));
    }

    /// Chapter 4 of a textbook as the reader marks it: bookmarks for the
    /// chapter and its sections, type-size headings for the subsections.
    fn textbook() -> String {
        "\
[page 348: p. 340]
## Glossary
Terms of chapter 3, with enough words in them to count as a part of the book.
[page 349: p. 341]
# Chapter 4. Applications of Derivatives
### Introduction
Rockets and their launch.
[page 350: p. 342]
## 4.1. Related Rates*
### Learning Objectives
Express changing quantities.
### Setting up Related-Rates Problems
A balloon is inflated.
[page 351: p. 343]
### Examples of the Process
An airplane flies at a constant elevation.
[page 361: p. 353]
Exercises for 4.1.
[page 362: p. 354]
[look: maths]
## 4.2. Linear Approximations and Differentials*
### Linear Approximation of a Function at a Point
The tangent line approximates the function.
[page 366: p. 358]
### Differentials
dy = f'(x) dx.
[page 373: p. 365]
## 4.10. Antiderivatives*
### Initial-Value Problems
y' = f(x), y(x0) = y0.
[page 375: p. 367]
# Chapter 5. Integration
## 5.1. Approximating Areas*
Riemann sums.
[page 900: p. 892]
# Answer Key
## Chapter 4
Answers to the exercises.
"
        .into()
    }

    #[test]
    fn every_heading_has_its_pages_through_its_last_subsection() {
        let cut = outline_sections(&textbook());
        let titles: Vec<&str> = cut.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles.len(), 16, "{titles:?}");
        let find = |title: &str| cut.iter().find(|s| s.title == title).unwrap();
        assert_eq!(
            pages_of(find("4.1. Related Rates*")),
            "printed pages 342–353, PDF pages 350–361"
        );
        assert_eq!(
            pages_of(find("Examples of the Process")),
            "printed pages 343–353, PDF pages 351–361"
        );
        assert_eq!(
            pages_of(find("Chapter 4. Applications of Derivatives")),
            "printed pages 341–366, PDF pages 349–374"
        );
        assert_eq!(
            pages_of(find("Differentials")),
            "printed pages 358–364, PDF pages 366–372"
        );
        assert!(
            find("4.2. Linear Approximations and Differentials*")
                .text
                .starts_with("[page 362: p. 354]\n[look: maths]\n## 4.2.")
        );
    }

    #[test]
    fn named_chapters_and_sections_are_read_out_of_the_question() {
        let numbers = |q: &str, bare: bool| -> Vec<String> {
            wanted(q, bare).into_iter().map(|w| w.number).collect()
        };
        assert_eq!(
            numbers(
                "Write a detailed study guide for chapters 1 and 2 covering every section",
                false
            ),
            ["1", "2"]
        );
        assert_eq!(
            numbers("Study guide for chapter 4's sections 4.1–4.10", false),
            [
                "4", "4.1", "4.2", "4.3", "4.4", "4.5", "4.6", "4.7", "4.8", "4.9", "4.10"
            ]
        );
        assert_eq!(numbers("Конспект на глави 3 до 5", false), ["3", "4", "5"]);
        assert_eq!(numbers("summarise §2.3 and section 7", false), ["2.3", "7"]);
        assert_eq!(numbers("1-2", true), ["1", "2"]);
        assert!(wanted("What is on page 12 of the 2 books?", false).is_empty());
        assert!(wanted("4.1-4.3", true).iter().all(|w| !w.chapter));
        assert!(wanted("chapter 4", false)[0].chapter);
    }

    #[test]
    fn a_chapter_is_read_with_its_sections_and_nothing_else() {
        let cut = outline_sections(&textbook());
        let chosen = select(&cut, &wanted("chapter 4", false));
        let titles: Vec<&str> = chosen.iter().map(|&i| cut[i].title.as_str()).collect();
        assert_eq!(
            titles.first(),
            Some(&"Chapter 4. Applications of Derivatives")
        );
        assert_eq!(titles.last(), Some(&"Initial-Value Problems"));
        assert!(titles.contains(&"Examples of the Process"), "{titles:?}");
        assert!(
            !titles
                .iter()
                .any(|t| t.contains("Glossary") || t.contains("5."))
        );
        let chosen = select(&cut, &wanted("sections 4.1 and 4.10", false));
        let titles: Vec<&str> = chosen.iter().map(|&i| cut[i].title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "4.1. Related Rates*",
                "Learning Objectives",
                "Setting up Related-Rates Problems",
                "Examples of the Process",
                "4.10. Antiderivatives*",
                "Initial-Value Problems"
            ]
        );
        assert!(select(&cut, &wanted("chapter 9", false)).is_empty());
    }

    #[test]
    fn a_whole_book_is_packed_into_few_calls_that_keep_every_heading() {
        let mut text = String::new();
        for chapter in 1..=30 {
            let _ = writeln!(text, "[page {chapter}]\n# Chapter {chapter}. Topic");
            for section in 1..=6 {
                let _ = writeln!(
                    text,
                    "## {chapter}.{section} Part\n{}",
                    "Words. ".repeat(900)
                );
            }
        }
        let cut = outline_sections(&text);
        let all: Vec<usize> = (0..cut.len()).collect();
        let packed = groups(&cut, &all);
        assert!(packed.len() <= MAX_SECTIONS, "{}", packed.len());
        let members: Vec<usize> = packed.iter().flat_map(|g| g.members.clone()).collect();
        let mut unique = members.clone();
        unique.dedup();
        assert_eq!(unique, all);
    }

    #[test]
    fn notes_are_split_by_their_markers_and_a_skipped_one_is_none() {
        let reply = "@1\nRates of change.\n\n**@2** Balloons.\nMore on balloons.\n@4 Out of range.";
        let notes = split_notes(reply, 3);
        assert_eq!(notes[0].as_deref(), Some("Rates of change."));
        assert_eq!(
            notes[1].as_deref(),
            Some("Balloons.\nMore on balloons.\n@4 Out of range.")
        );
        assert_eq!(notes[2], None);
    }

    #[test]
    fn a_reply_is_checked_for_each_heading_without_its_number() {
        let headings = vec![
            "4.1. Related Rates*".to_owned(),
            "Setting up Related-Rates Problems".to_owned(),
            "4.2. Linear Approximations and Differentials*".to_owned(),
        ];
        let reply =
            "## 4.1 Related rates (printed pp. 342–353)\n### Setting up related-rates problems";
        assert_eq!(
            missing(&headings, reply),
            ["4.2. Linear Approximations and Differentials*"]
        );
    }

    #[test]
    fn the_report_lists_a_chapter_by_heading_and_asks_for_every_one() {
        let cut = outline_sections(&textbook());
        let chosen = select(&cut, &wanted("sections 4.1", false));
        let notes = (0..cut.len())
            .map(|i| Note {
                text: format!("Note {i}."),
                failed: false,
            })
            .collect();
        let read = Read {
            cite: false,
            chosen,
            notes,
            scope: Some("section 4.1".into()),
            unmatched: None,
            every: true,
        };
        let report = report("calc1.pdf", &cut, &read);
        assert!(
            report
                .contains("section 4.1: 4 of 4 headings, printed pages 342–353, PDF pages 350–361"),
            "{report}"
        );
        assert!(
            report.contains(
                "## 4.1. Related Rates* (printed pages 342–353, PDF pages 350–361)\nNote 3."
            ),
            "{report}"
        );
        assert!(
            report
                .contains("### Examples of the Process (printed pages 343–353, PDF pages 351–361)"),
            "{report}"
        );
        assert!(report.contains("a part on every heading above"), "{report}");
    }

    #[test]
    fn a_study_guide_to_named_chapters_is_covered() {
        assert!(wants_named_parts("Make a study guide for chapter 4"));
        assert!(wants_named_parts("Обобщи глава 3"));
        assert!(!wants_named_parts("What does chapter 4 say about rockets?"));
        assert!(wants_every_section("Study guide for chapter 4", true));
        assert!(!wants_every_section("Summarise the whole book", false));
    }

    #[test]
    fn whole_document_questions_are_recognised() {
        assert!(wants_whole_document(
            "Summarise every chapter of the textbook"
        ));
        assert!(wants_whole_document("Summarize the whole book"));
        assert!(wants_whole_document("Обобщи цялата книга по глави"));
        assert!(wants_whole_document(
            "Make a study guide for the whole textbook"
        ));
        assert!(!wants_whole_document("Какъв е депозитът?"));
        assert!(!wants_whole_document("Study guide for chapter 3"));
        assert!(!wants_whole_document("What does page 12 say about cells?"));
    }

    #[test]
    fn a_named_file_wins_over_a_longer_one() {
        let files = vec![("notes.pdf".into(), 10), ("Учебник.pdf".into(), 2_000_000)];
        let picked = pick_file(&files, "Summarise every chapter of notes.pdf").unwrap();
        assert_eq!(picked.0, "notes.pdf");
        let longest = pick_file(&files, "Summarise every chapter").unwrap();
        assert_eq!(longest.0, "Учебник.pdf");
    }

    #[test]
    fn a_continuation_drops_a_repeated_ending_or_a_restart() {
        let so_far = "The report begins with the history of the city and its long river.";
        let next = "city and its long river. It then describes the bridges.";
        assert_eq!(
            drop_overlap(so_far, next),
            " It then describes the bridges."
        );
        let restart = format!("{so_far} The bridges come last.");
        assert_eq!(drop_overlap(so_far, &restart), " The bridges come last.");
        assert_eq!(
            drop_overlap(so_far, "A short new line."),
            "A short new line."
        );
    }
}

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

/// What the reply is given: a note per section and the pages they span.
pub fn report(name: &str, sections: &[Section], notes: &[Note]) -> String {
    let n = sections.len();
    let failed = notes.iter().filter(|note| note.failed).count();
    let read = n.saturating_sub(failed);
    let mut out = format!(
        "[Coverage of \"{name}\": {read} of {n} sections, {}. This is the whole file, not a sample.]",
        range_label(sections)
    );
    if failed > 0 {
        let _ = write!(
            out,
            "\n[{failed} sections could not be read. Their pages are listed so they are not skipped in silence.]"
        );
    }
    for (index, section) in sections.iter().enumerate() {
        let title = if section.title.is_empty() {
            format!("Part {}", index + 1)
        } else {
            section.title.clone()
        };
        let note = notes
            .get(index)
            .map_or("no note", |note| note.text.as_str());
        let _ = write!(out, "\n\n## {title} ({})\n{note}", pages_of(section));
    }
    out.push_str(
        "\n\n[End of coverage. Write the answer from these notes and say which pages it covers. \
         Do not walk the file again with read_project_file.]",
    );
    out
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
                .or(section.first_label.as_deref()),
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
        let report = report("Учебник.pdf", &sections, &notes);
        assert!(report.contains("1 of 2 sections, pages 1–4"), "{report}");
        assert!(report.contains("## Глава 1. Клетки (pages 1–2)\nМембрана."));
        assert!(report.contains("## Глава 2. Енергия"));
        assert!(report.contains("not skipped in silence"));
        assert!(report.contains("whole file, not a sample"));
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

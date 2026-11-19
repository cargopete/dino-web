//! Checks the figures in a made file against what the reply had to go on.
//!
//! A follow-up cannot see pages read in an earlier reply, and a coursework once
//! went out with eight percentages recalled from them, four of them wrong.

use std::collections::HashSet;

use serde_json::Value;

const MAX_LISTED: usize = 10;

/// How the trace note on such a file begins; the daily report counts them by it.
pub const UNCHECKED: &str = "figures in the file that nothing read holds";

/// Each number as written, and whether a percent sign follows it.
fn numbers(text: &str) -> Vec<(&str, bool)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i + 1 < bytes.len() && matches!(bytes[i], b'.' | b',') && bytes[i + 1].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        let after = text[i..].trim_start_matches([' ', '\u{a0}']);
        found.push((&text[start..i], after.starts_with('%')));
    }
    found
}

/// "27,0" and "27.0" and "27" are one figure.
fn canonical(written: &str) -> String {
    let dotted = written.replace(',', ".");
    if dotted.contains('.') {
        dotted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        dotted
    }
}

fn strings<'a>(value: &'a Value, into: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => into.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        // A block's kind and a picture's id are not the file's words.
        Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "type" | "image"))
            .for_each(|(_, item)| strings(item, into)),
        _ => {}
    }
}

/// How many words the file's text has.
pub fn words(made: &Value) -> usize {
    let mut texts = Vec::new();
    strings(made, &mut texts);
    texts.iter().map(|t| t.split_whitespace().count()).sum()
}

/// Percentages written with a decimal in `made` whose number is nowhere in
/// `seen`. Whole ones are left alone: "20%" is as often a manner of speaking.
pub fn unseen_percentages(made: &Value, seen: &[&str]) -> Vec<String> {
    let mut texts = Vec::new();
    strings(made, &mut texts);
    unseen(&texts, seen, true)
}

/// Numbers written with a decimal in a reply from a project, such as a grade,
/// a dose or a sum, whose number is nowhere in `seen`.
pub fn unseen_decimals(reply: &str, seen: &[&str]) -> Vec<String> {
    unseen(&[reply], seen, false)
}

/// Of `figures`, those whose number is still in none of `texts`.
pub fn still_unseen(figures: Vec<String>, texts: &[&str]) -> Vec<String> {
    let known = known(texts);
    figures
        .into_iter()
        .filter(|figure| !known.contains(&canonical(figure.trim_end_matches('%'))))
        .collect()
}

fn known(texts: &[&str]) -> HashSet<String> {
    texts
        .iter()
        .flat_map(|text| numbers(text))
        .map(|(written, _)| canonical(written))
        .collect()
}

fn unseen(texts: &[&str], seen: &[&str], percent_only: bool) -> Vec<String> {
    let known = known(seen);
    let mut unseen: Vec<String> = Vec::new();
    for (written, percent) in texts.iter().flat_map(|text| numbers(text)) {
        let figure = if percent {
            format!("{written}%")
        } else {
            written.to_owned()
        };
        if (percent || !percent_only)
            && written.contains(['.', ','])
            && !known.contains(&canonical(written))
            && !unseen.contains(&figure)
        {
            unseen.push(figure);
        }
    }
    unseen.truncate(MAX_LISTED);
    unseen
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_percentage_on_no_page_is_found_and_one_that_was_read_is_not() {
        let made = json!({
            "title": "Курсова работа",
            "blocks": [
                { "type": "paragraph", "text": "Депозитите нарастват с 10,7% на годишна база, а кредитите с 20,7 %." },
                { "type": "table", "rows": [["Жилищни", "26,3%"], ["Потребителски", "16,0%"]] },
                { "type": "paragraph", "text": "Около 20% самоучастие; 1,92 евро депозит на едно евро кредит." }
            ]
        });
        let seen = [
            "Кредитите се увеличават с 20.7% (21.1% през декември).",
            "Потребителските кредити се увеличават с 16% спрямо септември 2025 г.",
        ];
        assert_eq!(unseen_percentages(&made, &seen), ["10,7%", "26,3%"]);
        assert!(unseen_percentages(&made, &[seen[0], seen[1], "10.7 | 26.30"]).is_empty());
    }

    #[test]
    fn a_decimal_in_a_reply_is_checked_against_the_files() {
        let reply = "Оценката е 5,50, дозата 2.5 mg, а наемът 500 лв. на месец (виж [1](/api/files/a#page=3)).";
        let seen = ["Наем: 500 лв.", "Доза 2,5 mg два пъти дневно."];
        assert_eq!(unseen_decimals(reply, &seen), ["5,50"]);
        assert!(still_unseen(vec!["5,50".into()], &["Средна оценка 5.5"]).is_empty());
        assert_eq!(still_unseen(vec!["10,7%".into()], &["11%"]), ["10,7%"]);
    }

    #[test]
    fn words_are_counted_across_every_text_in_the_file() {
        let made = json!({ "title": "Two words", "blocks": [{ "type": "paragraph", "text": "three more words" }, { "rows": [["a", "b"]] }] });
        assert_eq!(words(&made), 7);
    }
}

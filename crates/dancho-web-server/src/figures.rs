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
        // "(8,11)" and "\\frac12,1" separate two numbers; a decimal comma is never so placed.
        let listed = bytes.get(i) == Some(&b',') && start > 0 && {
            let tail = bytes[i + 1..].iter().position(|b| !b.is_ascii_digit());
            let closes = tail.is_some_and(|at| matches!(bytes[i + 1 + at], b')' | b']' | b','));
            matches!(bytes[start - 1], b'{')
                || bytes[start - 1].is_ascii_alphabetic()
                || (matches!(bytes[start - 1], b'(' | b'[' | b',') && closes)
        };
        if !listed
            && i + 1 < bytes.len()
            && matches!(bytes[i], b'.' | b',')
            && bytes[i + 1].is_ascii_digit()
        {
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

/// The person's own numbers that sums are worked from; a pasted assignment
/// can hold dozens, and past this many any figure is within reach of some pair.
const MAX_OWN: usize = 12;
/// What a figure is converted by, as 12 s against 48 h is 12 against 48 × 3600.
const UNITS: [f64; 5] = [60.0, 3600.0, 24.0, 7.0, 365.0];

/// The values the person's numbers give by the sums a figure is usually
/// worked out with: a sum, difference, product, ratio or change of two of
/// them; a difference scaled by a third, as (6.8% − 0.4%) × 40%; and the
/// change from one to another in other units, as 12 s against 48 h. A
/// percentage stands for itself and its fraction, as 40% for 40 and 0.4.
/// Any two sums over even a dozen numbers reach almost every figure to one
/// decimal, and pages read hold hundreds, so neither is allowed.
fn worked_out(own: &[&str]) -> Sums {
    let mut base: Vec<f64> = Vec::new();
    for (written, percent) in own.iter().flat_map(|text| numbers(text)) {
        let Ok(value) = canonical(written).parse::<f64>() else {
            continue;
        };
        let mut push = |v: f64| {
            if v != 0.0 && !base.contains(&v) {
                base.push(v);
            }
        };
        push(value);
        if percent {
            push(value / 100.0);
        }
        if base.len() >= MAX_OWN {
            break;
        }
    }
    let mut sums = Sums::default();
    for (i, &a) in base.iter().enumerate() {
        for (j, &b) in base.iter().enumerate() {
            if i == j {
                continue;
            }
            sums.one.extend([a + b, a - b, a * b, a / b, (a - b) / a]);
            for &c in &base {
                sums.two.extend([(a - b) * c, (a - b) / c]);
            }
        }
        for unit in UNITS {
            for converted in [a * unit, a / unit] {
                for &c in &base {
                    sums.two
                        .extend([(converted - c) / converted, c / converted]);
                }
            }
        }
    }
    sums.one.extend(base);
    for values in [&mut sums.one, &mut sums.two] {
        values.retain(|v| v.is_finite());
        values.sort_by(f64::total_cmp);
    }
    sums
}

/// Values one sum and two sums away from the person's numbers.
#[derive(Default)]
struct Sums {
    one: Vec<f64>,
    two: Vec<f64>,
}

/// Whether `written`, as a percentage, is one of the sums to the places it is
/// written to, as it stands or, from a ratio, times 100. Two sums reach about
/// half of all figures to one decimal, so only one written to two or more is
/// taken to be one of those.
fn reached(written: &str, sums: &Sums) -> bool {
    let canonical = canonical(written);
    let Ok(figure) = canonical.parse::<f64>() else {
        return false;
    };
    let places = canonical.split_once('.').map_or(0, |(_, d)| d.len());
    let half = 0.5 * 10f64.powi(-i32::try_from(places).unwrap_or(0));
    let within = |values: &[f64], low: f64, high: f64| {
        let from = values.partition_point(|v| *v < low);
        values.get(from).is_some_and(|v| *v <= high)
    };
    let found = |values: &[f64]| {
        within(values, figure - half, figure + half)
            || (figure <= 100.0 + half
                && within(values, (figure - half) / 100.0, (figure + half) / 100.0))
    };
    found(&sums.one) || (places >= 2 && found(&sums.two))
}

/// Percentages written with a decimal in `made` whose number is nowhere in
/// `seen` and that no simple sum on the numbers in `own`, the person's
/// messages, gives. Whole ones are left alone: "20%" is as often a manner of
/// speaking.
pub fn unseen_percentages(made: &Value, seen: &[&str], own: &[&str]) -> Vec<String> {
    let mut texts = Vec::new();
    strings(made, &mut texts);
    let mut seen = seen.to_vec();
    seen.extend(own);
    unseen(&texts, &seen, (true, own))
}

/// Numbers written with a decimal in a reply from a project, such as a grade,
/// a dose or a sum, whose number is nowhere in `seen`.
pub fn unseen_decimals(reply: &str, seen: &[&str]) -> Vec<String> {
    unseen(&[reply], seen, (false, &[]))
}

/// Of `figures`, those whose number is still in none of `texts`.
pub fn still_unseen(figures: Vec<String>, texts: &[&str]) -> Vec<String> {
    let known = known(texts);
    figures
        .into_iter()
        .filter(|figure| !known.contains(&canonical(figure.trim_end_matches('%'))))
        .collect()
}

/// The numbers in `texts`, in digits or in words.
fn known(texts: &[&str]) -> HashSet<String> {
    texts
        .iter()
        .flat_map(|text| {
            numbers(text)
                .into_iter()
                .map(|(written, _)| canonical(written))
                .chain(crate::numerals::values(text))
        })
        .collect()
}

/// `own` are the person's messages, whose numbers a figure may be worked out from.
fn unseen(texts: &[&str], seen: &[&str], (percent_only, own): (bool, &[&str])) -> Vec<String> {
    let known = known(seen);
    let mut unseen: Vec<String> = Vec::new();
    let mut sums: Option<Sums> = None;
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
            && !reached(written, sums.get_or_insert_with(|| worked_out(own)))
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
        assert_eq!(unseen_percentages(&made, &seen, &[]), ["10,7%", "26,3%"]);
        assert!(unseen_percentages(&made, &[seen[0], seen[1], "10.7 | 26.30"], &[]).is_empty());
    }

    /// The deck of 2026-11-18: four figures worked out from the person's own numbers.
    #[test]
    fn sums_on_the_persons_own_numbers_are_not_flagged_and_a_made_up_one_is() {
        let made = json!({ "title": "Геоикономика", "slides": [
            { "title": "Реален доход", "bullets": [
                "(6.8% − 0.4%) × 40% = 2.56%",
                "Банката взема 9.6%, трансграничните 3.2%",
                "Сетълментът е по-бърз с 99.9931%",
                "Делът на CBDC расте с 7.83% годишно",
                "Златото поскъпва с 17.3%"
            ]}
        ]});
        assert_eq!(unseen_percentages(&made, &[], &OWN), ["7.83%", "17.3%"]);
        assert_eq!(unseen_percentages(&made, &[], &[]).len(), 8);
    }

    const OWN: [&str; 1] = [
        "Ключовият лихвен процент е 6.8%, инфлацията 0.4%, а 40% от резервите са в злато. \
         Сетълментът пада от 48 h на 12 s. Таксата е 12% годишно, 80% от нея за банката, а \
         4% от сделките са трансгранични.",
    ];

    /// Sums loose enough to reach most figures would let made-up ones through.
    #[test]
    fn the_sums_reach_few_of_all_figures() {
        let sums = worked_out(&OWN);
        let one = (1..1000)
            .filter(|n| reached(&format!("{}.{}", n / 10, n % 10), &sums))
            .count();
        let two = (1..10_000)
            .filter(|n| reached(&format!("{}.{:02}", n / 100, n % 100), &sums))
            .count();
        assert!(one < 200, "{one} of 999 figures to one decimal");
        assert!(two < 1000, "{two} of 9999 figures to two decimals");
    }

    #[test]
    fn a_decimal_in_a_reply_is_checked_against_the_files() {
        let reply = "Оценката е 5,50, дозата 2.5 mg, а наемът 500 лв. на месец (виж [1](/api/files/a#page=3)).";
        let seen = ["Наем: 500 лв.", "Доза 2,5 mg два пъти дневно."];
        assert_eq!(unseen_decimals(reply, &seen), ["5,50"]);
        assert!(still_unseen(vec!["5,50".into()], &["Средна оценка 5.5"]).is_empty());
        assert_eq!(still_unseen(vec!["10,7%".into()], &["11%"]), ["10,7%"]);
    }

    /// The lecture of 2026-11-19, whose transcript says the length in words.
    #[test]
    fn a_pair_of_numbers_is_not_a_decimal() {
        let reply = "Точката (8,11) и $\\frac12,1$ са дадени, а дозата (2,5 mg) не е.";
        assert_eq!(unseen_decimals(reply, &[]), ["2,5"]);
    }

    #[test]
    fn a_figure_the_source_writes_in_words_is_not_flagged() {
        let reply = "The lecture is 1.5 hours long, the break 0,5 hours and the fee 2.75 lv.";
        let seen = ["So this lecture is one and a half hours, with a half hour break."];
        assert_eq!(unseen_decimals(reply, &seen), ["2.75"]);
        let seen = ["Лекцията е час и половина, с почивка от половин час."];
        assert_eq!(unseen_decimals(reply, &seen), ["2.75"]);
        assert!(still_unseen(vec!["2,75".into()], &["две цяло седемдесет и пет"]).is_empty());
    }

    #[test]
    fn words_are_counted_across_every_text_in_the_file() {
        let made = json!({ "title": "Two words", "blocks": [{ "type": "paragraph", "text": "three more words" }, { "rows": [["a", "b"]] }] });
        assert_eq!(words(&made), 7);
    }
}

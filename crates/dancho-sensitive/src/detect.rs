//! What counts as a private detail, found in running text. The checks for a
//! whole value are burrmill's (`burrmill-wasm/src/pseudonym.rs`); finding them
//! inside a sentence, cards and EGNs are added here.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Email,
    Iban,
    Card,
    Egn,
    Phone,
}

impl Kind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Email => "EMAIL",
            Self::Iban => "IBAN",
            Self::Card => "CARD",
            Self::Egn => "EGN",
            Self::Phone => "PHONE",
        }
    }
}

/// A detail at `start..end`, in bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// The kind of a whole value, as one cell of a table holds it.
#[must_use]
pub fn kind_of(text: &str) -> Option<Kind> {
    let found = find(text);
    match found.as_slice() {
        [one] if one.start == 0 && one.end == text.len() => Some(one.kind),
        _ => None,
    }
}

/// Every detail in `text`, left to right, none overlapping.
pub fn find(text: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let before = text[..i].chars().next_back();
        let hit = email_at(text, i, before).or_else(|| number_at(text, i, before));
        if let Some(found) = hit {
            i = found.end;
            out.push(found);
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

fn email_at(text: &str, i: usize, before: Option<char>) -> Option<Found> {
    if before.is_some_and(|c| local_char(c) || c == '@') {
        return None;
    }
    let local = text[i..]
        .find(|c: char| !local_char(c))
        .map_or(text.len(), |n| i + n);
    if local == i || !text[local..].starts_with('@') {
        return None;
    }
    let host = local + 1;
    let mut end = text[host..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .map_or(text.len(), |n| host + n);
    // A sentence may end straight after the address.
    while end > host && text[..end].ends_with(['.', '-']) {
        end -= 1;
    }
    is_email(&text[i..end]).then_some(Found {
        start: i,
        end,
        kind: Kind::Email,
    })
}

fn local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '%' | '+')
}

/// IBANs, cards, EGNs and phone numbers: groups of letters and digits joined
/// by single spaces or dashes, tried longest first at each group's end.
fn number_at(text: &str, i: usize, before: Option<char>) -> Option<Found> {
    let first = text[i..].chars().next()?;
    if !(first.is_ascii_alphanumeric() || first == '+' || first == '(') {
        return None;
    }
    if before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '+' | '_' | '@' | '.' | ',')) {
        return None;
    }
    let ends = group_ends(text, i);
    for &end in ends.iter().rev() {
        let candidate = &text[i..end];
        let after = text[end..].chars().next();
        // "12.50" and "3,000" are numbers, not the start of a phone.
        if after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '@')
            || text[end..].starts_with(['.', ','])
                && text[end + 1..].starts_with(|c: char| c.is_ascii_digit())
        {
            continue;
        }
        if let Some(kind) = number_kind(candidate) {
            return Some(Found {
                start: i,
                end,
                kind,
            });
        }
    }
    None
}

/// Where each group in the run starting at `i` ends.
fn group_ends(text: &str, i: usize) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut ends = Vec::new();
    let mut j = i;
    let mut in_group = false;
    while j < bytes.len() && ends.len() < 12 {
        let b = bytes[j];
        if b.is_ascii_alphanumeric() || (j == i && b == b'+') {
            in_group = true;
        } else if b == b'(' || b == b')' {
            if in_group {
                ends.push(j);
            }
            in_group = false;
            if b == b')' {
                ends.push(j + 1);
            }
        } else if (b == b' ' || b == b'-') && in_group {
            ends.push(j);
            in_group = false;
            // Two separators in a row end the run.
            if !bytes
                .get(j + 1)
                .is_some_and(|n| n.is_ascii_alphanumeric() || *n == b'(')
            {
                return ends;
            }
        } else if in_group {
            break;
        } else if !(b == b' ' || b == b'-') {
            return ends;
        }
        j += 1;
    }
    if in_group {
        ends.push(j);
    }
    ends.dedup();
    ends
}

fn number_kind(text: &str) -> Option<Kind> {
    if is_iban(text) {
        return Some(Kind::Iban);
    }
    if text.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let separated = digits.len() != text.len();
    if is_card(text, &digits) {
        Some(Kind::Card)
    } else if !separated && is_egn(&digits) {
        Some(Kind::Egn)
    } else if is_phone(text, &digits) {
        Some(Kind::Phone)
    } else {
        None
    }
}

pub fn is_email(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    let charset = |part: &str, local: bool| {
        part.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || c == '.'
                || c == '-'
                || (local && matches!(c, '_' | '%' | '+'))
        })
    };
    if !charset(local, true) || !charset(domain, false) || !domain.contains('.') {
        return false;
    }
    domain
        .rsplit_once('.')
        .is_some_and(|(_, tld)| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
}

pub fn is_iban(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if !(15..=34).contains(&compact.len()) {
        return false;
    }
    let upper = compact.to_ascii_uppercase();
    let b = upper.as_bytes();
    if !(b[0].is_ascii_uppercase()
        && b[1].is_ascii_uppercase()
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4..].iter().all(u8::is_ascii_alphanumeric))
    {
        return false;
    }
    let rearranged = format!("{}{}", &upper[4..], &upper[..4]);
    let mut rem = 0u32;
    for c in rearranged.bytes() {
        let n = if c.is_ascii_digit() {
            u32::from(c - b'0')
        } else {
            u32::from(c - b'A' + 10)
        };
        rem = if n < 10 { rem * 10 + n } else { rem * 100 + n } % 97;
    }
    rem == 1
}

fn is_card(text: &str, digits: &str) -> bool {
    if !(13..=19).contains(&digits.len())
        || digits.starts_with('0')
        || text
            .chars()
            .any(|c| !(c.is_ascii_digit() || c == ' ' || c == '-'))
    {
        return false;
    }
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                if d * 2 > 9 { d * 2 - 9 } else { d * 2 }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// A Bulgarian personal number: a real birth date and its check digit.
pub fn is_egn(digits: &str) -> bool {
    const WEIGHTS: [u32; 9] = [2, 4, 8, 5, 10, 9, 7, 3, 6];
    if digits.len() != 10 {
        return false;
    }
    let d: Vec<u32> = digits.bytes().map(|b| u32::from(b - b'0')).collect();
    let month = d[2] * 10 + d[3];
    let day = d[4] * 10 + d[5];
    let month = match month {
        1..=12 => month,
        21..=32 => month - 20,
        41..=52 => month - 40,
        _ => return false,
    };
    let longest = match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day == 0 || day > longest {
        return false;
    }
    let check = d.iter().zip(WEIGHTS).map(|(a, w)| a * w).sum::<u32>() % 11 % 10;
    check == d[9]
}

/// Starting with `+`, `0` or `(`, so an amount or a year never is one.
fn is_phone(text: &str, digits: &str) -> bool {
    if !text.starts_with(['+', '0', '(']) || date_shaped(text) {
        return false;
    }
    if text.starts_with('(') != text.contains(')') {
        return false;
    }
    (8..=15).contains(&digits.len())
}

fn date_shaped(text: &str) -> bool {
    let parts: Vec<&str> = text.split(['-', ' ']).collect();
    matches!(parts.as_slice(), [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(&str, Kind)> {
        find(text)
            .into_iter()
            .map(|f| (&text[f.start..f.end], f.kind))
            .collect()
    }

    #[test]
    fn finds_details_inside_a_sentence() {
        let text = "Пиши на ada.l+bank@example.co.uk. IBAN GB82 WEST 1234 5698 7654 32, \
                    карта 4111 1111 1111 1111, ЕГН 7501020018, тел. +359 888 100 001 или 0888100002.";
        assert_eq!(
            kinds(text),
            [
                ("ada.l+bank@example.co.uk", Kind::Email),
                ("GB82 WEST 1234 5698 7654 32", Kind::Iban),
                ("4111 1111 1111 1111", Kind::Card),
                ("7501020018", Kind::Egn),
                ("+359 888 100 001", Kind::Phone),
                ("0888100002", Kind::Phone),
            ]
        );
    }

    #[test]
    fn leaves_amounts_dates_and_ordinary_numbers_alone() {
        for text in [
            "Paid 1 234 567 BGN on 2024-01-02, order 1234567890.",
            "Total 12345678.90, or 3,000,000,000.",
            "Call at 10:30 on 02.01.2024.",
            "An invalid IBAN GB82 WEST 1234 5698 7654 33.",
            "Not a card: 4111 1111 1111 1112.",
            "user@localhost has no domain",
        ] {
            assert_eq!(kinds(text), [], "{text}");
        }
    }

    #[test]
    fn whole_values() {
        assert_eq!(kind_of("canary.one@example.com"), Some(Kind::Email));
        assert_eq!(kind_of("DE89370400440532013000"), Some(Kind::Iban));
        assert_eq!(kind_of("(02) 981 2345"), Some(Kind::Phone));
        assert_eq!(kind_of("Sofia"), None);
        assert_eq!(kind_of("a@b.co and more"), None);
    }

    #[test]
    fn egn_dates_and_check_digits() {
        assert!(is_egn("7501020018"));
        assert!(is_egn("0441010007"), "born in 2004");
        assert!(!is_egn("7513020014"), "no 13th month");
        assert!(!is_egn("7501020019"), "wrong check digit");
    }
}

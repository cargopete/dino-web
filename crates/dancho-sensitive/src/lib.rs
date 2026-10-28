//! Sensitive chats. Private details become stand-ins like `EMAIL_1` in the
//! browser before a message leaves it, and come back in the reply there. The
//! map between them never leaves the tab.

mod detect;
#[cfg(target_arch = "wasm32")]
mod wasm;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use burrmill_ingest::{Budget, FormatHint, ingest_bytes};

pub use detect::{Kind, find, kind_of};

/// Rows of a table sent at most, and characters of it.
const MAX_ROWS: usize = 5_000;
const MAX_TABLE_CHARS: usize = 150_000;

#[derive(Default)]
pub struct Masker {
    /// The value as compared, without spaces or dashes in a number, to its stand-in.
    forward: BTreeMap<(Kind, String), String>,
    /// The stand-in to the value as first written.
    back: BTreeMap<String, String>,
    counts: BTreeMap<Kind, usize>,
}

impl Masker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many details have stand-ins so far.
    #[must_use]
    pub fn len(&self) -> usize {
        self.back.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.back.is_empty()
    }

    pub fn mask(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for found in find(text) {
            out.push_str(&text[at..found.start]);
            out.push_str(&self.stand_in(found.kind, &text[found.start..found.end]));
            at = found.end;
        }
        out.push_str(&text[at..]);
        out
    }

    /// Stand-ins put back. Text the model wrote that only looks like one is left.
    #[must_use]
    pub fn restore(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        let mut i = 0;
        while i < bytes.len() {
            let boundary = i == 0 || !is_word(bytes[i - 1]);
            if boundary && bytes[i].is_ascii_uppercase() {
                let letters = i + bytes[i..]
                    .iter()
                    .take_while(|b| b.is_ascii_uppercase())
                    .count();
                if bytes.get(letters) == Some(&b'_') {
                    let end = letters
                        + 1
                        + bytes[letters + 1..]
                            .iter()
                            .take_while(|b| b.is_ascii_digit())
                            .count();
                    let whole = end > letters + 1 && bytes.get(end).is_none_or(|b| !is_word(*b));
                    if let Some(value) = whole.then(|| self.back.get(&text[i..end])).flatten() {
                        out.push_str(&text[at..i]);
                        out.push_str(value);
                        at = end;
                        i = end;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out.push_str(&text[at..]);
        out
    }

    /// A CSV read with burrmill-ingest, masked and written back as CSV with a
    /// line about its shape. A column whose every value is one kind of detail
    /// is masked whole; any other cell is masked like running text.
    ///
    /// # Errors
    /// When burrmill-ingest will not read the bytes as a table.
    pub fn table(&mut self, bytes: &[u8]) -> Result<String, String> {
        let budget = Budget::untrusted()
            .max_bytes(20 << 20)
            .max_rows(1_000_000)
            .max_memory_bytes(256 << 20);
        let table = ingest_bytes(bytes, FormatHint::Sniff, &budget).map_err(|e| e.to_string())?;
        let report = table.report();
        let rows = table.preview(MAX_ROWS);
        let columns = report.columns.len();
        let whole: Vec<Option<Kind>> = (0..columns).map(|c| column_kind(&rows, c)).collect();

        let mut out = String::new();
        let names: Vec<String> = report
            .columns
            .iter()
            .map(|c| format!("{} ({})", self.mask(&c.name), c.inferred.name()))
            .collect();
        let _ = writeln!(out, "{} rows; columns: {}.", report.rows, names.join(", "));
        let header: Vec<String> = report.columns.iter().map(|c| self.mask(&c.name)).collect();
        write_row(&mut out, header.iter().map(String::as_str));
        let mut sent = 0usize;
        for row in &rows {
            if out.len() > MAX_TABLE_CHARS {
                break;
            }
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(c, cell)| match (cell, whole.get(c).copied().flatten()) {
                    (None, _) => String::new(),
                    (Some(v), Some(kind)) if !v.is_empty() => self.stand_in(kind, v),
                    (Some(v), _) => self.mask(v),
                })
                .collect();
            write_row(&mut out, cells.iter().map(String::as_str));
            sent += 1;
        }
        if u64::try_from(sent).is_ok_and(|n| n < report.rows) {
            let _ = writeln!(out, "Only the first {sent} rows are included.");
        }
        Ok(out)
    }

    fn stand_in(&mut self, kind: Kind, value: &str) -> String {
        let key = (kind, compare_form(kind, value));
        if let Some(token) = self.forward.get(&key) {
            return token.clone();
        }
        let n = self.counts.entry(kind).or_default();
        *n += 1;
        let token = format!("{}_{n}", kind.label());
        self.forward.insert(key, token.clone());
        self.back.insert(token.clone(), value.to_owned());
        token
    }
}

fn compare_form(kind: Kind, value: &str) -> String {
    match kind {
        Kind::Email => value.to_ascii_lowercase(),
        _ => value
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn column_kind(rows: &[Vec<Option<String>>], c: usize) -> Option<Kind> {
    let mut kind = None;
    for value in rows.iter().filter_map(|r| r.get(c)?.as_deref()) {
        if value.is_empty() {
            continue;
        }
        let got = kind_of(value)?;
        if kind.is_some_and(|k| k != got) {
            return None;
        }
        kind = Some(got);
    }
    kind
}

fn write_row<'a>(out: &mut String, cells: impl Iterator<Item = &'a str>) {
    for (i, cell) in cells.enumerate() {
        if i > 0 {
            out.push(',');
        }
        if cell.contains([',', '"', '\n', '\r']) {
            let _ = write!(out, "\"{}\"", cell.replace('"', "\"\""));
        } else {
            out.push_str(cell);
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_detail_keeps_its_stand_in_and_comes_back() {
        let mut m = Masker::new();
        let sent =
            m.mask("Send GB82 WEST 1234 5698 7654 32 to Ada@Example.com, cc ada@example.com");
        assert_eq!(sent, "Send IBAN_1 to EMAIL_1, cc EMAIL_1");
        assert_eq!(m.mask("Again: GB82WEST12345698765432"), "Again: IBAN_1");
        assert_eq!(m.len(), 2);
        assert_eq!(
            m.restore("Done: IBAN_1 paid, receipt to EMAIL_1. EMAIL_10 and XEMAIL_1 are not ours."),
            "Done: GB82 WEST 1234 5698 7654 32 paid, receipt to Ada@Example.com. \
             EMAIL_10 and XEMAIL_1 are not ours."
        );
    }

    #[test]
    fn a_csv_is_masked_by_column_and_by_cell() {
        let csv = "merchant;email;iban;amount;note\n\
                   KEPT_MERCHANT;canary.one@example.com;GB82WEST12345698765432;-10,00;call 0888 100 001\n\
                   OTHER;canary.two@example.com;DE89370400440532013000;-3,50;\n";
        let mut m = Masker::new();
        let out = m.table(csv.as_bytes()).unwrap();
        for secret in [
            "canary.one@example.com",
            "canary.two@example.com",
            "GB82WEST12345698765432",
            "DE89370400440532013000",
            "0888 100 001",
        ] {
            assert!(!out.contains(secret), "{secret} in\n{out}");
        }
        assert!(out.starts_with("2 rows; columns: merchant"), "{out}");
        assert!(out.contains("KEPT_MERCHANT,EMAIL_1,IBAN_1,"), "{out}");
        assert!(out.contains("call PHONE_1"), "{out}");
        assert_eq!(m.restore("EMAIL_2"), "canary.two@example.com");
    }

    #[test]
    fn a_long_table_says_it_was_cut() {
        let mut csv = String::from("n,v\n");
        for i in 0..6_000 {
            let _ = writeln!(csv, "{i},x");
        }
        let out = Masker::new().table(csv.as_bytes()).unwrap();
        assert!(
            out.contains("Only the first 5000 rows are included."),
            "{}",
            &out[out.len() - 80..]
        );
    }
}

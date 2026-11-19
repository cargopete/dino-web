//! Which words of a cited passage bear out the claim that cites it, and the
//! `[cite: file, p. 35]` marks a reply over files given whole cites them by.

use crate::db::Source;
use crate::retrieve::stems;

/// Long enough for two sentences of a textbook, short enough to read on a chip.
const MAX_QUOTE_CHARS: usize = 320;
/// A claim with fewer words than this takes in the sentence before it.
const CLAIM_WORDS: usize = 6;
const CLAIM_SENTENCES: usize = 4;
/// One word more in common with the claim is as often its topic as its
/// evidence, so a citation keeps the page it links unless another page of the
/// passage holds at least this many more of the claim's words.
const MOVE_MARGIN: usize = 2;

/// Where a whole-file citation points within its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    /// The number printed on the page, as people and the model give it.
    Printed(String),
    /// A page, slide or sheet by its place in the file.
    Place(i64),
}

/// One `[cite: ...]` mark, as byte range of the reply, the file's name and the place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    pub cites: Vec<(String, Option<At>)>,
    /// The sentence the mark stands at the end of.
    pub claim: String,
}

/// Every `[cite: name, p. 35]` in `text`, outside code. One mark may hold
/// several, as `[cite: a.pdf, p. 3; b.docx]`.
pub fn marks(text: &str) -> Vec<Mark> {
    let mut found = Vec::new();
    let mut fenced = false;
    let mut offset = 0;
    let mut since = 0;
    let mut last = String::new();
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced {
            let mut from = 0;
            while let Some(at) = find_open(&line[from..]).map(|at| from + at) {
                let body = at + line[at..].find(':').map_or(0, |c| c + 1);
                let Some(close) = line[body..].find(']').map(|c| body + c) else {
                    break;
                };
                let cites: Vec<(String, Option<At>)> = line[body..close]
                    .split(';')
                    .filter_map(parse_cite)
                    .collect();
                if !cites.is_empty() {
                    let claim = match claim_before(&text[since..offset + at]) {
                        fresh if fresh.is_empty() => last.clone(),
                        fresh => fresh,
                    };
                    last.clone_from(&claim);
                    found.push(Mark {
                        start: offset + at,
                        end: offset + close + 1,
                        cites,
                        claim,
                    });
                    since = offset + close + 1;
                }
                from = close + 1;
            }
        }
        offset += line.len();
    }
    found
}

fn find_open(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    ["[cite:", "[cite :"]
        .iter()
        .filter_map(|open| lower.find(open))
        .min()
}

fn parse_cite(part: &str) -> Option<(String, Option<At>)> {
    let part = part.trim();
    if part.is_empty() {
        return None;
    }
    if let Some((name, place)) = part.rsplit_once(',')
        && let Some(at) = place_of(place)
        && !name.trim().is_empty()
    {
        return Some((name.trim().to_owned(), Some(at)));
    }
    Some((part.to_owned(), None))
}

fn place_of(text: &str) -> Option<At> {
    let text = text.trim();
    let lower = text.to_lowercase();
    let first = |rest: &str| -> Option<String> {
        let word = rest
            .trim()
            .split(|c: char| c.is_whitespace() || c == '-' || c == '–' || c == ',')
            .next()?
            .trim_end_matches('.');
        (!word.is_empty()).then(|| word.to_owned())
    };
    for printed in ["pp.", "p.", "стр.", "с."] {
        if let Some(rest) = lower.strip_prefix(printed) {
            return first(rest).map(At::Printed);
        }
    }
    for place in ["page", "страница", "slide", "слайд", "sheet", "лист"] {
        if let Some(rest) = lower.strip_prefix(place) {
            return first(rest)?.parse().ok().map(At::Place);
        }
    }
    None
}

/// What a citation stands at the end of: its sentence, with the ones before
/// it back to the last citation when it says too little to find on a page,
/// as "These are Equations 3.5 and 3.6." after the equations themselves.
fn claim_before(before: &str) -> String {
    let plain = without_links(before);
    let trimmed = plain
        .trim_end()
        .trim_end_matches(['.', '!', '?', ':', ';', ','])
        .trim_end();
    let mut end = trimmed.len();
    let mut claim = String::new();
    for _ in 0..CLAIM_SENTENCES {
        let head = &trimmed[..end];
        let start = [". ", "! ", "? ", "\n"]
            .iter()
            .filter_map(|mark| head.rfind(mark).map(|at| at + mark.len()))
            .max()
            .unwrap_or(0);
        let sentence = head[start..]
            .trim()
            .trim_start_matches(['-', '*', '#', '>'])
            .trim();
        if sentence.chars().any(char::is_alphabetic) {
            claim = if claim.is_empty() {
                sentence.to_owned()
            } else {
                format!("{sentence} {claim}")
            };
        }
        if start == 0 || stems(&claim).len() >= CLAIM_WORDS {
            break;
        }
        end = start.saturating_sub(1);
        while end > 0 && !trimmed.is_char_boundary(end) {
            end -= 1;
        }
    }
    claim
}

/// `[label](target)` as `label`, and a numbered citation as nothing.
fn without_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(mid) = rest[open..].find("](").map(|m| open + m) else {
            break;
        };
        let Some(close) = rest[mid..].find(')').map(|c| mid + c) else {
            break;
        };
        out.push_str(&rest[..open]);
        let label = &rest[open + 1..mid];
        if !label.bytes().all(|b| b.is_ascii_digit()) {
            out.push_str(label);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// For each source, the sentences of the reply that cite it, joined; empty
/// for one it never cites. Call it once the citations are links.
pub fn claims(text: &str, sources: &[Source]) -> Vec<String> {
    let mut out = vec![String::new(); sources.len()];
    let mut fenced = false;
    let mut offset = 0;
    let mut since = 0;
    let mut last = String::new();
    for line in text.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            since = offset;
            continue;
        }
        for (start, close, k) in crate::reply_text::cited(line, sources) {
            // Citations side by side share the sentence before the first.
            let claim = match claim_before(&text[since..at + start]) {
                fresh if fresh.is_empty() => last.clone(),
                fresh => fresh,
            };
            since = at + close + 3 + sources[k].url.len();
            last.clone_from(&claim);
            if !claim.is_empty() && !out[k].contains(&claim) {
                if !out[k].is_empty() {
                    out[k].push(' ');
                }
                out[k].push_str(&claim);
            }
        }
    }
    out
}

/// The sentence of `passage`, or two in a row, that shares the most words
/// with `claim`, word for word as the passage has it. `None` when no sentence
/// shares enough to be the one meant.
pub fn best(passage: &str, claim: &str) -> Option<String> {
    scored(passage, claim).map(|(_, quote)| quote)
}

/// [`best`], with how many of the claim's words it holds.
pub fn scored(passage: &str, claim: &str) -> Option<(usize, String)> {
    let wanted = stems(claim);
    if wanted.is_empty() {
        return None;
    }
    let sentences = sentences(passage);
    // "Equation 3.30" names one line of a book, whose words may be fewer than
    // those of a sentence that only shares the topic.
    let numbered = numbers(claim);
    let hits = |text: &str| {
        let have = stems(text);
        let words = wanted
            .iter()
            .filter(|w| {
                have.iter()
                    .any(|h| h.starts_with(w.as_str()) || w.starts_with(h.as_str()))
            })
            .count();
        let named = numbers(text)
            .iter()
            .filter(|n| numbered.contains(n))
            .count();
        words + named * wanted.len()
    };
    let scored: Vec<usize> = sentences.iter().map(|s| hits(s)).collect();
    let mut best: Option<(usize, String)> = None;
    for (i, sentence) in sentences.iter().enumerate() {
        let mut candidates = vec![((*sentence).to_owned(), scored[i])];
        if let Some(next) = sentences.get(i + 1) {
            let pair = format!("{sentence} {next}");
            let together = hits(&pair);
            if together > scored[i].max(scored[i + 1]) {
                candidates.push((pair, together));
            }
        }
        for (text, score) in candidates {
            if text.chars().count() > MAX_QUOTE_CHARS && score <= best.as_ref().map_or(0, |b| b.0) {
                continue;
            }
            if best.as_ref().is_none_or(|(have, _)| score > *have) {
                best = Some((score, text));
            }
        }
    }
    let need = if wanted.len() <= 2 { 1 } else { 2 };
    let (score, text) = best?;
    if score < need {
        return None;
    }
    Some((score, cut(&text)))
}

/// Numbers with a point inside, as equations, theorems and sections are
/// numbered, and decimals. A Bulgarian reply writes 0,25 or `0{,}25` where the
/// book has 0.25.
fn numbers(text: &str) -> Vec<String> {
    let text = text.replace("{,}", ".");
    let chars: Vec<char> = text.chars().collect();
    let text: String = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let digit = |at: Option<usize>| {
                at.and_then(|at| chars.get(at))
                    .is_some_and(char::is_ascii_digit)
            };
            if c == ',' && digit(i.checked_sub(1)) && digit(Some(i + 1)) {
                '.'
            } else {
                c
            }
        })
        .collect();
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .map(|n| n.trim_matches('.'))
        .filter(|n| n.split('.').count() > 1 && n.split('.').all(|part| !part.is_empty()))
        .map(str::to_owned)
        .collect()
}

/// The page of `passage` that `quote` stands on: the last page mark before
/// it, or the page the passage starts on.
pub fn page_of(passage: &str, start: Option<i64>, quote: &str) -> Option<i64> {
    // A quote of two sentences joins their lines with a space, and may be
    // cut by a page mark between them, so it is looked for by its start.
    let flat = passage.replace('\n', " ");
    let found = [40, 20, 10].into_iter().find_map(|n| {
        let head: String = quote.chars().take(n).collect();
        flat.find(head.as_str())
    });
    let Some(at) = found else {
        return start;
    };
    passage[..at]
        .lines()
        .rev()
        .find_map(crate::projects::page_marker)
        .or(start)
}

/// [`best`] for a citation of page `linked` of a passage that also holds text
/// of other pages, as the repeat of the page before or a run onto the next:
/// the quote and the page it stands on. The quote is from the linked page
/// unless another page bears out the claim by [`MOVE_MARGIN`] more.
pub fn placed(passage: &str, linked: i64, claim: &str) -> Option<(String, i64)> {
    let mut pages: Vec<(i64, String)> = Vec::new();
    let mut at = linked;
    for line in passage.lines() {
        at = crate::projects::page_marker(line).unwrap_or(at);
        match pages.iter_mut().find(|(n, _)| *n == at) {
            Some((_, text)) => {
                text.push('\n');
                text.push_str(line);
            }
            None => pages.push((at, line.to_owned())),
        }
    }
    let mut own = None;
    let mut other: Option<(usize, String, i64)> = None;
    for (page, text) in &pages {
        let Some((score, quote)) = scored(text, claim) else {
            continue;
        };
        if *page == linked {
            own = Some((score, quote, *page));
        } else if other.as_ref().is_none_or(|(have, ..)| score > *have) {
            other = Some((score, quote, *page));
        }
    }
    let (_, quote, page) = match (own, other) {
        (Some(own), Some(other)) if other.0 < own.0 + MOVE_MARGIN => own,
        (own, other) => other.or(own)?,
    };
    Some((quote, page))
}

fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_QUOTE_CHARS {
        return text.to_owned();
    }
    let end = text
        .char_indices()
        .nth(MAX_QUOTE_CHARS)
        .map_or(text.len(), |(i, _)| i);
    let at = text[..end].rfind(' ').unwrap_or(end);
    text[..at].to_owned()
}

/// A passage's sentences, its page marks and continuation lines left out.
fn sentences(passage: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in passage.lines() {
        let line = line.trim();
        if line.is_empty()
            || line == "[continues]"
            || (line.starts_with('[') && line.ends_with(']') && line.len() < 40)
        {
            continue;
        }
        let line = line.trim_start_matches('#').trim();
        let mut start = 0;
        let bytes = line.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if matches!(b, b'.' | b'!' | b'?') && bytes.get(i + 1) == Some(&b' ') {
                let piece = line[start..=i].trim();
                // "Fig. 2" and "p. 35" end no sentence.
                if piece.chars().filter(|c| c.is_alphabetic()).count() > 3
                    && !piece.ends_with(" p.")
                    && !piece.ends_with(" Fig.")
                {
                    out.push(piece);
                    start = i + 1;
                }
            }
        }
        let rest = line[start..].trim();
        if !rest.is_empty() {
            out.push(rest);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_names_its_file_and_page() {
        let text = "Водата кипи при 100 °C [cite: Физика 7.pdf, p. 35]. Слайдът казва друго [cite: Лекция.pptx, slide 4; Бележки.docx].\n";
        let found = marks(text);
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0].cites,
            vec![("Физика 7.pdf".to_owned(), Some(At::Printed("35".into())))]
        );
        assert_eq!(found[0].claim, "Водата кипи при 100 °C");
        assert_eq!(
            &text[found[0].start..found[0].end],
            "[cite: Физика 7.pdf, p. 35]"
        );
        assert_eq!(
            found[1].cites,
            vec![
                ("Лекция.pptx".to_owned(), Some(At::Place(4))),
                ("Бележки.docx".to_owned(), None)
            ]
        );
        assert_eq!(found[1].claim, "Слайдът казва друго");
        assert!(marks("```\n[cite: a.pdf, p. 1]\n```\n").is_empty());
    }

    #[test]
    fn the_quote_is_the_sentence_that_bears_out_the_claim() {
        let passage = "[page 55: p. 35]\n## Boiling\nWater is a liquid at room temperature. \
                       At sea level, pure water boils at 100 degrees Celsius. Salt raises \
                       the boiling point a little.";
        assert_eq!(
            best(passage, "Pure water boils at 100 degrees at sea level").as_deref(),
            Some("At sea level, pure water boils at 100 degrees Celsius.")
        );
        assert_eq!(best(passage, "Mitochondria make energy"), None);
    }

    #[test]
    fn a_numbered_equation_is_quoted_and_placed_on_its_page() {
        let passage = "[page 332: p. 324]\nThe ratio is constant.\n(3.30) dy/dx = 1/x\n\
                       [page 333: p. 325]\nA proof follows.\nThe derivative of the natural logarithm says the logarithm is natural.";
        let claim = "Equation 3.30 says the derivative of the natural logarithm is 1/x";
        let quote = best(passage, claim).unwrap();
        assert!(quote.starts_with("(3.30) dy/dx = 1/x"), "{quote}");
        assert_eq!(page_of(passage, Some(333), &quote), Some(332));
        assert_eq!(
            page_of(
                passage,
                Some(333),
                "The ratio is constant. (3.30) dy/dx = 1/x"
            ),
            Some(332),
            "two sentences on two lines"
        );
        assert_eq!(placed(passage, 333, claim), Some((quote, 332)));
    }

    #[test]
    fn a_citation_keeps_its_page_unless_another_bears_it_out_clearly_better() {
        // The page-56 passage opens with the repeat of the end of page 55.
        let passage = "§ 5.4 Comparison Tests\n[page 55]\nThe figure shows the partial sums of the \
                       harmonic series grow without a bound.\n[page 56]\nThe table lists the \
                       partial sums of the harmonic series.\nThe proof follows.";
        let own = "The table lists the partial sums of the harmonic series.".to_owned();
        let claim = "The partial sums of the harmonic series grow";
        assert_eq!(
            best(passage, claim).as_deref(),
            Some("The figure shows the partial sums of the harmonic series grow without a bound.")
        );
        assert_eq!(
            placed(passage, 56, claim),
            Some((own.clone(), 56)),
            "a word more"
        );
        assert_eq!(
            placed(passage, 56, "The partial sums of the harmonic series"),
            Some((own, 56)),
            "as many"
        );
        let clearly = "The figure shows the partial sums of the harmonic series grow without bound";
        assert_eq!(placed(passage, 56, clearly).map(|(_, page)| page), Some(55));

        // A passage of page 11 that runs onto page 12.
        let passage = "[page 11]\nA continuous function of a convergent sequence converges.\n\
                       [page 12]\nLimits of continuous functions of convergent sequences.";
        let claim = "A continuous function can be moved inside the limit of a convergent sequence";
        let ahead = best(passage, claim).unwrap();
        assert_eq!(page_of(passage, Some(11), &ahead), Some(12));
        assert_eq!(placed(passage, 11, claim).map(|(_, page)| page), Some(11));
    }

    #[test]
    fn a_decimal_comma_names_the_same_number_as_a_point() {
        let passage = "[page 370]\nThe relative error is 0.25/8 = 0.03125, or 3.1%.\n\
                       [page 371]\nThe relative error of the volume is about 0.06.";
        let claim = "относителна грешка $\\frac{0{,}25}{8}=0{,}03125$, около 3,1% relative error";
        assert_eq!(placed(passage, 371, claim).map(|(_, page)| page), Some(370));
        assert_eq!(numbers("0{,}25 и 3,1%, f(1, 2)"), ["0.25", "3.1"]);
    }

    #[test]
    fn claims_are_the_sentences_before_each_citation() {
        let sources = vec![
            Source {
                url: "u1".into(),
                ..Source::default()
            },
            Source {
                url: "u2".into(),
                ..Source::default()
            },
        ];
        let text = "Intro line. Water boils at 100 °C [1](u1). Salt raises it [2](u2) [1](u1).\n";
        let found = claims(text, &sources);
        assert_eq!(found[0], "Intro line. Water boils at 100 °C Salt raises it");
        assert_eq!(found[1], "Salt raises it");
    }
}

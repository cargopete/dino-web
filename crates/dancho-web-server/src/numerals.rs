//! Numbers written as words, in English and Bulgarian, so that a figure a
//! source spells out ("one and a half hours", "два и половина") counts as read.
//!
//! Only cardinals up to the thousands, "and a half", a few common fractions
//! and a spoken decimal point are read; anything else is left as words.

/// The values the words in `text` write, each as the figure would be written
/// in digits, without trailing zeros.
pub fn values(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|t| !t.is_empty())
        .collect();
    let numerals = cardinals(&tokens);
    let ending_at = |end: usize| numerals.iter().find(|n| n.end == end).map(|n| n.value);
    let mut found: Vec<String> = numerals.iter().map(|n| n.value.to_string()).collect();
    let push = |value: f64, found: &mut Vec<String>| {
        for written in decimals(value) {
            if !found.contains(&written) {
                found.push(written);
            }
        }
    };
    let mut i = 0;
    while i < tokens.len() {
        let before = i.checked_sub(1).and_then(ending_at);
        if let Some(len) = and_a_half(&tokens[i..]) {
            // "two hours and a half" and "два часа и половина" put a noun in between;
            // "an hour and a half" has no number at all.
            let whole = before
                .or_else(|| i.checked_sub(2).and_then(ending_at))
                .unwrap_or(1);
            push(f64::from(whole) + 0.5, &mut found);
            i += len;
            continue;
        }
        if let Some((denominator, alone)) = fraction(tokens[i]) {
            let numerator = before.or_else(|| {
                let article = i.checked_sub(1).map(|j| tokens[j]);
                (alone || matches!(article, Some("a" | "an"))).then_some(1)
            });
            if let Some(numerator) = numerator.filter(|n| *n < denominator * 10) {
                push(f64::from(numerator) / f64::from(denominator), &mut found);
            }
        }
        if matches!(tokens[i], "point" | "цяло" | "запетая") {
            let mut j = i + 1;
            if tokens.get(j) == Some(&"и") {
                j += 1;
            }
            let digits: String = if tokens[i] == "point" {
                tokens[j..]
                    .iter()
                    .map_while(|t| word(t).filter(|w| w.value < 10 && w.kind == Kind::Small))
                    .map(|w| w.value.to_string())
                    .collect()
            } else {
                numerals
                    .iter()
                    .find(|n| n.start == j)
                    .map(|n| n.value.to_string())
                    .unwrap_or_default()
            };
            if !digits.is_empty() {
                let written = format!("{}.{digits}", before.unwrap_or(0));
                let written = canonical(&written);
                if !found.contains(&written) {
                    found.push(written);
                }
            }
        }
        i += 1;
    }
    found
}

/// How many tokens "and a half" or "и половина" takes at the start of `tokens`.
fn and_a_half(tokens: &[&str]) -> Option<usize> {
    match tokens {
        ["and", "a", "half", ..] => Some(3),
        ["и", "половина" | "половин", ..] => Some(2),
        _ => None,
    }
}

/// The denominator a word names, and whether it means one part on its own:
/// "half" does, "fifth" needs a number before it, as it is also an ordinal.
fn fraction(token: &str) -> Option<(u32, bool)> {
    Some(match token {
        "half" | "половин" | "половина" => (2, true),
        "halves" => (2, false),
        "quarter" | "четвърт" => (4, true),
        "quarters" | "четвърти" => (4, false),
        "third" | "thirds" | "трета" | "трети" => (3, false),
        "fifth" | "fifths" | "пета" | "пети" => (5, false),
        "tenth" | "tenths" | "десета" | "десети" => (10, false),
        _ => return None,
    })
}

/// `value` as a figure is written: exactly when it has three places or fewer,
/// and otherwise rounded to two and to three; as a share, also times 100.
fn decimals(value: f64) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |v: f64, places: &[usize]| {
        let thousandths = v * 1000.0;
        if (thousandths - thousandths.round()).abs() < 1e-9 {
            out.push(canonical(&format!("{v:.3}")));
        } else {
            out.extend(places.iter().map(|p| canonical(&format!("{v:.p$}"))));
        }
    };
    add(value, &[2, 3]);
    if value < 1.0 {
        add(value * 100.0, &[1, 2]);
    }
    out
}

fn canonical(written: &str) -> String {
    if written.contains('.') {
        written
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        written.to_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Below twenty.
    Small,
    /// Twenty, thirty and so on.
    Tens,
    /// A whole hundred, as Bulgarian writes "двеста".
    Hundreds,
    /// Multiplies what is before it by a hundred.
    Hundred,
    /// Multiplies what is before it by a thousand.
    Thousand,
}

#[derive(Clone, Copy)]
struct Word {
    value: u32,
    kind: Kind,
}

fn word(token: &str) -> Option<Word> {
    use Kind::{Hundred, Hundreds, Small, Tens, Thousand};
    let (value, kind) = match token {
        "zero" | "нула" => (0, Small),
        "one" | "един" | "една" | "едно" => (1, Small),
        "two" | "два" | "две" | "двама" => (2, Small),
        "three" | "три" | "трима" => (3, Small),
        "four" | "четири" | "четирима" => (4, Small),
        "five" | "пет" | "петима" => (5, Small),
        "six" | "шест" | "шестима" => (6, Small),
        "seven" | "седем" => (7, Small),
        "eight" | "осем" => (8, Small),
        "nine" | "девет" => (9, Small),
        "ten" | "десет" => (10, Small),
        "eleven" | "единадесет" | "единайсет" => (11, Small),
        "twelve" | "дванадесет" | "дванайсет" => (12, Small),
        "thirteen" | "тринадесет" | "тринайсет" => (13, Small),
        "fourteen" | "четиринадесет" | "четиринайсет" => (14, Small),
        "fifteen" | "петнадесет" | "петнайсет" => (15, Small),
        "sixteen" | "шестнадесет" | "шестнайсет" => (16, Small),
        "seventeen" | "седемнадесет" | "седемнайсет" => (17, Small),
        "eighteen" | "осемнадесет" | "осемнайсет" => (18, Small),
        "nineteen" | "деветнадесет" | "деветнайсет" => (19, Small),
        "twenty" | "двадесет" | "двайсет" => (20, Tens),
        "thirty" | "тридесет" | "трийсет" => (30, Tens),
        "forty" | "четиридесет" | "четирийсет" => (40, Tens),
        "fifty" | "петдесет" => (50, Tens),
        "sixty" | "шестдесет" => (60, Tens),
        "seventy" | "седемдесет" => (70, Tens),
        "eighty" | "осемдесет" => (80, Tens),
        "ninety" | "деветдесет" => (90, Tens),
        "сто" => (100, Hundreds),
        "двеста" => (200, Hundreds),
        "триста" => (300, Hundreds),
        "четиристотин" => (400, Hundreds),
        "петстотин" => (500, Hundreds),
        "шестстотин" => (600, Hundreds),
        "седемстотин" => (700, Hundreds),
        "осемстотин" => (800, Hundreds),
        "деветстотин" => (900, Hundreds),
        "hundred" => (100, Hundred),
        "thousand" | "хиляда" | "хиляди" => (1000, Thousand),
        _ => return None,
    };
    Some(Word { value, kind })
}

/// A run of number words and the tokens it spans.
struct Numeral {
    value: u32,
    start: usize,
    end: usize,
}

/// Each run of number words, as "twenty-five" or "сто двадесет и пет". A word
/// that cannot follow the run, as "two" after "five", starts a new one.
fn cardinals(tokens: &[&str]) -> Vec<Numeral> {
    let mut found = Vec::new();
    let mut run: Option<(u32, u32, usize, usize)> = None;
    let flush = |run: &mut Option<(u32, u32, usize, usize)>, found: &mut Vec<Numeral>| {
        if let Some((thousands, current, start, end)) = run.take() {
            found.push(Numeral {
                value: thousands + current,
                start,
                end,
            });
        }
    };
    for (i, token) in tokens.iter().enumerate() {
        let Some(w) = word(token) else {
            let joins = matches!(*token, "and" | "и")
                && run.is_some()
                && tokens.get(i + 1).is_some_and(|next| word(next).is_some());
            if !joins {
                flush(&mut run, &mut found);
            }
            continue;
        };
        let fits = run.is_some_and(|(thousands, current, _, _)| {
            let below_hundred = current % 100;
            match w.kind {
                Kind::Small if w.value < 10 => {
                    below_hundred == 0 || (below_hundred >= 20 && below_hundred % 10 == 0)
                }
                Kind::Small | Kind::Tens => below_hundred == 0,
                Kind::Hundreds => current == 0,
                Kind::Hundred => current < 100,
                Kind::Thousand => thousands == 0,
            }
        });
        if !fits {
            flush(&mut run, &mut found);
        }
        let (thousands, current, start, _) = run.unwrap_or((0, 0, i, i));
        run = Some(match w.kind {
            Kind::Hundred => (thousands, current.max(1) * 100, start, i),
            Kind::Thousand => (thousands + current.max(1) * 1000, 0, start, i),
            _ => (thousands, current + w.value, start, i),
        });
    }
    flush(&mut run, &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(text: &str, figure: &str) -> bool {
        values(text).iter().any(|v| v == figure)
    }

    #[test]
    fn halves_are_read_in_both_languages() {
        assert!(has("The lecture runs one and a half hours.", "1.5"));
        assert!(has("It took an hour and a half.", "1.5"));
        assert!(has("two hours and a half", "2.5"));
        assert!(has("twenty-five and a half metres", "25.5"));
        assert!(has("Лекцията е час и половина.", "1.5"));
        assert!(has("два и половина процента", "2.5"));
        assert!(has("два часа и половина", "2.5"));
        assert!(has("половин литър", "0.5"));
        assert!(has("половин литър", "50"));
    }

    #[test]
    fn cardinals_with_tens_hundreds_and_thousands() {
        assert!(has("twenty-five", "25"));
        assert!(has("one hundred and twenty", "120"));
        assert!(has("three thousand four hundred and six", "3406"));
        assert!(has("a hundred", "100"));
        assert!(has("двадесет и пет", "25"));
        assert!(has("двеста", "200"));
        assert!(has("сто двадесет и пет", "125"));
        assert!(has("две хиляди и шестстотин", "2600"));
        assert!(has("двайсет и три", "23"));
    }

    #[test]
    fn words_that_cannot_follow_start_a_new_number() {
        assert_eq!(values("five two"), ["5", "2"]);
        assert_eq!(values("one and two"), ["1", "2"]);
        assert_eq!(values("две и три"), ["2", "3"]);
        let long = "nine hundred thousand ".repeat(5000);
        assert!(
            values(&long)
                .iter()
                .all(|v| v.parse::<u32>().unwrap() < 1_000_000)
        );
    }

    #[test]
    fn common_fractions_and_spoken_decimals() {
        assert!(has("three quarters of the class", "0.75"));
        assert!(has("three quarters of the class", "75"));
        assert!(has("a quarter", "0.25"));
        assert!(has("two thirds", "0.67"));
        assert!(has("two thirds", "66.67"));
        assert!(has("a third", "33.3"));
        assert!(has("две пети", "0.4"));
        assert!(has("three tenths", "0.3"));
        assert!(has("two point five", "2.5"));
        assert!(has("point seven five", "0.75"));
        assert!(has("две цяло и пет", "2.5"));
        assert!(has("три цяло четиридесет и две", "3.42"));
        assert!(has("две запетая пет", "2.5"));
    }

    /// An ordinal is not a fraction: "the fifth week" holds no 0.2.
    #[test]
    fn ordinals_and_plain_prose_give_nothing() {
        assert!(
            values("In the fifth week of the third term the tenth lecture was moved.").is_empty()
        );
        assert!(values("на двадесет и пети").iter().all(|v| v == "20"));
        assert!(values("Петък и събота са почивни, а пазарът е до гарата.").is_empty());
    }
}

//! Whether a reply says it hands over a file, and whether anything on screen bears it out.
//! Deliberately narrow: a wrong hit costs another model turn and a false correction,
//! so a missed claim is the better mistake.

/// Where a claimed file is said to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// With this reply.
    Here,
    /// With an earlier one, or nowhere in particular.
    Earlier,
}

const BUTTON: &[&str] = &["button", "бутон*"];
const DOWNLOAD: &[&str] = &["download*", "свал*", "изтегл*"];
const HERE: &[&str] = &[
    "below",
    "beneath",
    "under",
    "underneath",
    "here",
    "под",
    "отдолу",
    "долу",
    "по-долу",
    "тук",
];
const BACK: &[&str] = &[
    "previous",
    "earlier",
    "above",
    "предишн*",
    "по-горе",
    "горе",
    "по-рано",
    "горния*",
];
const REPLY: &[&str] = &[
    "this reply",
    "this answer",
    "this message",
    "the reply",
    "the previous reply",
    "the previous answer",
    "този отговор",
    "предишния отговор",
    "горния отговор",
    "отговора",
];
/// A sentence with any of these denies, supposes or explains, and claims nothing.
const NOT_A_CLAIM: &[&str] = &[
    "how",
    "where",
    "как",
    "откъде",
    "no",
    "not",
    "never",
    "without",
    "cannot",
    "if",
    "when",
    "once",
    "unless",
    "menu",
    "page",
    "site",
    "website",
    "не",
    "няма",
    "без",
    "ако",
    "когато",
    "щом",
    "меню*",
    "страниц*",
    "сайт*",
];
const PREPOSITION: &[&str] = &[
    "to", "in", "of", "from", "on", "for", "на", "в", "във", "от", "за", "по",
];
/// Formats that name a file by themselves.
const FORMAT: &[&str] = &["pdf", "docx", "pptx", "xlsx"];
/// Everyday words too ("a new word", "an Excel formula"): a file only with a noun after.
const APP: &[&str] = &["word", "excel", "powerpoint"];
const FILE: &[&str] = &["file", "файл", "файла", "файлът", "файлове*"];
const DOCUMENT: &[&str] = &["document", "документ", "документа", "документът"];
const SAVING: &[&str] = &["sav*", "export*", "запаз*", "запиш*", "експорт*"];
/// What makes "Word", "Excel" or "PDF" the format of a file.
const FILE_NOUN: &[&str] = &[
    "file",
    "document",
    "doc",
    "workbook",
    "presentation",
    "файл",
    "файла",
    "файлът",
    "документ",
    "документа",
    "документът",
    "презентация",
];
/// What may follow a file without turning it into another thing ("a file parser").
const AFTER_FILE: &[&str] = &["with", "с", "със"];

fn is(word: &str, any: &[&str]) -> bool {
    any.iter().any(|w| match w.strip_suffix('*') {
        Some(stem) => word.starts_with(stem),
        None => word == *w,
    })
}

fn has(words: &[&str], any: &[&str]) -> bool {
    words.iter().any(|word| is(word, any))
}

fn phrase(words: &[&str], said: &str) -> bool {
    let said: Vec<&str> = said.split(' ').collect();
    words.windows(said.len()).any(|w| w == said)
}

fn starts(words: &[&str], said: &str) -> bool {
    let mut words = words.iter();
    said.split(' ').all(|s| words.next() == Some(&s))
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '\''))
        .map(|w| w.trim_matches(['-', '\'']))
        .filter(|w| !w.is_empty())
        .collect()
}

/// The reply's own prose in lower case: no code, quotation or quoted words.
fn prose(text: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("```") {
            fenced = !fenced;
        } else if !fenced && !line.starts_with('>') {
            let mut closing = None;
            for c in line.chars() {
                match closing {
                    Some(end) if c == end || (end == '“' && c == '”') => closing = None,
                    Some(_) => {}
                    None => match c {
                        '„' => closing = Some('“'),
                        '“' => closing = Some('”'),
                        '«' => closing = Some('»'),
                        '"' => closing = Some('"'),
                        '*' | '_' => {}
                        '’' => out.push('\''),
                        c => out.extend(c.to_lowercase()),
                    },
                }
            }
            out.push('\n');
        }
    }
    out
}

fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .flat_map(|line| line.split_inclusive(['.', '!', '?', '…']))
        .scan((), |(), part| Some(part.trim()))
        .filter(|s| !s.is_empty())
}

/// Whether no other word runs on from `word`, a slice of `sentence`.
fn ends(sentence: &str, word: &str) -> bool {
    let end = word.as_ptr() as usize - sentence.as_ptr() as usize + word.len();
    !sentence[end..]
        .trim_start()
        .starts_with(char::is_alphanumeric)
}

/// The last word of the file that `w[i]` begins to name, if it plainly names one.
fn file_at(sentence: &str, w: &[&str], i: usize, documents: bool) -> Option<usize> {
    let word = w[i];
    let noun = w.get(i + 1).is_some_and(|next| is(next, FILE_NOUN));
    let before = |n: usize| i.checked_sub(n).map_or("", |j| w[j]);
    let as_format = matches!(before(1), "as" | "като") || before(1) == "a" && before(2) == "as";
    let named = if is(word, APP) {
        noun || as_format
    } else {
        is(word, FORMAT) || is(word, FILE) || documents && is(word, DOCUMENT)
    };
    if !named {
        return None;
    }
    let last = i + usize::from(noun && (is(word, APP) || is(word, FORMAT)));
    let runs_on = !ends(sentence, w[last])
        && w.get(last + 1)
            .is_some_and(|next| !(is(next, PREPOSITION) || is(next, HERE) || is(next, AFTER_FILE)));
    (!runs_on).then_some(last)
}

/// "Here is your Word file", "ето ти файла за сваляне".
fn handed_over(sentence: &str, w: &[&str]) -> bool {
    w.iter().enumerate().any(|(i, word)| {
        let from = match *word {
            "ето" | "here's" => i + 1,
            "here" if matches!(w.get(i + 1), Some(&("is" | "are" | "it"))) => i + 2,
            _ => return false,
        };
        let skipped = w[from.min(w.len())..]
            .iter()
            .take_while(|word| matches!(**word, "it" | "a" | "an" | "your" | "го" | "ти" | "ви"))
            .count();
        let first = from + skipped;
        let yours = *word == "ето"
            || w[from..first]
                .iter()
                .any(|word| matches!(*word, "a" | "an" | "your"));
        (from..w.len().min(from + 6)).any(|j| {
            let Some(last) = file_at(sentence, w, j, false) else {
                return false;
            };
            let format = is(w[j], FORMAT) || is(w[j], APP);
            // "Here's the plan as a PDF", not "here are tips for saving as PDF".
            let as_format = format
                && (*word == "ето" || matches!(w.get(from), Some(&("it" | "the" | "your"))))
                && w[from..j].iter().any(|w| matches!(*w, "as" | "като"))
                && !w[from..j]
                    .iter()
                    .any(|w| is(w, PREPOSITION) || is(w, SAVING));
            let rest = &w[last + 1..];
            let download = ["за сваляне", "за изтегляне", "for download", "to download"]
                .iter()
                .any(|said| starts(rest, said))
                && (ends(sentence, w[last + 2]) || w.get(last + 3).is_some_and(|w| is(w, HERE)));
            format && yours && j == first || as_format || download
        })
    })
}

/// "The file is ready", "документът е прикачен": the whole sentence, so that "check
/// that the file is ready" and "the file is attached to the email" are not heard.
fn said_ready(sentence: &str, w: &[&str]) -> bool {
    let mut i = w
        .iter()
        .take_while(|word| matches!(**word, "done" | "готово"))
        .count();
    i += usize::from(matches!(
        w.get(i),
        Some(&("your" | "the" | "вашият" | "твоят"))
    ));
    let Some(word) = w.get(i) else {
        return false;
    };
    let noun = w.get(i + 1).is_some_and(|next| is(next, FILE_NOUN));
    let file = is(word, FILE) || is(word, FORMAT) || is(word, APP) && noun;
    if !(file || is(word, DOCUMENT)) {
        return false;
    }
    let mut rest = &w[i + 1 + usize::from(noun)..];
    if starts(rest, "за сваляне") || starts(rest, "за изтегляне") {
        rest = &rest[2..];
    }
    let attached: &[&str] = &[
        "is attached",
        "is now attached",
        "е прикачен",
        "е прикачена",
        "е приложен",
    ];
    let ready: &[&str] = if file {
        &["is ready", "is now ready", "е готов", "е готова"]
    } else {
        &[]
    };
    attached.iter().chain(ready).any(|said| {
        starts(rest, said)
            && rest[said.split(' ').count()..].iter().all(|word| {
                is(word, HERE)
                    || is(word, DOWNLOAD)
                    || matches!(
                        *word,
                        "for" | "to" | "за" | "now" | "this" | "reply" | "този" | "отговор"
                    )
            })
    }) && !sentence.ends_with(':')
}

/// A download button said to be with a reply, not "under the video".
fn button(sentence: &str, w: &[&str]) -> bool {
    has(w, BUTTON)
        && has(w, DOWNLOAD)
        && w.iter().enumerate().any(|(i, word)| {
            let rest = &w[i + 1..];
            (is(word, HERE) || is(word, BACK))
                && (ends(sentence, word)
                    || starts(rest, "to download")
                    || REPLY.iter().any(|said| starts(rest, said))
                    || names_reply(rest))
        })
}

/// "my previous answer", "моя предишен отговор": up to three small words, then a reply noun.
fn names_reply(rest: &[&str]) -> bool {
    const SMALL: &[&str] = &[
        "the",
        "my",
        "this",
        "that",
        "our",
        "previous",
        "last",
        "earlier",
        "above",
        "latest",
        "моя",
        "моят",
        "ми",
        "този",
        "предишния",
        "предишният",
        "последния",
        "горния",
        "по-горния",
    ];
    const NOUN: &[&str] = &[
        "answer",
        "reply",
        "message",
        "response",
        "отговор*",
        "съобщение*",
    ];
    let skipped = rest
        .iter()
        .take(3)
        .take_while(|w| SMALL.contains(w))
        .count();
    skipped > 0 && rest.get(skipped).is_some_and(|w| is(w, NOUN))
}

/// One of `verbs` said of a file: the thing comes soon after, with no preposition between,
/// so "I made changes to the file" is not "I made a file".
fn made(sentence: &str, w: &[&str], verbs: &[&str], documents: bool) -> bool {
    verbs.iter().any(|verb| {
        let verb: Vec<&str> = verb.split(' ').collect();
        w.windows(verb.len()).enumerate().any(|(i, said)| {
            said == verb.as_slice()
                && (i + verb.len()..w.len())
                    .take(5)
                    .take_while(|j| !is(w[*j], PREPOSITION))
                    .any(|j| file_at(sentence, w, j, documents).is_some())
        })
    })
}

fn sentence_claim(sentence: &str, drafting: bool) -> Option<Claim> {
    if sentence.ends_with('?') || sentence.contains("http") || sentence.contains("n't") {
        return None;
    }
    let w = words(sentence);
    if has(&w, NOT_A_CLAIM) || phrase(&w, "save as") || phrase(&w, "запази като") {
        return None;
    }
    let back = has(&w, BACK);
    let here = !back && (has(&w, HERE) || phrase(&w, "this reply") || phrase(&w, "този отговор"));
    let place = |otherwise: Claim| {
        Some(match (back, here) {
            (true, _) => Claim::Earlier,
            (_, true) => Claim::Here,
            _ => otherwise,
        })
    };
    if button(sentence, &w) {
        return place(Claim::Here);
    }
    // A drafted letter says "I have attached" in the person's voice, not Dancho's.
    if drafting {
        return None;
    }
    if handed_over(sentence, &w) || made(sentence, &w, &["прикачвам", "прилагам"], false)
    {
        return place(Claim::Here);
    }
    let attached = made(
        sentence,
        &w,
        &[
            "прикачих",
            "приложих",
            "i attached",
            "i've attached",
            "i have attached",
        ],
        true,
    ) || made(
        sentence,
        &w,
        &[
            "създадох",
            "направих",
            "генерирах",
            "подготвих",
            "изготвих",
            "i made",
            "i created",
            "i generated",
            "i prepared",
            "i've made",
            "i've created",
            "i've generated",
            "i've prepared",
            "i have made",
            "i have created",
            "i have generated",
        ],
        false,
    );
    if attached || said_ready(sentence, &w) {
        return place(Claim::Earlier);
    }
    None
}

/// The strongest claim of a file the reply makes, if it makes one.
pub fn claim(text: &str) -> Option<Claim> {
    let text = prose(text);
    let drafting = text.lines().any(|line| {
        ["dear ", "subject:", "уважаем", "относно:"]
            .iter()
            .any(|start| line.starts_with(start))
    });
    sentences(&text)
        .filter_map(|s| sentence_claim(s, drafting))
        .reduce(|a, b| if a == Claim::Here { a } else { b })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Docx,
}

const MAKE_EN: &str = "make create generate produce prepare";
const MAKE_BG: &str = "направи направиш направите направете създай създайте създадеш генерирай \
                       генерирайте изготви изготвиш изготвите";
const POLITE: &str = "please now then so ok okay also just and can could will would you сега моля \
                      те хайде може можеш можете би ли да ми искам а и още";
const AND: &str = "and и";
const ASKING: &str = "how why if i when did does как защо ако когато";
const NOT: &str = "not don don't dont never cannot can't won't не";
const OBJECTS: [&str; 2] = [
    "me us it this that them ми ни го я ги това",
    "into a an one new ms един една нов",
];
const MADE_FILE: &str = "file document version copy файл документ";
const TAIL: &str = "of from with for about on in out containing listing and please now too на от с \
                    със за по и моля";
const AS_EN: &str = "as in into to";
const AS_BG: &str = "като в във на формат";

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|item| item == word)
}

/// What parts a word from the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Break {
    None,
    Comma,
    Clause,
}

fn asked_words(text: &str) -> Vec<(&str, Break)> {
    let part_of_word = |c: char| c.is_alphanumeric() || c == '-' || c == '\'';
    let mut found = Vec::new();
    let mut brk = Break::Clause;
    let mut start = None;
    let mut before = None;
    let mut chars = text.char_indices().chain([(text.len(), ' ')]).peekable();
    while let Some((at, c)) = chars.next() {
        if part_of_word(c) {
            start.get_or_insert(at);
        } else {
            if let Some(from) = start.take() {
                let word = text[from..at].trim_matches(['-', '\'']);
                if !word.is_empty() {
                    found.push((word, brk));
                    brk = Break::None;
                }
            }
            match c {
                ',' => brk = brk.max(Break::Comma),
                '.' => {
                    // Neither the point in "2.1" nor the one in ".docx" ends a clause.
                    let after = chars.peek().map_or(' ', |&(_, c)| c);
                    let number = before.is_some_and(char::is_numeric) && after.is_numeric();
                    let extension = before.is_none_or(|c: char| c.is_whitespace() || c == '(')
                        && after.is_alphabetic();
                    if !number && !extension {
                        brk = Break::Clause;
                    }
                }
                ';' | ':' | '(' | ')' | '\n' | '!' | '?' | '…' => brk = Break::Clause,
                _ => {}
            }
        }
        before = Some(c);
    }
    found
}

/// The word `n` places on, if it is in the same clause as the one at `i`.
fn ahead<'a>(w: &[(&'a str, Break)], i: usize, n: usize) -> Option<&'a str> {
    let next = w.get(i + 1..=i + n)?;
    next.iter()
        .all(|&(_, brk)| brk == Break::None)
        .then(|| w[i + n].0)
}

fn format_named(word: &str) -> Option<Format> {
    match word {
        "pdf" => Some(Format::Pdf),
        "word" | "docx" => Some(Format::Docx),
        _ => None,
    }
}

/// "as a PDF", "като Word", "pdf, please": `w[i]` is the format.
fn as_format(w: &[(&str, Break)], i: usize) -> Option<Format> {
    let format = format_named(w[i].0)?;
    let before = |n: usize| match i.checked_sub(n) {
        Some(j) if w[j + 1..=i].iter().all(|&(_, brk)| brk == Break::None) => w[j].0,
        _ => "",
    };
    let mut n = 1;
    if format == Format::Docx && before(n) == "ms" {
        n += 1;
    }
    if matches!(before(n), "a" | "an") {
        n += 1;
    }
    let preposed = listed(AS_EN, before(n)) || n == 1 && listed(AS_BG, before(n));
    let please = format == Format::Pdf
        && w.get(i + 1)
            .is_some_and(|&(next, brk)| brk < Break::Clause && matches!(next, "please" | "моля"));
    let problem = ahead(w, i, 1).is_some_and(|next| next.starts_with("problem"));
    ((preposed || please) && !problem).then_some(format)
}

/// The file asked for after the making verb at `w[i]`.
fn made_file(w: &[(&str, Break)], i: usize, bulgarian: bool) -> Option<Format> {
    let mut n = 1;
    for skipped in OBJECTS {
        for _ in 0..2 {
            if ahead(w, i, n).is_some_and(|word| listed(skipped, word)) {
                n += 1;
            }
        }
    }
    let noun = ahead(w, i, n)?;
    let format = format_named(noun)?;
    let file = ahead(w, i, n + 1)
        .is_some_and(|next| listed(MADE_FILE, next) || noun == "word" && next == "doc");
    // A bare "word" is an English noun ("make a word for it"); after a Bulgarian verb it is the program.
    if noun == "word" && !file && !bulgarian {
        return None;
    }
    ahead(w, i, n + 1 + usize::from(file))
        .is_none_or(|tail| listed(TAIL, tail))
        .then_some(format)
}

/// The format a message asks its answer in. `web/src/lib/asked.ts` is the same scan, and
/// `asked.cases.json` beside it holds both to one set of cases.
pub fn asked_format(question: &str) -> Option<Format> {
    let lower = question.to_lowercase().replace('’', "'");
    let w = asked_words(&lower);
    // The clause before the word in hand: "make" is a request only after polite words, or after
    // an "and" in a clause that neither asks about it nor refuses it.
    let (mut first, mut count, mut polite, mut and, mut negated) = ("", 0, 0, false, false);
    for (i, &(word, brk)) in w.iter().enumerate() {
        if brk != Break::None {
            (first, count, polite, and, negated) = (word, 0, 0, false, false);
        }
        let bulgarian = listed(MAKE_BG, word);
        if (bulgarian || listed(MAKE_EN, word))
            && (polite == count || and && !negated && !listed(ASKING, first))
            && let Some(format) = made_file(&w, i, bulgarian)
        {
            return Some(format);
        }
        if let Some(format) = as_format(&w, i) {
            return Some(format);
        }
        count += 1;
        if listed(POLITE, word) {
            polite += 1;
            and |= listed(AND, word);
        } else {
            (polite, and) = (0, false);
        }
        negated |= listed(NOT, word);
    }
    None
}

/// A reply written as a document, which the page can hand over as a file; as `isReport` does.
pub fn is_report(text: &str) -> bool {
    let head: String = text.trim_start().chars().take(400).collect();
    head.lines().any(|line| {
        line.strip_prefix("# ")
            .is_some_and(|t| !t.trim().is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_of_a_file_are_heard_in_both_languages() {
        for text in [
            "Ето плана като Word, с бутон за изтегляне отдолу",
            "Бутонът за изтегляне е отдолу.",
            "Ето ти файла за сваляне.",
            "Прикачвам Word файл с рецептата.",
            "Here is your Word file.",
            "Here's the recipe as a PDF.",
            "You can download it with the button below.",
            "**Готово!** Файлът за сваляне е готов тук.",
        ] {
            assert_eq!(claim(text), Some(Claim::Here), "{text}");
        }
        for text in [
            "Направих Word файл с рецептата.",
            "Документът е прикачен.",
            "I've attached the document.",
            "I created a PDF with the timetable.",
            "I've prepared a Word file with the recipe.",
            "I made you a Word document.",
            "I created it as Word, with the whole plan.",
            "I prepared it as Word for printing.",
            "Направих ти Word документ.",
            "Подготвих го като Word за печат.",
            "Your file is ready.",
            "Бутонът за изтегляне е под предишния отговор.",
            "The download button is under the previous reply.",
            "The report can be downloaded as Word from the button under my previous answer.",
            "Можеш да го свалиш като Word от бутона под предишния ми отговор.",
        ] {
            assert_eq!(claim(text), Some(Claim::Earlier), "{text}");
        }
    }

    #[test]
    fn other_talk_of_files_is_no_claim() {
        for text in [
            "Не съм направил файл.",
            "No file was made, so there is no download button below.",
            "Искаш ли да го направя като Word файл?",
            "Ако искате, ето как: натиснете бутона за изтегляне.",
            "To download it, click the button on the website.",
            "За да го свалиш, отвори менюто под отговора и избери „Запази като Word“.",
            "When your file is ready, print two copies.",
            "Прикаченият файл съдържа три таблици.",
            "The file you attached is a scanned invoice.",
            "Here is the file structure:\n\n```\nsrc/main.rs\n```",
            "Here is the document:\n\nLemonade is made of lemons.",
            "Dear Ms Example,\n\nI have attached the document you asked for.",
            "Преди писах „Бутон за изтегляне има отдолу“, но сгреших.",
            "> Here is your Word file.",
            "Here is a PDF from the council: https://example.org/a.pdf",
            "Ето рецептата за лимонада.",
            "Here's how to download the PDF.",
            "Ето откъде да свалите PDF файла.",
            "Here is a PDF reader that works well.",
            "Download the form from the link below:\nhttps://example.org/form",
            "Направих преглед на файла.",
            "I made some changes to the file in my head.",
            "Файлът, който е прикачен, съдържа три таблици.",
            "I've prepared five word problems for you.",
            "I made up three word puzzles.",
            "I created a short Excel formula",
            "Подготвих Excel формула",
            "I prepared a few word games for the lesson.",
            "I've made a word search below.",
            "I created two Excel formulas, one per column.",
            "I made up a new word.",
            "Направих три word задачи за теб.",
            "Създадох кратка Excel функция за сбора.",
            "Изготвих Excel макрос, който подрежда редовете.",
        ] {
            assert_eq!(claim(text), None, "{text}");
        }
    }

    #[test]
    fn ordinary_talk_of_files_words_and_readiness_is_no_claim() {
        let heard: Vec<&str> = [
            "Make sure the file is ready before printing.",
            "Check that your file is ready.",
            "Here's a word:\n\nserendipity",
            "Here is a word.",
            "I created a new word",
            "I made an Excel table below",
            "Your Excel formula is ready",
            "I've attached the Excel formula",
            "I created a file parser for you.",
            "I made sure the file is saved.",
            "I made the file smaller.",
            "Here is the file:",
            "Here is an example of a .docx",
            "Here is a PDF reader.",
            "A free PDF is available for download here.",
            "The file is ready to be edited by your colleague.",
            "The file is attached to the email from the bank.",
            "A good Word file starts with clear headings.",
            "Excel is ready for large tables.",
            "There is a download button under the video.",
            "Press the download button above the table to sort it.",
            "I've prepared an Excel formula for the total.",
            "Провери дали файлът е готов.",
            "Увери се, че файлът е готов преди печат.",
            "Ето една дума:\n\nуют",
            "Ето ти нова word.",
            "Създадох нова дума",
            "Направих Excel таблица отдолу",
            "Твоята Excel формула е готова",
            "Прикачих Excel формулата",
            "Прилагам формулата за Excel.",
            "Приложих PDF стандарта.",
            "Ето файла:",
            "Файлът е готов за редакция от колегата.",
            "Файлът е прикачен към писмото от банката.",
            "Добрият Word файл започва с ясни заглавия.",
            "Тук е готов всеки, който чака файла.",
            "Безплатен PDF е готов за изтегляне тук от общината.",
            "Бутонът за изтегляне под видеото е сив.",
            "Подготвих Excel формула за сбора.",
            "I made the file you sent shorter.",
            "I made the PDF and Word files smaller.",
            "Направих файла и папката по-подредени.",
            "Here are some tips for saving as PDF.",
            "Here's the trick: save it as a PDF.",
            "Ето два съвета за експорт като PDF.",
        ]
        .into_iter()
        .filter(|text| claim(text).is_some())
        .collect();
        assert!(heard.is_empty(), "taken as file claims: {heard:#?}");
    }

    #[test]
    fn the_shared_cases_are_read_as_the_page_reads_them() {
        let cases: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../../web/src/lib/asked.cases.json")).unwrap();
        let wrong: Vec<String> = cases
            .iter()
            .flat_map(|(format, texts)| texts.iter().map(move |text| (format, text)))
            .filter_map(|(format, text)| {
                let read = match asked_format(text) {
                    Some(Format::Pdf) => "pdf",
                    Some(Format::Docx) => "docx",
                    None => "none",
                };
                (read != format).then(|| format!("{text} => {read}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_report_opens_with_a_title() {
        assert!(is_report("# Лимонада\n\nЛимони."));
        assert!(!is_report("Лимонада\n\nЛимони."));
    }
}

//! Whether a reply says it hands over a file, and whether anything on screen bears it out.
//! Deliberately narrow: a wrong hit costs another model turn and a false correction.

/// Where a claimed file is said to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// With this reply.
    Here,
    /// With an earlier one, or nowhere in particular.
    Earlier,
}

const BUTTON: &[&str] = &["button", "link", "бутон*", "линк*"];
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
const FORMAT: &[&str] = &["word", "docx", "pdf", "pptx", "xlsx", "powerpoint", "excel"];
const FILE: &[&str] = &[
    "file",
    "docx",
    "pptx",
    "xlsx",
    "файл",
    "файла",
    "файлът",
    "файлове*",
];
const DOCUMENT: &[&str] = &[
    "document",
    "presentation",
    "spreadsheet",
    "документ*",
    "презентаци*",
];

/// What may follow "Word" or "Excel" when it names the format of the thing made.
const AS_FILE: &[&str] = &[
    "file*",
    "document*",
    "doc",
    "spreadsheet",
    "workbook",
    "sheet",
    "table",
    "template",
    "version",
    "copy",
    "with",
    "файл*",
    "документ*",
    "таблиц*",
    "шаблон",
    "версия",
    "с",
    "със",
];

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

/// "word" and "excel" are everyday words too ("five word problems", "an Excel formula"):
/// whether `w[i]`, a slice of `sentence`, names a file's format instead.
fn names_format(sentence: &str, w: &[&str], i: usize) -> bool {
    let next = w.get(i + 1).copied().unwrap_or_default();
    if is(next, AS_FILE) {
        return true;
    }
    // "I made up a new word."
    if w[..i].windows(2).any(|pair| pair == ["made", "up"]) {
        return false;
    }
    let end = w[i].as_ptr() as usize - sentence.as_ptr() as usize + w[i].len();
    let ends = !sentence[end..]
        .trim_start()
        .starts_with(char::is_alphanumeric);
    let after_as = i > 0 && matches!(w[i - 1], "as" | "като");
    ends || is(next, HERE)
        || next == "for" && w.get(i + 2) == Some(&"you")
        || after_as && is(next, PREPOSITION)
}

/// "Here is your Word file", "ето го като Word".
fn handed_over(w: &[&str]) -> bool {
    w.iter().enumerate().any(|(i, word)| {
        let from = match *word {
            "ето" | "here's" => i + 1,
            "here" if matches!(w.get(i + 1), Some(&("is" | "are" | "it"))) => i + 2,
            _ => return false,
        };
        let near = &w[from..w.len().min(from + 5)];
        let as_format = near.iter().enumerate().any(|(j, word)| {
            let before = |n: usize| j.checked_sub(n).map_or("", |k| near[k]);
            let after = near.get(j + 1).copied().unwrap_or_default();
            is(word, FORMAT)
                && (matches!(before(1), "като" | "as")
                    || matches!(before(1), "a" | "an" | "your")
                        && (before(2) == "as"
                            || matches!(after, "" | "file" | "document" | "version" | "copy")))
        });
        let download = has(w, DOWNLOAD) && (has(near, FILE) || has(near, FORMAT));
        as_format || download
    })
}

/// "The file is ready", "документът е прикачен".
fn said_ready(w: &[&str], here: bool) -> bool {
    let thing = has(w, FILE) || has(w, FORMAT);
    (thing || has(w, DOCUMENT))
        && [
            "is attached",
            "is now attached",
            "attached below",
            "attached here",
            "е прикачен",
            "е прикачена",
            "прикачен е",
            "прикачена е",
            "е приложен",
            "приложен е",
        ]
        .iter()
        .any(|s| phrase(w, s))
        || thing
            && ["is ready", "е готов", "е готова", "готов е", "готова е"]
                .iter()
                .any(|s| phrase(w, s))
        || thing && has(w, DOWNLOAD) && here && has(w, &["ready", "available", "готов*"])
}

/// One of `verbs` said of a file: the thing comes soon after, with no preposition between,
/// so "I made changes to the file" is not "I made a file".
fn made(w: &[&str], verbs: &[&str], things: &[&[&str]]) -> bool {
    verbs.iter().any(|verb| {
        let verb: Vec<&str> = verb.split(' ').collect();
        w.windows(verb.len()).enumerate().any(|(i, said)| {
            said == verb.as_slice()
                && w[i + verb.len()..]
                    .iter()
                    .take(5)
                    .take_while(|word| !is(word, PREPOSITION))
                    .any(|word| things.iter().any(|thing| is(word, thing)))
        })
    })
}

fn sentence_claim(sentence: &str, drafting: bool, linked: bool) -> Option<Claim> {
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
    // A reply that gives web addresses means those by "the link below".
    let button = has(&w, BUTTON) && !(linked && has(&w, &["link", "линк*"]));
    if button && has(&w, DOWNLOAD) && (here || back) {
        return place(Claim::Here);
    }
    // A drafted letter says "I have attached" in the person's voice, not Dancho's.
    if drafting {
        return None;
    }
    let format = has(&w, FORMAT);
    let file = has(&w, FILE);
    let thing = file || format;

    if handed_over(&w) {
        return place(Claim::Here);
    }

    if has(&w, &["прикачвам", "прилагам"]) && thing {
        return place(Claim::Here);
    }
    let formats: Vec<&str> = (0..w.len())
        .map(|i| match w[i] {
            "word" | "excel" if !names_format(sentence, &w, i) => "",
            word => word,
        })
        .collect();
    let attached = made(
        &w,
        &[
            "прикачих",
            "приложих",
            "i attached",
            "i've attached",
            "i have attached",
        ],
        &[FILE, FORMAT, DOCUMENT],
    ) || made(
        &formats,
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
        &[FILE, FORMAT],
    );
    if attached {
        return place(Claim::Earlier);
    }

    // "The file that is attached" is one the person sent.
    if has(&w, &["that", "which", "който", "която", "което"]) {
        return None;
    }
    if said_ready(&w, here) {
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
    let linked = text.contains("http");
    sentences(&text)
        .filter_map(|s| sentence_claim(s, drafting, linked))
        .reduce(|a, b| if a == Claim::Here { a } else { b })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Docx,
}

/// The format a message asks its answer in; mirrors `web/src/lib/asked.ts`.
pub fn asked_format(question: &str) -> Option<Format> {
    let lower = question.to_lowercase();
    let w = words(&lower);
    w.iter().enumerate().find_map(|(i, word)| {
        let format = match *word {
            "pdf" => Format::Pdf,
            "word" | "docx" => Format::Docx,
            _ => return None,
        };
        let before = |n: usize| i.checked_sub(n).map_or("", |j| w[j]);
        let preposed = match before(1) {
            "a" | "an" | "ms" => matches!(before(2), "as" | "in" | "into" | "to" | "a" | "an"),
            "as" | "in" | "into" | "to" | "като" | "във" | "в" | "на" | "формат" => {
                true
            }
            _ => false,
        };
        let please = format == Format::Pdf && matches!(w.get(i + 1), Some(&("please" | "моля")));
        let problem = w.get(i + 1).is_some_and(|next| next.starts_with("problem"));
        ((preposed || please) && !problem).then_some(format)
    })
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
            "I created an Excel spreadsheet with the costs.",
            "I made you a Word document.",
            "I've created an Excel.",
            "I created it as Word, with the whole plan.",
            "I prepared it as Word for printing.",
            "I made a Word with the timetable.",
            "Подготвих Excel таблица с разходите.",
            "Направих ти Word документ.",
            "Подготвих го като Word за печат.",
            "Създадох Excel.",
            "Изготвих Word с програмата.",
            "Your file is ready.",
            "Бутонът за изтегляне е под предишния отговор.",
            "The download button is under the previous reply.",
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
    fn the_asked_format_and_a_report_are_read_as_the_page_reads_them() {
        assert_eq!(asked_format("Напиши го като Word"), Some(Format::Docx));
        assert_eq!(asked_format("Send it as a PDF"), Some(Format::Pdf));
        assert_eq!(asked_format("pdf, please"), Some(Format::Pdf));
        assert_eq!(asked_format("Summarise this PDF"), None);
        assert_eq!(asked_format("help me in word problems"), None);
        assert!(is_report("# Лимонада\n\nЛимони."));
        assert!(!is_report("Лимонада\n\nЛимони."));
    }
}

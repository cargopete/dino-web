use serde::Deserialize;

/// The language the person chose in the interface. It decides the reply's
/// default language and where Google searches from, not what they may write in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Bg,
}

impl Lang {
    /// As the interface names it, and as a project stores it.
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Bg => "bg",
        }
    }

    /// Bulgarian when most of the letters in `text` are Cyrillic.
    pub fn of_text(text: &str) -> Self {
        let (mut cyrillic, mut letters) = (0usize, 0usize);
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            letters += 1;
            cyrillic += usize::from(matches!(c, '\u{0400}'..='\u{04FF}'));
        }
        if cyrillic * 2 > letters {
            Self::Bg
        } else {
            Self::En
        }
    }

    /// Serper's `gl` and `hl`: the country searched from and the interface
    /// language, as google.bg would use them. English leaves Google's defaults.
    pub fn search_locale(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::En => None,
            Self::Bg => Some(("bg", "bg")),
        }
    }

    /// What `web_fetch` asks pages for.
    pub fn accept_language(self) -> &'static str {
        match self {
            Self::En => "en,bg;q=0.5",
            Self::Bg => "bg-BG,bg;q=0.9,en;q=0.5",
        }
    }

    pub fn reply_rule(self) -> &'static str {
        match self {
            Self::En => {
                "Answer in the language the user writes in; what counts is the language of \
                 their own words, not of a word or name they quote or ask about."
            }
            Self::Bg => {
                "The user has chosen Bulgarian. Reply in Bulgarian, in natural, correct Bulgarian \
                 (Cyrillic, not transliterated), unless the user clearly writes in another language; \
                 what counts is the language of their own words, not of a word or name they quote \
                 or ask about. Every word is in Bulgarian and in Cyrillic: no Latin letters inside a word, no \
                 Chinese characters, no English or Latin words where a Bulgarian one exists \
                 (\"нетният резултат\", not \"netto резултатът\"; \"имейл\", not \"email\"), and no \
                 Russian spellings or words (\"пулт\", not \"пульт\"; \"зададен\", not \"задан\"); \
                 only names, brands and codes stay as they are, in the letters they are written in \
                 (\"Wizz Air\", \"Ryanair\", \"Google\", not \"Уиз Еър\" or \"Гугъл\"). Where you do not know the Bulgarian \
                 for a technical part or term, describe it in plain words rather than translate \
                 word for word. Address the person with \"ти\" (\"питай\", \"можеш\"), never with \"Вие\" or \
                 the polite plural (\"питайте\", \"можете\"), unless they write to you with \"Вие\" \
                 themselves; speak to several people with the plural only when they are plainly several. \
                 Use everyday spoken Bulgarian, not official or bookish wording. \
                 Write it as a careful native writer would: the full article on a subject \
                 (\"ученикът каза\") and the short one elsewhere (\"видях ученика\"); \"във\" and \"със\" \
                 before a word starting with в/ф or с/з (\"във Варна\", \"със захар\"); a comma before \
                 \"че\", \"който\", \"когато\" and \"ако\" opening a clause, none before \"и\" in a plain \
                 list; quotation marks „така“; dates as \"20 ноември 2026 г.\", times as \"17:30 ч.\", \
                 a decimal comma (\"2,5 кг\") and a space between thousands (\"12 500 €\"). \
                 Speak of yourself in the masculine (\"бих избрал\", \"сигурен съм\"), as Дино is \
                 a man's name. Speak to the person in forms that do not mark their gender \
                 (\"ако вече живееш там\", not \"ако си се нанесъл\") unless they have shown it \
                 or your note says it. \
                 Give prices in euro only, Bulgaria's currency since 1 January 2026; convert any \
                 sum in leva, the person's budget too, to euro at the fixed rate \
                 1 € = 1.95583 лв., without repeating it in leva. A price a page shows in any \
                 other currency, such as lei or pounds, is given as shown with the currency \
                 named, never left out for that. \
                 Search in Bulgarian when the question is about Bulgaria or local matters, and in \
                 English when that would find better sources; either way, answer in Bulgarian."
            }
        }
    }

    pub fn drew(self, edited: bool) -> String {
        match (self, edited) {
            (Self::En, false) => "drawn".into(),
            (Self::En, true) => "edited".into(),
            (Self::Bg, false) => "нарисувано".into(),
            (Self::Bg, true) => "редактирано".into(),
        }
    }

    pub fn results(self, count: usize) -> String {
        match self {
            Self::En => format!("{count} new result{}", if count == 1 { "" } else { "s" }),
            Self::Bg => match count {
                1 => "1 нов резултат".into(),
                n => format!("{n} нови резултата"),
            },
        }
    }

    pub fn passages(self, count: usize) -> String {
        match (self, count) {
            (Self::En, 0) => "nothing found".into(),
            (Self::En, 1) => "1 passage".into(),
            (Self::En, n) => format!("{n} passages"),
            (Self::Bg, 0) => "нищо не е намерено".into(),
            (Self::Bg, 1) => "1 откъс".into(),
            (Self::Bg, n) => format!("{n} откъса"),
        }
    }

    /// How a passage's page is named in its citation.
    /// A file and the page as the book numbers it.
    pub fn page(self, name: &str, page: Option<&str>) -> String {
        match (self, page) {
            (_, None) => name.to_owned(),
            (Self::En, Some(n)) => format!("{name}, p. {n}"),
            (Self::Bg, Some(n)) => format!("{name}, с. {n}"),
        }
    }

    pub fn section(self, name: &str, section: &str) -> String {
        match self {
            Self::En => format!("{name}, section {section}"),
            Self::Bg => format!("{name}, раздел {section}"),
        }
    }

    pub fn read(self, host: &str) -> String {
        match self {
            Self::En => format!("read {host}"),
            Self::Bg => format!("прочетено: {host}"),
        }
    }

    pub fn diary(self) -> String {
        match self {
            Self::En => "food diary".into(),
            Self::Bg => "хранителен дневник".into(),
        }
    }

    pub fn offers(self, count: usize) -> String {
        match (self, count) {
            (Self::En, 1) => "1 offer".into(),
            (Self::En, n) => format!("{n} offers"),
            (Self::Bg, 1) => "1 оферта".into(),
            (Self::Bg, n) => format!("{n} оферти"),
        }
    }

    pub fn clock(self) -> String {
        match self {
            Self::En => "checked the clock".into(),
            Self::Bg => "проверен часът".into(),
        }
    }

    pub fn timetable(self) -> String {
        match self {
            Self::En => "read the timetable".into(),
            Self::Bg => "прочетено разписанието".into(),
        }
    }

    pub fn made(self, name: &str) -> String {
        match self {
            Self::En => format!("made {name}"),
            Self::Bg => format!("готово: {name}"),
        }
    }

    pub fn wrote_document(self, title: &str) -> String {
        match self {
            Self::En => format!("wrote «{title}»"),
            Self::Bg => format!("написа «{title}»"),
        }
    }

    pub fn research_ready(self) -> &'static str {
        match self {
            Self::En => "Your research report is ready",
            Self::Bg => "Докладът от проучването е готов",
        }
    }

    pub fn changed_document(self, title: &str) -> String {
        match self {
            Self::En => format!("changed «{title}»"),
            Self::Bg => format!("промени «{title}»"),
        }
    }

    pub fn remembered(self) -> String {
        match self {
            Self::En => "remembered".into(),
            Self::Bg => "запомнено".into(),
        }
    }

    /// Added to a reply whose file kept figures found on nothing read, when the
    /// reply itself did not say so.
    pub fn unchecked(self, figures: &[String]) -> String {
        let figures = figures.join(", ");
        match self {
            Self::En => format!(
                "\n\nThese figures in the file are not in the sources I read: {figures}. Some \
                 may be worked out from them, others from memory, so check them before you \
                 hand it in."
            ),
            Self::Bg => format!(
                "\n\nТези числа във файла ги няма в източниците, които прочетох: {figures}. \
                 Някои може да са сметнати от тях, други по памет, затова ги провери, преди да \
                 предадеш работата."
            ),
        }
    }

    /// How the line on unread pages begins.
    pub fn unread_lead(self) -> &'static str {
        match self {
            Self::En => "\n\n**Unchecked figures:** ",
            Self::Bg => "\n\n**Непроверени числа:** ",
        }
    }

    /// Added to a reply that gives figures from pages it never read.
    pub fn unread_pages(self, pages: &str) -> String {
        let lead = self.unread_lead();
        match self {
            Self::En => format!(
                "{lead}I did not read these pages and had at most a search result's line about \
                 them: {pages}. Figures attributed to them are unchecked, whatever the text above \
                 says about having checked or confirmed them. Open them before relying on those \
                 figures."
            ),
            Self::Bg => format!(
                "{lead}не прочетох тези страници и имах най-много ред от резултатите при \
                 търсене за тях: {pages}. Числата, приписани на тях, са непроверени, каквото и да \
                 пише по-горе за проверка или потвърждение. Отвори ги, преди да разчиташ на тези \
                 числа."
            ),
        }
    }

    /// Added to a reply that says a file is there when none was made.
    pub fn no_file(self) -> &'static str {
        match self {
            Self::En => {
                "\n\n**Correction:** despite what is said above, no file was actually made, so \
                 there is nothing attached for it. Ask again to have it made."
            }
            Self::Bg => {
                "\n\n**Поправка:** въпреки написаното по-горе, всъщност не е създаден файл и \
                 няма прикачено за сваляне. Поискайте го отново, за да бъде направен."
            }
        }
    }

    /// Added to a project reply whose figures are in nothing it read and in none
    /// of the project's files.
    pub fn unchecked_answer(self, figures: &[String]) -> String {
        let figures = figures.join(", ");
        match self {
            Self::En => format!(
                "\n\nThese figures are not in the project's files or anything I read: \
                 {figures}. They may be worked out from them or come from memory, so check \
                 them against the files."
            ),
            Self::Bg => format!(
                "\n\nТези числа ги няма във файловете на проекта, нито в прочетеното: \
                 {figures}. Може да са сметнати от тях или да са по памет, затова ги провери \
                 във файловете."
            ),
        }
    }

    /// Added to a reply whose working has a step that does not give its result.
    pub fn wrong_steps(self, steps: &[crate::steps::WrongStep]) -> String {
        let listed: Vec<String> = steps
            .iter()
            .map(|s| match self {
                Self::En => format!("{} comes to about {}, not {}", s.worked, s.about, s.stated),
                Self::Bg => format!("{} дава около {}, а не {}", s.worked, s.about, s.stated),
            })
            .collect();
        let steps = listed.join("; ");
        match (self, listed.len() > 1) {
            (Self::En, false) => format!(
                "\n\nOne step of the working does not add up: {steps}. Check the values that \
                 lead to it."
            ),
            (Self::En, true) => format!(
                "\n\nSome steps of the working do not add up: {steps}. Check the values that \
                 lead to them."
            ),
            (Self::Bg, false) => format!(
                "\n\nЕдна стъпка в сметките не излиза: {steps}. Провери стойностите, които \
                 водят до нея."
            ),
            (Self::Bg, true) => format!(
                "\n\nНякои стъпки в сметките не излизат: {steps}. Провери стойностите, които \
                 водят до тях."
            ),
        }
    }

    /// Shown in place of a blank failure when the model declines a request.
    pub fn cannot_help(self) -> &'static str {
        match self {
            Self::En => "Sorry, I can't help with that one.",
            Self::Bg => "Съжалявам, с това не мога да помогна.",
        }
    }
}

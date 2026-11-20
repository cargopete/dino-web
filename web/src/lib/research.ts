// Whether a message being typed wants the Research switch on or off, guessed from its words (#310).
// \b does not see Cyrillic letters, hence the \p{L} lookarounds.

const word = (stems: string) => new RegExp(`(?<![\\p{L}\\d])(?:${stems})`, "iu");

// One of these alone is enough.
const REPORT = word(
  [
    "доклад", "курсова", "курсовата", "курсови работи", "курсов(?:ия)? проект", "дипломн", "дипломен", "реферат",
    "есе(?:та|то)?(?![\\p{L}])", "проучи", "проучване",
    "reports?(?![\\p{L}])", "research(?![\\p{L}])", "essays?(?![\\p{L}])", "thes[ie]s(?![\\p{L}])", "dissertation", "term paper",
  ].join("|"),
);
const PAGES = /\d+\s*(?:-\s*\d+\s*)?(?:страници|стр\.|pages?(?![\p{L}]))/iu;
const SECTIONS = word(
  "(?:\\d+|два|две|три|четири|пет|шест|няколко|several|two|three|four|five|six)\\s+(?:раздела|части|глави|sections|parts|chapters)",
);
// These count only in a longer ask: "сравни 2 и 3" is not research.
const TOPIC = word("проуч|сравн|проект|анализ|research|compare|comparison|analy[sz]");

const LONG = 120;
const SHORT = 60;

export function wantsResearch(text: string): boolean {
  const t = text.trim();
  if (REPORT.test(t) || PAGES.test(t) || SECTIONS.test(t)) return true;
  return t.length >= LONG && TOPIC.test(t);
}

export function quickQuestion(text: string): boolean {
  const t = text.trim();
  return t.length > 0 && t.length < SHORT && !wantsResearch(t) && !TOPIC.test(t);
}

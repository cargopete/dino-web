// The file format a message asks its answer to come in, so the reply offers that download first.
// "this PDF" or "the PDF file" names a file already sent; "as a PDF" asks for one.

// claims::asked_format on the server is the same scan; asked.cases.json holds both to one set of cases.
// One pass over the words, no backtracking: this runs on every render for every user turn.
const set = (list: string) => new Set(list.split(" "));
const MAKE_EN = set("make create generate produce prepare");
const MAKE_BG = set("направи направиш направите направете създай създайте създадеш генерирай генерирайте изготви изготвиш изготвите");
const POLITE = set("please now then so ok okay also just and can could will would you сега моля те хайде може можеш можете би ли да ми искам а и още");
const AND = set("and и");
const ASKING = set("how why if i when did does как защо ако когато");
const NOT = set("not don don't dont never cannot can't won't не");
const OBJECTS = [set("me us it this that them ми ни го я ги това"), set("into a an one new ms един една нов")];
const FILE = set("file document version copy файл документ");
const TAIL = set("of from with for about on in out containing listing and please now too на от с със за по и моля");
const AS_EN = set("as in into to");
const AS_BG = set("като в във на формат");

type Format = "pdf" | "docx";
// What parts a word from the one before it: nothing that matters, a comma, or the end of a clause.
type Word = { word: string; brk: 0 | 1 | 2 };

function words(text: string): Word[] {
  const found: Word[] = [];
  let brk: Word["brk"] = 2;
  for (const { 0: part, index } of text.matchAll(/[\p{Alphabetic}\p{N}'-]+|[,;:()\n.!?…]/gu)) {
    if (part === ",") brk = brk || 1;
    else if (part === ".") {
      // Neither the point in "2.1" nor the one in ".docx" ends a clause.
      const before = text.charAt(index - 1);
      const after = text.charAt(index + 1);
      const number = /\p{N}/u.test(before) && /\p{N}/u.test(after);
      const extension = /^[\s(]?$/.test(before) && /\p{Alphabetic}/u.test(after);
      if (!number && !extension) brk = 2;
    } else if (/^[;:()\n!?…]$/.test(part)) brk = 2;
    else {
      let from = 0;
      let to = part.length;
      while (from < to && "-'".includes(part[from])) from++;
      while (to > from && "-'".includes(part[to - 1])) to--;
      if (from === to) continue;
      found.push({ word: part.slice(from, to), brk });
      brk = 0;
    }
  }
  return found;
}

/** The word `n` places on, if it is in the same clause as the one at `i`. */
function ahead(w: Word[], i: number, n: number): string | undefined {
  for (let j = i + 1; j <= i + n; j++) if (w[j]?.brk !== 0) return undefined;
  return w[i + n]?.word;
}

function named(word: string): Format | null {
  if (word === "pdf") return "pdf";
  return word === "word" || word === "docx" ? "docx" : null;
}

/** "as a PDF", "като Word", "pdf, please": `w[i]` is the format. */
function asFormat(w: Word[], i: number): Format | null {
  const format = named(w[i].word);
  if (!format) return null;
  const before = (n: number) => {
    for (let j = i; j > i - n; j--) if (w[j]?.brk !== 0) return "";
    return w[i - n]?.word ?? "";
  };
  let n = 1;
  if (format === "docx" && before(n) === "ms") n++;
  const article = before(n) === "a" || before(n) === "an";
  if (article) n++;
  const preposed = AS_EN.has(before(n)) || (n === 1 && AS_BG.has(before(n)));
  const next = w[i + 1];
  const please = format === "pdf" && next !== undefined && next.brk < 2 && (next.word === "please" || next.word === "моля");
  return (preposed || please) && !ahead(w, i, 1)?.startsWith("problem") ? format : null;
}

/** The file asked for after the making verb at `w[i]`. */
function made(w: Word[], i: number, bulgarian: boolean): Format | null {
  let n = 1;
  for (const skipped of OBJECTS) for (let k = 0; k < 2 && skipped.has(ahead(w, i, n) ?? ""); k++) n++;
  const noun = ahead(w, i, n) ?? "";
  const format = named(noun);
  if (!format) return null;
  const next = ahead(w, i, n + 1) ?? "";
  const file = FILE.has(next) || (noun === "word" && next === "doc");
  // A bare "word" is an English noun ("make a word for it"); after a Bulgarian verb it is the program.
  if (noun === "word" && !file && !bulgarian) return null;
  const tail = ahead(w, i, n + (file ? 2 : 1));
  return tail === undefined || TAIL.has(tail) ? format : null;
}

export function askedFormat(text: string): Format | null {
  const w = words(text.toLowerCase().replaceAll("’", "'"));
  // The clause before the word in hand: "make" is a request only after polite words, or after an "and"
  // in a clause that neither asks about it nor refuses it.
  let first = "";
  let count = 0;
  let polite = 0;
  let and = false;
  let negated = false;
  for (let i = 0; i < w.length; i++) {
    const { word, brk } = w[i];
    if (brk) [first, count, polite, and, negated] = [word, 0, 0, false, false];
    const bulgarian = MAKE_BG.has(word);
    if ((bulgarian || MAKE_EN.has(word)) && (polite === count || (and && !negated && !ASKING.has(first)))) {
      const format = made(w, i, bulgarian);
      if (format) return format;
    }
    const format = asFormat(w, i);
    if (format) return format;
    count++;
    if (POLITE.has(word)) {
      polite++;
      and ||= AND.has(word);
    } else [polite, and] = [0, false];
    negated ||= NOT.has(word);
  }
  return null;
}

/** A reply written as a document: a # title near its start (#307). */
export const isReport = (text: string) => /^# \S/m.test(text.trimStart().slice(0, 400));

// The file format a message asks its answer to come in, so the reply offers that download first.
// "this PDF" or "the PDF file" names a file already sent; "as a PDF" asks for one.

const PDF = /\b(?:as|in|into|to)\s+(?:an?\s+)?pdf\b|(?:^|[\s(])(?:като|в|във|на|формат)\s+\.?pdf(?![\p{L}\d-])|\bpdf,?\s+(?:please|моля)(?![\p{L}])/iu;
const WORD = /\b(?:as|in|into|to)\s+(?:an?\s+)?(?:ms\s+)?(?:word|\.?docx)\b(?!\s+problems?)|(?:^|[\s(])(?:като|в|във|на|формат)\s+(?:word|\.?docx)(?![\p{L}\d-])/iu;

// "make a PDF" counts only as a request: the verb opens its clause, after nothing but polite words or an "and".
const LEAD = String.raw`(?:^|[,;:()\n]|[.!?…](?=\s))\s*(?:(?!(?:how|why|if|i|как|защо|ако)\s)(?![^,;:()\n.!?…]*(?<!\p{L})(?:not|don.t|не)(?!\p{L}))[^,;:()\n.!?…]*?\s(?:and|и)\s+)?(?:(?:please|now|then|so|ok|okay|also|just|and|can|could|will|would|you|сега|моля|те|хайде|може|можеш|можете|би|ли|да|ми|искам|а|и|още)\s+)*`;
const EN = "make|create|generate|produce|prepare";
const BG = "направи|направиш|направите|направете|създай|създайте|създадеш|генерирай|генерирайте|изготви|изготвиш|изготвите";
const OBJECT = String.raw`\s+(?:(?:me|us|it|this|that|them|ми|ни|го|я|ги|това)\s+){0,2}(?:(?:into|a|an|one|new|ms|един|една|нов)\s+){0,2}`;
const FILE = "file|document|version|copy|файл|документ";
const END = String.raw`(?=\s*(?:$|[,;:()\n.!?…])|\s+(?:of|from|with|for|about|on|in|out|containing|listing|and|please|now|too|на|от|с|със|за|по|и|моля)(?![\p{L}\d'-]))`;
const making = (verbs: string, noun: string) => new RegExp(`${LEAD}(?:${verbs})${OBJECT}(?:${noun})${END}`, "iu");
const MAKE_PDF = [making(`${EN}|${BG}`, String.raw`\.?pdf(?:\s+(?:${FILE}))?`)];
// A bare "word" is an English noun ("make a word for it"); after a Bulgarian verb it is the program.
const MAKE_WORD = [
  making(`${EN}|${BG}`, String.raw`word\s+(?:${FILE}|doc)|\.?docx(?:\s+(?:${FILE}))?`),
  making(BG, "word"),
];

const first = (text: string, patterns: RegExp[]) => Math.min(...patterns.map((p) => text.search(p)).filter((at) => at >= 0));

export function askedFormat(raw: string): "pdf" | "docx" | null {
  // LEAD backtracks quadratically over a run of blanks, so each run becomes one character first.
  const text = raw.replace(/\s+/g, (run) => (run.includes("\n") ? "\n" : " "));
  const pdf = first(text, [PDF, ...MAKE_PDF]);
  const word = first(text, [WORD, ...MAKE_WORD]);
  if (pdf === Infinity && word === Infinity) return null;
  return pdf <= word ? "pdf" : "docx";
}

/** A reply written as a document: a # title near its start (#307). */
export const isReport = (text: string) => /^# \S/m.test(text.trimStart().slice(0, 400));

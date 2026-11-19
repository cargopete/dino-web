// The file format a message asks its answer to come in, so the reply offers that download first.
// "this PDF" or "the PDF file" names a file already sent; "as a PDF" asks for one.

const PDF = /\b(?:as|in|into|to)\s+(?:an?\s+)?pdf\b|(?:^|[\s(])(?:като|в|във|на|формат)\s+\.?pdf(?![\p{L}\d-])|\bpdf,?\s+(?:please|моля)(?![\p{L}])/iu;
const WORD = /\b(?:as|in|into|to)\s+(?:an?\s+)?(?:ms\s+)?(?:word|\.?docx)\b(?!\s+problems?)|(?:^|[\s(])(?:като|в|във|на|формат)\s+(?:word|\.?docx)(?![\p{L}\d-])/iu;

export function askedFormat(text: string): "pdf" | "docx" | null {
  const pdf = text.search(PDF);
  const word = text.search(WORD);
  if (pdf < 0 && word < 0) return null;
  if (word < 0) return "pdf";
  if (pdf < 0) return "docx";
  return pdf <= word ? "pdf" : "docx";
}

/** A reply written as a document: a # title near its start (#307). */
export const isReport = (text: string) => /^# \S/m.test(text.trimStart().slice(0, 400));

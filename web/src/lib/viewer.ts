// Where a citation of a project file points, and where its quote stands in a page's text.

const API = (process.env.NEXT_PUBLIC_API_URL ?? "").replace(/\/$/, "");

export type Cited =
  | { kind: "pdf"; file: string; page: number }
  | { kind: "text"; project: string; file: string; page?: number; passage?: number };

// `/api/files/{id}#page=N` for a PDF, `/api/projects/{p}/files/{f}/text?page=N|passage=N` for the rest.
export function parseCited(url: string, base = API): Cited | null {
  if (!url.startsWith(`${base}/api/`)) return null;
  const rest = url.slice(base.length);
  const pdf = /^\/api\/files\/([\w-]+)#page=(\d+)$/.exec(rest);
  if (pdf) return { kind: "pdf", file: pdf[1], page: Number(pdf[2]) };
  const text = /^\/api\/projects\/([\w-]+)\/files\/([\w-]+)\/text\?(page|passage)=(\d+)$/.exec(rest);
  if (!text) return null;
  const n = Number(text[4]);
  return text[3] === "page" ? { kind: "text", project: text[1], file: text[2], page: n } : { kind: "text", project: text[1], file: text[2], passage: n };
}

export const fileUrl = (file: string, download = false) => `${API}/api/files/${file}${download ? "?download=1" : ""}`;

export function textUrl(c: Extract<Cited, { kind: "text" }>): string {
  const at = c.page != null ? `page=${c.page}` : `passage=${c.passage}`;
  return `${API}/api/projects/${c.project}/files/${c.file}/text?${at}`;
}

// Letters and digits only, lowercased, with where each came from in the original.
function folded(text: string): { chars: string; from: number[] } {
  let chars = "";
  const from: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const c = text[i].normalize("NFKD").replace(/[̀-ͯ]/g, "").toLowerCase();
    for (const ch of c) {
      if (/[\p{L}\p{N}]/u.test(ch)) {
        chars += ch;
        from.push(i);
      }
    }
  }
  return { chars, from };
}

// The span of `text` that holds `quote`, ignoring case, spacing, punctuation and
// hyphenation. A quote the page words a little differently is found by its
// longest run of opening or closing words that the page does hold.
export function findQuote(text: string, quote: string): [number, number] | null {
  const hay = folded(text);
  const words = quote.split(/\s+/).filter((w) => folded(w).chars);
  if (!hay.chars || !words.length) return null;
  const span = (needle: string): [number, number] | null => {
    const at = needle ? hay.chars.indexOf(needle) : -1;
    if (at < 0) return null;
    return [hay.from[at], hay.from[at + needle.length - 1] + 1];
  };
  const whole = span(folded(quote).chars);
  if (whole) return whole;
  for (let n = words.length - 1; n >= Math.min(4, words.length); n--) {
    const head = span(folded(words.slice(0, n).join(" ")).chars);
    if (head) return head;
    const tail = span(folded(words.slice(-n).join(" ")).chars);
    if (tail) return tail;
  }
  return null;
}

// Which of a page's text items a quote covers, by their joined text.
export function itemsCovering(items: string[], quote: string): number[] {
  const starts: number[] = [];
  let joined = "";
  for (const item of items) {
    starts.push(joined.length);
    joined += item + " ";
  }
  const found = findQuote(joined, quote);
  if (!found) return [];
  const [start, end] = found;
  const out: number[] = [];
  items.forEach((item, i) => {
    const from = starts[i];
    const to = from + item.length;
    if (item.trim() && to > start && from < end) out.push(i);
  });
  return out;
}

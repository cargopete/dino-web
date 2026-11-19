// A selection made in the rendered preview, found in the Markdown it came from.
// The preview marks each block with where its source starts and ends; within
// those blocks the selected words are used when they occur there just once,
// and otherwise the whole blocks are, which is what a rewrite needs anyway.

export type Range = { start: number; end: number };

function nearest(text: string, part: string, near: number, from = 0): number {
  let best = -1;
  for (let at = text.indexOf(part, from); at >= 0; at = text.indexOf(part, at + 1)) {
    if (best < 0 || Math.abs(at - near) < Math.abs(best - near)) best = at;
    if (at > near) break;
  }
  return best;
}

export function locate(markdown: string, blocks: { first: string; last: string; near: number }, picked: string): Range | null {
  const { first, last, near } = blocks;
  if (!first.trim()) return null;
  const start = nearest(markdown, first, near);
  if (start < 0) return null;
  const tail = markdown.indexOf(last, start);
  if (tail < 0) return null;
  const end = tail + last.length;
  const words = picked.trim();
  if (words) {
    const inside = markdown.slice(start, end);
    const at = inside.indexOf(words);
    if (at >= 0 && inside.indexOf(words, at + 1) < 0) return { start: start + at, end: start + at + words.length };
  }
  // Without its trailing blank lines, so the paragraphs around stay apart.
  const trimmed = markdown.slice(start, end).trimEnd().length;
  return { start, end: start + trimmed };
}

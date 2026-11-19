// What changed between two versions of a document: whole lines, and within a
// changed line the words, so a rewritten sentence shows as that sentence.

export type Piece = { kind: "same" | "added" | "removed"; text: string };

// Past this many lines on both sides the table is too big; such documents are
// compared paragraph by paragraph instead, which is still exact.
const MAX_CELLS = 4_000_000;

function lcs<T>(a: T[], b: T[]): Piece["kind"][][] {
  const n = a.length;
  const m = b.length;
  const table = new Uint32Array((n + 1) * (m + 1));
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      table[i * (m + 1) + j] = a[i] === b[j] ? table[(i + 1) * (m + 1) + j + 1] + 1 : Math.max(table[(i + 1) * (m + 1) + j], table[i * (m + 1) + j + 1]);
  const ops: Piece["kind"][][] = [[], []];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      ops[0].push("same");
      ops[1].push("same");
      i++;
      j++;
    } else if (table[(i + 1) * (m + 1) + j] >= table[i * (m + 1) + j + 1]) {
      ops[0].push("removed");
      i++;
    } else {
      ops[1].push("added");
      j++;
    }
  }
  while (i++ < n) ops[0].push("removed");
  while (j++ < m) ops[1].push("added");
  return ops;
}

// Merges two token lists by their marks into one stream, removals first.
function walk(a: string[], b: string[]): Piece[] {
  const [ma, mb] = lcs(a, b);
  const out: Piece[] = [];
  let i = 0;
  let j = 0;
  const push = (kind: Piece["kind"], text: string) => {
    const last = out.at(-1);
    if (last?.kind === kind) last.text += text;
    else out.push({ kind, text });
  };
  while (i < a.length || j < b.length) {
    if (i < a.length && ma[i] === "removed") push("removed", a[i++]);
    else if (j < b.length && mb[j] === "added") push("added", b[j++]);
    else {
      push("same", a[i]);
      i++;
      j++;
    }
  }
  return out;
}

const lines = (text: string): string[] => text.match(/[^\n]*\n|[^\n]+$/g) ?? [];
const words = (text: string): string[] => text.match(/\s+|[^\s]+/g) ?? [];

export function diff(before: string, after: string): Piece[] {
  let a = lines(before);
  let b = lines(after);
  if (a.length * b.length > MAX_CELLS) {
    a = before.split(/(?<=\n\n)/);
    b = after.split(/(?<=\n\n)/);
  }
  const out: Piece[] = [];
  const pieces = walk(a, b);
  for (let k = 0; k < pieces.length; k++) {
    const piece = pieces[k];
    const next = pieces[k + 1];
    // A line changed in place is shown word by word.
    if (piece.kind === "removed" && next?.kind === "added" && piece.text.length + next.text.length < 20_000) {
      const inline = walk(words(piece.text), words(next.text));
      // Rewritten through, word by word reads as noise: shown as old, then new.
      const kept = inline.filter((p) => p.kind === "same" && p.text.trim()).reduce((n, p) => n + p.text.length, 0);
      out.push(...(kept * 2 >= Math.max(piece.text.length, next.text.length) ? inline : [piece, next]));
      k++;
    } else out.push(piece);
  }
  return out.reduce<Piece[]>((all, p) => {
    const last = all.at(-1);
    if (last?.kind === p.kind) last.text += p.text;
    else all.push({ ...p });
    return all;
  }, []);
}

export function changed(pieces: Piece[]): { added: number; removed: number } {
  const count = (kind: Piece["kind"]) =>
    pieces.filter((p) => p.kind === kind).reduce((n, p) => n + p.text.split(/\s+/).filter(Boolean).length, 0);
  return { added: count("added"), removed: count("removed") };
}

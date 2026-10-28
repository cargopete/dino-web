// Sensitive chats: private details are masked here, in the tab, by the wasm
// built from crates/dancho-sensitive. Files are read here too, and only their
// masked text is sent; the server never has the file.
import init, { Masker } from "@/wasm/sensitive";

export type { Masker };
export type LocalText = { name: string; text: string };

export const MAX_LOCAL_BYTES = 10 * 1024 * 1024;

let loading: Promise<unknown> | null = null;

export async function newMasker(): Promise<Masker> {
  loading ??= init().catch((e) => {
    loading = null;
    throw e;
  });
  await loading;
  return new Masker();
}

export class Unreadable extends Error {}

const TEXT_EXT = new Set(["txt", "md", "json", "xml", "html", "htm", "eml", "ics", "vcf", "yaml", "yml", "log", "ini", "toml", "rtf"]);
const TABLE_EXT = new Set(["csv", "tsv"]);

const ext = (name: string) => name.toLowerCase().split(".").pop() ?? "";

/** The file's text, masked, or `Unreadable` for a kind that cannot be read here. */
export async function readLocal(file: File, masker: Masker): Promise<LocalText> {
  if (file.size > MAX_LOCAL_BYTES) throw new Unreadable(file.name);
  const kind = ext(file.name);
  const bytes = new Uint8Array(await file.arrayBuffer());
  if (TABLE_EXT.has(kind) || file.type === "text/csv") {
    return { name: file.name, text: masker.table(bytes) };
  }
  if (kind === "xlsx") {
    const sheets = await xlsxSheets(bytes);
    const text = sheets.map(([name, csv]) => `Sheet ${masker.mask(name)}: ${masker.table(new TextEncoder().encode(csv))}`).join("\n");
    return { name: file.name, text };
  }
  const plain = await plainText(kind, file.type, bytes);
  return { name: file.name, text: masker.mask(plain) };
}

async function plainText(kind: string, type: string, bytes: Uint8Array): Promise<string> {
  if (kind === "pdf" || type === "application/pdf") return pdfText(bytes);
  if (kind === "docx") return xmlText(await unzipOne(bytes, /^word\/document\.xml$/), ["p"]);
  if (kind === "odt" || kind === "ods" || kind === "odp") return xmlText(await unzipOne(bytes, /^content\.xml$/), ["p", "h"]);
  if (kind === "pptx") {
    const files = await unzip(bytes, /^ppt\/slides\/slide\d+\.xml$/);
    const ordered = Object.keys(files).sort((a, b) => slideNo(a) - slideNo(b));
    return ordered.map((name, i) => `Slide ${i + 1}\n${xmlText(files[name], ["p"])}`).join("\n\n");
  }
  if (TEXT_EXT.has(kind) || type.startsWith("text/")) return new TextDecoder().decode(bytes);
  throw new Unreadable(kind);
}

const slideNo = (name: string) => Number(name.match(/(\d+)\.xml$/)?.[1] ?? 0);

async function unzip(bytes: Uint8Array, want: RegExp): Promise<Record<string, Uint8Array>> {
  const { unzipSync } = await import("fflate");
  try {
    return unzipSync(bytes, { filter: (f) => want.test(f.name) });
  } catch {
    throw new Unreadable("zip");
  }
}

async function unzipOne(bytes: Uint8Array, want: RegExp): Promise<Uint8Array> {
  const found = Object.values(await unzip(bytes, want))[0];
  if (!found) throw new Unreadable("zip");
  return found;
}

/** The text of an Office or OpenDocument XML part, one line per paragraph. */
function xmlText(xml: Uint8Array, paragraphs: string[]): string {
  const doc = new DOMParser().parseFromString(new TextDecoder().decode(xml), "application/xml");
  const lines: string[] = [];
  const walk = (node: Element) => {
    if (paragraphs.includes(node.localName)) {
      const text = node.textContent?.trim();
      if (text) lines.push(text);
      return;
    }
    for (const child of node.children) walk(child);
  };
  walk(doc.documentElement);
  return lines.join("\n");
}

async function pdfText(bytes: Uint8Array): Promise<string> {
  const pdfjs = await import("pdfjs-dist");
  pdfjs.GlobalWorkerOptions.workerSrc ||= new URL("pdfjs-dist/build/pdf.worker.min.mjs", import.meta.url).toString();
  const task = pdfjs.getDocument({ data: bytes });
  const doc = await task.promise;
  const pages: string[] = [];
  for (let n = 1; n <= doc.numPages; n++) {
    const content = await (await doc.getPage(n)).getTextContent();
    pages.push(content.items.map((item) => ("str" in item ? item.str + (item.hasEOL ? "\n" : "") : "")).join(""));
  }
  await task.destroy();
  return pages.join("\n\n");
}

/** Every sheet of a workbook as CSV, so it goes through burrmill-ingest like any table. */
async function xlsxSheets(bytes: Uint8Array): Promise<[string, string][]> {
  const files = await unzip(bytes, /^xl\/(workbook\.xml|sharedStrings\.xml|worksheets\/sheet\d+\.xml)$/);
  const parse = (name: string) => {
    const data = files[name];
    return data ? new DOMParser().parseFromString(new TextDecoder().decode(data), "application/xml") : null;
  };
  const shared = [...(parse("xl/sharedStrings.xml")?.getElementsByTagName("si") ?? [])].map((si) => si.textContent ?? "");
  const names = [...(parse("xl/workbook.xml")?.getElementsByTagName("sheet") ?? [])].map((s) => s.getAttribute("name") ?? "");
  const sheets = Object.keys(files)
    .filter((f) => f.startsWith("xl/worksheets/"))
    .sort((a, b) => slideNo(a) - slideNo(b));
  return sheets.map((file, i) => {
    const rows: string[][] = [];
    for (const row of parse(file)?.getElementsByTagName("row") ?? []) {
      const cells: string[] = [];
      for (const c of row.getElementsByTagName("c")) {
        const col = colIndex(c.getAttribute("r") ?? "");
        const t = c.getAttribute("t");
        const v = c.getElementsByTagName("v")[0]?.textContent ?? "";
        cells[col < 0 ? cells.length : col] = t === "s" ? (shared[Number(v)] ?? "") : t === "inlineStr" ? (c.textContent ?? "") : v;
      }
      rows.push(Array.from(cells, (x) => x ?? ""));
    }
    return [names[i] || `${i + 1}`, rows.map((r) => r.map(csvCell).join(",")).join("\n")];
  });
}

function colIndex(ref: string): number {
  const letters = ref.match(/^[A-Z]+/)?.[0];
  if (!letters) return -1;
  return [...letters].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1;
}

const csvCell = (v: string) => (/[",\n\r]/.test(v) ? `"${v.replaceAll('"', '""')}"` : v);

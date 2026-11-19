import { type Dropped, suggestedName } from "./dropped.ts";

/** What a skipped new project is called until an upload or a chat names it. */
export const PLACEHOLDER_NAMES = ["New project", "Нов проект"] as const;

const MAX = 80;
const CHAT_MAX = 60;

export function isPlaceholderName(name: string): boolean {
  return (PLACEHOLDER_NAMES as readonly string[]).includes(name.trim());
}

/** The newest owned placeholder, so a second skip reopens it instead of duplicating it. */
export function ownedPlaceholder<T extends { name: string; shared_by?: string | null }>(projects: T[]): T | undefined {
  return projects.find((p) => !p.shared_by && isPlaceholderName(p.name));
}

function clean(name: string, max = MAX): string | null {
  const trimmed = name.replace(/\s+/g, " ").trim();
  if (!trimmed) return null;
  const cut = [...trimmed].slice(0, max).join("").trim();
  return cut || null;
}

/** A project name from a drop. A folder or a .zip keeps its name; otherwise the first file's. */
export function nameFromUpload(items: Dropped[]): string | null {
  const folder = suggestedName(items);
  if (folder) {
    const name = clean(folder);
    return name && !isPlaceholderName(name) ? name : null;
  }
  for (const item of items) {
    const stem = item.file.name.replace(/\.zip$/i, "").replace(/\.[^.]+$/, "");
    const name = clean(stem);
    if (name && !isPlaceholderName(name)) return name;
  }
  return null;
}

/** A short name from the first thing asked in a project that is still unnamed. */
export function nameFromChat(text: string): string | null {
  const line = text
    .split("\n")
    .map((s) => s.trim())
    .find(Boolean);
  if (!line) return null;
  const words = line.split(/\s+/).filter(Boolean);
  let name = "";
  for (const word of words) {
    const next = name ? `${name} ${word}` : word;
    if ([...next].length > CHAT_MAX) break;
    name = next;
  }
  if (!name) name = [...(words[0] ?? "")].slice(0, CHAT_MAX).join("");
  name = name.replace(/[?.!,;:…]+$/u, "").trim();
  if ([...name].length < 2 || isPlaceholderName(name)) return null;
  return name;
}

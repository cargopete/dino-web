// Files dropped or picked many at a time, each with the folder it was in kept as its tag.

export type Dropped = { file: File; tag: string };

/** The folder part of a path such as "Course/Week 3/lecture.pdf". */
export function tagOf(path: string): string {
  const parts = path.split(/[/\\]/).filter((p) => p && p !== ".");
  return parts.slice(0, -1).join("/");
}

export const isZip = (name: string) => /\.zip$/i.test(name);

/** `name`, or when the project or this batch already has it, the name with its folder added:
 * "lecture.pdf" from Week 3 becomes "lecture (Week 3).pdf". Null when there is no folder to
 * tell them apart. */
export function nameFor(name: string, tag: string, taken: Set<string>): string | null {
  if (!taken.has(name.toLowerCase())) return name;
  const leaf = tag.split("/").filter(Boolean).at(-1);
  if (!leaf) return null;
  const dot = name.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  const renamed = `${stem} (${leaf})${ext}`;
  return taken.has(renamed.toLowerCase()) ? null : renamed;
}

/** A project name from a drop: the one folder everything came from, or a lone .zip's name.
 * "Linear Algebra/Week 3/lecture.pdf" suggests "Linear Algebra". */
export function suggestedName(items: Dropped[]): string | null {
  if (items.length === 1 && isZip(items[0].file.name) && !items[0].tag) return items[0].file.name.replace(/\.zip$/i, "").trim() || null;
  const tops = new Set(items.map((i) => i.tag.split("/")[0]));
  const [top] = tops;
  return tops.size === 1 && top ? top.slice(0, 80) : null;
}

export function picked(files: FileList | File[]): Dropped[] {
  return Array.from(files).map((file) => ({ file, tag: tagOf(file.webkitRelativePath || file.name) }));
}

/** Everything in a drop, folders walked; the browser only gives folders through entries. */
export async function dropped(data: DataTransfer): Promise<Dropped[]> {
  const entries = Array.from(data.items)
    .filter((item) => item.kind === "file")
    .map((item) => item.webkitGetAsEntry?.())
    .filter((entry): entry is FileSystemEntry => !!entry);
  if (!entries.length) return picked(data.files);
  const out: Dropped[] = [];
  const walk = async (entry: FileSystemEntry): Promise<void> => {
    if (entry.name.startsWith(".")) return;
    if (entry.isFile) {
      const file = await new Promise<File>((resolve, reject) => (entry as FileSystemFileEntry).file(resolve, reject));
      out.push({ file, tag: tagOf(entry.fullPath) });
      return;
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    // A directory reader hands entries over a hundred or so at a time.
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((resolve, reject) => reader.readEntries(resolve, reject));
      if (!batch.length) break;
      for (const child of batch) await walk(child);
    }
  };
  for (const entry of entries) await walk(entry);
  return out;
}

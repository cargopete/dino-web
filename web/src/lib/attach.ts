import { isZip } from "./dropped.ts";
import { kindOf } from "./files.ts";

export type Sorted = { images: File[]; docs: File[]; project: File[]; unsupported: File[] };

/** What the composer does with each picked file. A .zip is unpacked into the project, so it
 * goes there when the chat is in one, and is unsupported anywhere else. */
export function sortPicked(files: File[], inProject: boolean): Sorted {
  const sorted: Sorted = { images: [], docs: [], project: [], unsupported: [] };
  for (const file of files) {
    if (file.type.startsWith("image/")) sorted.images.push(file);
    else if (isZip(file.name)) (inProject ? sorted.project : sorted.unsupported).push(file);
    else if (kindOf(file.type, file.name)) sorted.docs.push(file);
    else sorted.unsupported.push(file);
  }
  return sorted;
}

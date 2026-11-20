"use client";

import { useEffect } from "react";
import { api } from "@/lib/api";
import { type Dropped, isZip, nameFor } from "@/lib/dropped";
import { isPhoto, isRecording, kindOf, MAX_PROJECT_FILE_BYTES } from "@/lib/files";
import { useI18n } from "@/lib/i18n";
import { uploadProjectFile } from "@/lib/upload";

// Held by the page, not by the bar: the bar unmounts while a chat loads, and a fresh one
// would ask again about files already added.
export type DropOffer = { project: string; items: Dropped[]; done: number | null; result: { added: number; failed: number } | null };

// Long enough to read; the project's file list shows each file being read.
const RESULT_MS = 6000;

export function offerFor(project: string, items: Dropped[]): DropOffer {
  return { project, items, done: null, result: null };
}

async function add(offer: DropOffer, update: (o: DropOffer) => void) {
  const { project, items } = offer;
  update({ ...offer, done: 0 });
  let taken: Set<string>;
  try {
    taken = new Set((await api.projects.get(project)).files.map((f) => f.name.toLowerCase()));
  } catch {
    return update({ ...offer, done: items.length, result: { added: 0, failed: items.length } });
  }
  let added = 0;
  let failed = 0;
  for (const [i, { file, tag }] of items.entries()) {
    const zip = isZip(file.name);
    const name = zip ? file.name : nameFor(file.name, tag, taken);
    const fits = file.size <= MAX_PROJECT_FILE_BYTES && (zip || kindOf(file.type, file.name) || isPhoto(file) || isRecording(file));
    if (!name || !fits) {
      failed++;
    } else {
      try {
        const upload = await uploadProjectFile(file, () => {}, name);
        if (zip) {
          const unzipped = await api.projects.unzip(project, upload.id);
          added += unzipped.added.length;
          failed += unzipped.skipped.length;
        } else {
          await api.projects.addFile(project, upload.id, tag);
          taken.add(name.toLowerCase());
          added++;
        }
      } catch {
        failed++;
      }
    }
    update({ ...offer, done: i + 1 });
  }
  update({ ...offer, done: items.length, result: { added, failed } });
}

// Files dropped on a project's chat, offered to the project rather than sent once with a message.
export function ProjectDrop({ offer, onUpdate, onClose }: { offer: DropOffer; onUpdate: (o: DropOffer) => void; onClose: () => void }) {
  const { t } = useI18n();
  const { items, done, result } = offer;

  useEffect(() => {
    if (!result) return;
    const timer = window.setTimeout(onClose, RESULT_MS);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [result]);

  const button = "rounded-[6px] border border-line-hi px-3 py-1 text-sm text-ink transition hover:border-accent hover:text-accent disabled:text-faint";
  return (
    <div role="status" className="mx-auto mb-2 flex w-full max-w-3xl flex-wrap items-center gap-x-3 gap-y-2 px-4 text-sm sm:px-6">
      {result ? (
        <>
          <span className="text-ink">{t.addedToProject(result.added, result.failed)}</span>
          <button type="button" onClick={onClose} className="label text-muted hover:text-ink">
            {t.dismiss}
          </button>
        </>
      ) : done !== null ? (
        <span className="text-muted">{t.addingToProject(done, items.length)}</span>
      ) : (
        <>
          <span className="text-ink">{t.addDroppedToProject(items.map((d) => d.file.name))}</span>
          <button type="button" autoFocus onClick={() => void add(offer, onUpdate)} className={button}>
            {t.saveToProject}
          </button>
          <button type="button" onClick={onClose} className="label text-muted hover:text-ink">
            {t.cancel}
          </button>
        </>
      )}
    </div>
  );
}

"use client";

import { useState } from "react";
import { api } from "@/lib/api";
import { type Dropped, isZip, nameFor } from "@/lib/dropped";
import { isPhoto, isRecording, kindOf, MAX_PROJECT_FILE_BYTES } from "@/lib/files";
import { useI18n } from "@/lib/i18n";
import { uploadProjectFile } from "@/lib/upload";

// Files dropped on a project's chat, offered to the project rather than sent once with a message.
export function ProjectDrop({ project, items, onAdded, onClose }: { project: string; items: Dropped[]; onAdded?: () => void; onClose: () => void }) {
  const { t } = useI18n();
  const [done, setDone] = useState<number | null>(null);
  const [result, setResult] = useState<{ added: number; failed: number } | null>(null);

  const add = async () => {
    setDone(0);
    const taken = new Set((await api.projects.get(project)).files.map((f) => f.name.toLowerCase()));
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
      setDone(i + 1);
    }
    setResult({ added, failed });
    if (added) onAdded?.();
  };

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
          <span className="text-ink">{t.addDroppedToProject(items.length)}</span>
          <button type="button" autoFocus onClick={() => void add()} className={button}>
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

"use client";

import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { FilePreview as Preview } from "@/lib/types";
import { IconClose } from "./Icons";

// The text the model reads from a project file, a part at a time.
export function FilePreview({ project, file, onClose }: { project: string; file: string; onClose: () => void }) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  const [part, setPart] = useState(1);
  const [shown, setShown] = useState<Preview | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
  }, []);

  useEffect(() => {
    let live = true;
    api.projects.fileText(project, file, part).then(
      (p) => live && setShown(p),
      (e: Error) => live && setFailed(e.message),
    );
    return () => {
      live = false;
    };
  }, [project, file, part]);

  const nav = "rounded-[6px] border border-line-hi px-3 py-1 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint";
  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="preview-title"
      className="m-auto flex max-h-[85dvh] w-[calc(100%-2rem)] max-w-2xl flex-col rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <div className="flex items-center justify-between gap-3 border-b border-line px-4 py-3">
        <h2 id="preview-title" className="min-w-0 truncate text-sm font-medium">
          {shown?.name ?? ""}
        </h2>
        <button
          type="button"
          onClick={() => dialog.current?.close()}
          aria-label={t.close}
          className="-mr-1.5 grid size-8 shrink-0 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink"
        >
          <IconClose width={16} height={16} />
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3" aria-busy={!shown && !failed}>
        {failed ? (
          <p className="text-sm text-rust">{failed}</p>
        ) : (
          <pre className="font-sans text-sm leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">{shown?.text}</pre>
        )}
      </div>
      {shown && shown.parts > 1 && (
        <div className="flex items-center justify-between gap-3 border-t border-line px-4 py-2.5">
          <button type="button" disabled={shown.part <= 1} onClick={() => setPart(shown.part - 1)} className={nav}>
            {t.previous}
          </button>
          <span className="label text-faint">{t.previewPart(shown.part, shown.parts)}</span>
          <button type="button" disabled={shown.part >= shown.parts} onClick={() => setPart(shown.part + 1)} className={nav}>
            {t.next}
          </button>
        </div>
      )}
    </dialog>
  );
}

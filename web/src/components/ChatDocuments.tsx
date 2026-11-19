"use client";

import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { ChatDocument, DocumentSummary } from "@/lib/types";
import { IconPage } from "./Icons";

// The chat's documents, to open one again. Hidden while there are none.
export function ChatDocuments({ chat, open, onOpen }: { chat: string; open: string | null; onOpen: (doc: ChatDocument) => void }) {
  const { t } = useI18n();
  const [list, setList] = useState<{ chat: string; docs: DocumentSummary[] } | null>(null);
  const menu = useRef<HTMLDetailsElement>(null);

  // Read again when the chat changes and when a document closes, as it may be new or renamed.
  useEffect(() => {
    if (open) return;
    let live = true;
    api.documents.list(chat).then(
      (docs) => live && setList({ chat, docs }),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [chat, open]);

  const docs = list?.chat === chat ? list.docs : [];
  if (!docs.length) return null;
  const pick = async (id: string) => {
    if (menu.current) menu.current.open = false;
    try {
      onOpen(await api.documents.get(id));
    } catch {}
  };
  return (
    <details ref={menu} className="relative">
      <summary
        aria-label={t.documents}
        title={t.documents}
        className="grid size-9 cursor-pointer list-none place-items-center rounded-[6px] text-muted hover:text-ink [&::-webkit-details-marker]:hidden"
      >
        <IconPage />
      </summary>
      <ul className="absolute right-0 z-30 mt-1 w-72 rounded-[10px] border border-line-hi bg-elev p-1 shadow-lg">
        {docs.map((d) => (
          <li key={d.id}>
            <button type="button" onClick={() => void pick(d.id)} className="w-full truncate rounded-[6px] px-2.5 py-1.5 text-left text-sm text-ink hover:bg-inset">
              {d.title}
            </button>
          </li>
        ))}
      </ul>
    </details>
  );
}

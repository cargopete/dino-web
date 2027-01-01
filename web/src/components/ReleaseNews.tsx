"use client";

import { useState, useSyncExternalStore } from "react";
import changelog from "../../changelog/bg.json";
import { api } from "@/lib/api";
import { markSeenHere, releaseNews, seenHere } from "@/lib/changelog";
import { useI18n } from "@/lib/i18n";
import type { Me } from "@/lib/types";
import { IconClose } from "./Icons";

const VERSION = process.env.NEXT_PUBLIC_VERSION ?? "";
const never = () => () => {};
const store = () => localStorage;

// What this release brought, above the chat until the person closes it.
export function ReleaseNews({ me }: { me: Me }) {
  const { t } = useI18n();
  const here = useSyncExternalStore(never, () => seenHere(store, me.id, VERSION), () => true);
  const [closed, setClosed] = useState(false);
  const bullets = releaseNews(changelog, VERSION, me.news_seen ?? []);
  if (!bullets || here || closed) return null;

  const close = () => {
    setClosed(true);
    markSeenHere(store, me.id, VERSION);
    void api.newsSeen(VERSION).catch(() => {});
  };

  return (
    <section aria-labelledby="release-news-title" className="max-h-[40dvh] shrink-0 overflow-y-auto border-b border-line bg-elev px-3 py-2 sm:px-5">
      <div className="mx-auto flex w-full max-w-3xl items-start gap-3">
        <div className="min-w-0 flex-1 py-1">
          <h2 id="release-news-title" className="text-sm font-semibold text-ink">
            {t.whatsNew}
          </h2>
          <ul lang="bg" className="mt-1 list-disc pl-5 text-sm leading-relaxed text-muted">
            {bullets.map((b) => (
              <li key={b}>{b}</li>
            ))}
          </ul>
        </div>
        <button type="button" onClick={close} aria-label={t.close} className="grid size-9 shrink-0 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink">
          <IconClose width={16} height={16} />
        </button>
      </div>
    </section>
  );
}

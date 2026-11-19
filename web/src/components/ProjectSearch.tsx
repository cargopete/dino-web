"use client";

import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { ProjectFound } from "@/lib/types";
import { IconClose, IconPage, IconSearch } from "./Icons";
import { Marked } from "./Sidebar";

// The server refuses a search with fewer letters or digits than this.
const MIN_LETTERS = 2;
const DEBOUNCE_MS = 250;

const searchable = (query: string) => (query.match(/[\p{L}\p{N}]/gu)?.length ?? 0) >= MIN_LETTERS;

type Found = { query: string; found: ProjectFound; failed: boolean };

// Searches one project's chats and files, and only those.
export function ProjectSearch({ project, onOpenChat }: { project: string; onOpenChat: (id: string) => void }) {
  const { t, chatTitle } = useI18n();
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<Found | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const wanted = query.trim();
  const active = searchable(wanted);

  useEffect(() => {
    if (!active) return;
    const ctl = new AbortController();
    const timer = setTimeout(() => {
      api.projects.search(project, wanted, ctl.signal).then(
        (result) => {
          if (!ctl.signal.aborted) setFound({ query: wanted, found: result, failed: false });
        },
        () => {
          if (!ctl.signal.aborted) setFound({ query: wanted, found: { chats: [], files: [] }, failed: true });
        },
      );
    }, DEBOUNCE_MS);
    return () => {
      clearTimeout(timer);
      ctl.abort();
    };
  }, [project, wanted, active]);

  const pending = active && found?.query !== wanted;
  const chats = (active && found?.found.chats) || [];
  const files = (active && found?.found.files) || [];
  const status = found?.failed ? t.searchFailed : pending ? t.searchingChats : t.nothingFound;

  return (
    <section aria-label={t.searchProject}>
      <div role="search" className="relative">
        <IconSearch width={15} height={15} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-faint" />
        <input
          ref={field}
          type="search"
          value={query}
          onChange={(e) => {
            setQuery(e.currentTarget.value);
            if (!searchable(e.currentTarget.value)) setFound(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") setQuery("");
          }}
          placeholder={t.searchProject}
          aria-label={t.searchProject}
          enterKeyHint="search"
          autoComplete="off"
          className="w-full rounded-[6px] border border-line bg-inset py-1.5 pr-9 pl-8 text-base text-ink outline-none placeholder:text-faint focus:border-accent md:text-sm [&::-webkit-search-cancel-button]:appearance-none"
        />
        {query && (
          <button
            type="button"
            onClick={() => {
              setQuery("");
              setFound(null);
              field.current?.focus();
            }}
            aria-label={t.clearSearch}
            title={t.clearSearch}
            className="absolute top-1/2 right-1 grid size-7 -translate-y-1/2 place-items-center rounded-[6px] text-muted hover:text-ink"
          >
            <IconClose width={14} height={14} />
          </button>
        )}
      </div>
      {active && (
        <div className="mt-3 flex flex-col gap-4" aria-busy={pending}>
          {!chats.length && !files.length && (
            <p role="status" className={`text-sm ${found?.failed ? "text-rust" : "text-muted"}`}>
              {status}
            </p>
          )}
          {chats.length > 0 && (
            <div>
              <h3 className="label mb-1 text-faint">{t.projectChatsFound(chats.length)}</h3>
              <ul className="-mx-2.5 flex flex-col gap-0.5">
                {chats.map((h) => (
                  <li key={h.id}>
                    <button type="button" onClick={() => onOpenChat(h.id)} className="block w-full rounded-[6px] px-2.5 py-1.5 text-left hover:bg-elev">
                      <span className="block truncate text-sm text-ink">
                        {h.matched === "title" ? <Marked parts={h.snippet} /> : chatTitle(h.title)}
                      </span>
                      {h.matched === "message" && (
                        <span className="mt-0.5 line-clamp-2 text-xs leading-snug break-words text-muted">
                          <Marked parts={h.snippet} />
                        </span>
                      )}
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {files.length > 0 && (
            <div>
              <h3 className="label mb-1 text-faint">{t.projectPassagesFound(files.length)}</h3>
              <ul className="flex flex-col gap-1.5">
                {files.map((f, i) => (
                  <li key={`${f.file_id}-${i}`}>
                    <a href={f.url} target="_blank" rel="noreferrer" className="block rounded-[8px] border border-line bg-elev px-3 py-1.5 hover:border-accent">
                      <span className="flex min-w-0 items-center gap-2 text-sm text-ink">
                        <IconPage width={14} height={14} className="shrink-0 text-faint" />
                        <span className="min-w-0 truncate">{f.name}</span>
                        {f.page !== null && <span className="label shrink-0 text-faint">{t.passagePage(f.page)}</span>}
                      </span>
                      <span className="mt-0.5 line-clamp-3 text-xs leading-snug break-words text-muted">{f.snippet}</span>
                    </a>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </section>
  );
}

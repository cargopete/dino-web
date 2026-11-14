"use client";

import { useEffect, useState } from "react";
import { api } from "./api";
import type { ChatHit } from "./types";

// The server refuses a search with fewer letters or digits than this.
const MIN_LETTERS = 2;
const DEBOUNCE_MS = 250;

const searchable = (query: string) => (query.match(/[\p{L}\p{N}]/gu)?.length ?? 0) >= MIN_LETTERS;

type Found = { query: string; hits: ChatHit[]; failed: boolean };

export function useChatSearch() {
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<Found | null>(null);
  const wanted = query.trim();
  const active = searchable(wanted);

  useEffect(() => {
    if (!active) return;
    const ctl = new AbortController();
    const timer = setTimeout(() => {
      api.searchChats(wanted, ctl.signal).then(
        (hits) => {
          if (!ctl.signal.aborted) setFound({ query: wanted, hits, failed: false });
        },
        () => {
          if (!ctl.signal.aborted) setFound({ query: wanted, hits: [], failed: true });
        },
      );
    }, DEBOUNCE_MS);
    return () => {
      clearTimeout(timer);
      ctl.abort();
    };
  }, [wanted, active]);

  return {
    query,
    // The last answer stays up while the next is fetched, so the list does not blink at every letter.
    setQuery: (next: string) => {
      setQuery(next);
      if (!searchable(next)) setFound(null);
    },
    active,
    pending: active && found?.query !== wanted,
    hits: found?.hits ?? [],
    failed: !!found?.failed,
  };
}

export type ChatSearch = ReturnType<typeof useChatSearch>;

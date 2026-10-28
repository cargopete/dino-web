"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api, sendMessage } from "./api";
import { useI18n } from "./i18n";
import { applyEvent, fromMessage, settle, withInterruption, type Turn } from "./thread";
import type { ChatSummary, FileRef, ImageRef } from "./types";

type Thread = { turns: Turn[]; error?: string };
export type ListError = { kind: "load" | "start" | "rename" | "delete"; detail: string };
export type SendExtras = { model?: string; images?: ImageRef[]; files?: FileRef[] };

// The server's prefix for a chat it holds in memory only.
export const isGhost = (id: string | null) => !!id?.startsWith("ghost-");

const readHash = () => (typeof window === "undefined" ? null : window.location.hash.slice(1) || null);

function setHash(id: string | null) {
  const url = id ? `#${id}` : window.location.pathname + window.location.search;
  if (url !== window.location.hash) window.history.pushState(null, "", url);
}

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  const next = { ...record };
  delete next[key];
  return next;
}

export function useChats(onSettled?: () => void, limit = 0, onMemory?: (memory: string) => void) {
  const { lang, t } = useI18n();
  const [chats, setChats] = useState<ChatSummary[]>([]);
  const [listError, setListError] = useState<ListError | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  // Whether the next chat started is a ghost; an open chat's own id says what it is.
  const [ghostNext, setGhostNext] = useState(false);
  const active = useRef<string | null>(null);
  const [threads, setThreads] = useState<Record<string, Thread>>({});
  const [streaming, setStreaming] = useState<Record<string, true>>({});
  const controllers = useRef(new Map<string, AbortController>());

  const patchTurn = useCallback((chatId: string, key: string, fn: (t: Turn) => Turn) => {
    setThreads((all) => {
      const th = all[chatId];
      if (!th) return all;
      return { ...all, [chatId]: { ...th, turns: th.turns.map((t) => (t.key === key ? fn(t) : t)) } };
    });
  }, []);

  const touch = useCallback((id: string, patch: Partial<ChatSummary>) => {
    setChats((cs) => {
      const c = cs.find((x) => x.id === id);
      if (!c) return cs;
      const next = { ...c, ...patch };
      return patch.updated_at ? [next, ...cs.filter((x) => x.id !== id)] : cs.map((x) => (x.id === id ? next : x));
    });
  }, []);

  const load = useCallback(async (id: string) => {
    try {
      const chat = await api.getChat(id);
      const turns = withInterruption(chat.messages.map(fromMessage), !!chat.answering, `x-${id}`);
      setThreads((all) => ({ ...all, [id]: { turns } }));
    } catch (e) {
      setThreads((all) => ({ ...all, [id]: { turns: [], error: (e as Error).message } }));
    }
  }, []);

  // A ghost chat is deleted once left, and never put in the address, so back
  // and forward cannot lead to one that has gone.
  const open = useCallback((id: string | null) => {
    const left = active.current;
    if (left && left !== id && isGhost(left)) {
      controllers.current.get(left)?.abort();
      setThreads((all) => without(all, left));
      void api.deleteChat(left).catch(() => {});
    }
    active.current = id;
    setActiveId(id);
  }, []);

  const select = useCallback(
    (id: string | null, push = true) => {
      open(id);
      setGhostNext(false);
      if (push) setHash(id);
      if (id && !controllers.current.has(id)) void load(id);
    },
    [open, load],
  );

  const toggleGhost = useCallback(() => {
    const on = active.current ? isGhost(active.current) : ghostNext;
    select(null);
    setGhostNext(!on);
  }, [select, ghostNext]);

  useEffect(() => {
    const onHide = (e: PageTransitionEvent) => {
      if (!e.persisted && isGhost(active.current)) api.deleteOnExit(active.current!);
    };
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }, []);

  useEffect(() => {
    api.listChats().then(setChats, (e: Error) => setListError({ kind: "load", detail: e.message }));
    const initial = readHash();
    if (initial) queueMicrotask(() => select(initial, false));
    const onPop = () => select(readHash(), false);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [select]);

  const send = useCallback(
    async (content: string, { model, images = [], files = [] }: SendExtras = {}) => {
      let id = activeId;
      if (!id) {
        try {
          const chat = await api.createChat(ghostNext);
          id = chat.id;
          setThreads((all) => ({ ...all, [chat.id]: { turns: [] } }));
          open(chat.id);
          if (!ghostNext) {
            setChats((cs) => [chat, ...cs]);
            setHash(chat.id);
          }
        } catch (e) {
          setListError({ kind: "start", detail: (e as Error).message });
          return;
        }
      }
      const strings = t;
      const chatId = id;
      const stamp = Date.now().toString(36);
      const userKey = `u-${stamp}`;
      const replyKey = `a-${stamp}`;
      setThreads((all) => ({
        ...all,
        [chatId]: {
          turns: [
            ...(all[chatId]?.turns ?? []).filter((t) => !t.interrupted),
            { key: userKey, role: "user", parts: [{ kind: "text", text: content }], sources: [], images, files },
            { key: replyKey, role: "assistant", parts: [], sources: [], model, streaming: true },
          ],
        },
      }));

      const ctl = new AbortController();
      controllers.current.set(chatId, ctl);
      setStreaming((s) => ({ ...s, [chatId]: true }));
      try {
        const outgoing = { content, model, images: images.map((i) => i.id), files: files.map((f) => f.id) };
        for await (const ev of sendMessage(chatId, outgoing, lang, ctl.signal)) {
          if (ev.event === "user") {
            const sent = ev.data;
            patchTurn(chatId, userKey, (t) => ({ ...t, images: sent.images ?? t.images, files: sent.files ?? t.files }));
            continue;
          }
          if (ev.event === "memory") onMemory?.(ev.data.memory);
          if (ev.event === "title") touch(chatId, { title: ev.data.title });
          else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
          patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
        }
        patchTurn(chatId, replyKey, (t) => (t.streaming ? { ...settle(t), error: t.error ?? strings.connectionClosed } : t));
      } catch (e) {
        const aborted = ctl.signal.aborted;
        const limited = e instanceof ApiError && e.status === 429;
        // onSettled refreshes `me`, which takes the gate back to the consent screen.
        const consent = e instanceof ApiError && e.code === "consent_required";
        const known = e instanceof ApiError && e.code ? strings.sendErrors[e.code] : undefined;
        const gone = e instanceof ApiError && e.status === 404 && isGhost(chatId);
        patchTurn(chatId, replyKey, (t) =>
          aborted
            ? { ...settle(t), stopped: true }
            : {
                ...settle(t),
                error: gone
                  ? strings.ghostGone
                  : limited
                  ? strings.dailyLimit(limit)
                  : consent
                    ? strings.consentRequired
                    : (known ?? ((e as Error).message || strings.networkError)),
              },
        );
      } finally {
        controllers.current.delete(chatId);
        setStreaming((s) => without(s, chatId));
        onSettled?.();
      }
    },
    [activeId, ghostNext, open, patchTurn, touch, lang, t, onSettled, limit, onMemory],
  );

  const stop = useCallback(() => {
    if (activeId) controllers.current.get(activeId)?.abort();
  }, [activeId]);

  const rename = useCallback(
    async (id: string, title: string) => {
      const prev = chats.find((c) => c.id === id)?.title;
      touch(id, { title });
      try {
        const updated = await api.renameChat(id, title);
        touch(id, { title: updated.title });
      } catch (e) {
        if (prev !== undefined) touch(id, { title: prev });
        setListError({ kind: "rename", detail: (e as Error).message });
      }
    },
    [chats, touch],
  );

  const remove = useCallback(
    async (id: string) => {
      try {
        controllers.current.get(id)?.abort();
        await api.deleteChat(id);
        setChats((cs) => cs.filter((c) => c.id !== id));
        setThreads((all) => without(all, id));
        if (id === activeId) select(null);
      } catch (e) {
        setListError({ kind: "delete", detail: (e as Error).message });
      }
    },
    [activeId, select],
  );

  return {
    chats,
    listError,
    activeId,
    ghost: activeId ? isGhost(activeId) : ghostNext,
    toggleGhost,
    thread: activeId ? threads[activeId] : undefined,
    busy: !!(activeId && streaming[activeId]),
    select,
    send,
    stop,
    rename,
    remove,
    dismissError: () => setListError(null),
  };
}

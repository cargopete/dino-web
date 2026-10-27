"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { api, sendMessage } from "./api";
import { applyEvent, fromMessage, settle, type Turn } from "./thread";
import type { ChatSummary } from "./types";

type Thread = { turns: Turn[]; error?: string };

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

export function useChats() {
  const [chats, setChats] = useState<ChatSummary[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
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
      setThreads((all) => ({ ...all, [id]: { turns: chat.messages.map(fromMessage) } }));
    } catch (e) {
      setThreads((all) => ({ ...all, [id]: { turns: [], error: (e as Error).message } }));
    }
  }, []);

  const select = useCallback(
    (id: string | null, push = true) => {
      setActiveId(id);
      if (push) setHash(id);
      if (id && !controllers.current.has(id)) void load(id);
    },
    [load],
  );

  useEffect(() => {
    api.listChats().then(setChats, (e: Error) => setListError(`Could not load chats: ${e.message}`));
    const initial = readHash();
    if (initial) queueMicrotask(() => select(initial, false));
    const onPop = () => select(readHash(), false);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [select]);

  const send = useCallback(
    async (content: string) => {
      let id = activeId;
      if (!id) {
        try {
          const chat = await api.createChat();
          id = chat.id;
          setChats((cs) => [chat, ...cs]);
          setThreads((all) => ({ ...all, [chat.id]: { turns: [] } }));
          setActiveId(chat.id);
          setHash(chat.id);
        } catch (e) {
          setListError(`Could not start a chat: ${(e as Error).message}`);
          return;
        }
      }
      const chatId = id;
      const stamp = Date.now().toString(36);
      const userKey = `u-${stamp}`;
      const replyKey = `a-${stamp}`;
      setThreads((all) => ({
        ...all,
        [chatId]: {
          turns: [
            ...(all[chatId]?.turns ?? []),
            { key: userKey, role: "user", parts: [{ kind: "text", text: content }], sources: [] },
            { key: replyKey, role: "assistant", parts: [], sources: [], streaming: true },
          ],
        },
      }));

      const ctl = new AbortController();
      controllers.current.set(chatId, ctl);
      setStreaming((s) => ({ ...s, [chatId]: true }));
      try {
        for await (const ev of sendMessage(chatId, content, ctl.signal)) {
          if (ev.event === "user") continue;
          if (ev.event === "title") touch(chatId, { title: ev.data.title });
          else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
          patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
        }
        patchTurn(chatId, replyKey, (t) => (t.streaming ? { ...settle(t), error: t.error ?? "The connection closed before the reply finished." } : t));
      } catch (e) {
        const aborted = ctl.signal.aborted;
        patchTurn(chatId, replyKey, (t) =>
          aborted ? { ...settle(t), stopped: true } : { ...settle(t), error: (e as Error).message || "Network error" },
        );
      } finally {
        controllers.current.delete(chatId);
        setStreaming((s) => without(s, chatId));
      }
    },
    [activeId, patchTurn, touch],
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
        setListError(`Rename failed: ${(e as Error).message}`);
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
        setListError(`Delete failed: ${(e as Error).message}`);
      }
    },
    [activeId, select],
  );

  return {
    chats,
    listError,
    activeId,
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

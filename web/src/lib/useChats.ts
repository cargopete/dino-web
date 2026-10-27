"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api, compare as streamCompare, sendMessage } from "./api";
import { useI18n, type Strings } from "./i18n";
import { applyEvent, fromMessage, settle, type Turn } from "./thread";
import type { ChatSummary, FileRef, ImageRef, Lane } from "./types";

type Thread = { turns: Turn[]; error?: string; title?: string };
export type ListError = { kind: "load" | "start" | "rename" | "delete"; detail: string };
export type SendExtras = { model?: string; images?: ImageRef[]; files?: FileRef[] };

// A comparison has no chat id until its stream closes, so it streams into a thread under this prefix.
const LOCAL = "compare-";
const isLocal = (id: string | null) => !!id?.startsWith(LOCAL);

const readHash = () => (typeof window === "undefined" ? null : window.location.hash.slice(1) || null);

function setHash(id: string | null, replace = false) {
  const url = id ? `#${id}` : window.location.pathname + window.location.search;
  if (replace) window.history.replaceState(null, "", url);
  else if (url !== window.location.hash) window.history.pushState(null, "", url);
}

function describe(e: unknown, strings: Strings, codes: Record<string, string>, limited: string): string {
  if (!(e instanceof ApiError)) return (e as Error).message || strings.networkError;
  if (e.status === 429) return limited;
  // onSettled refreshes `me`, which takes the gate back to the consent screen.
  if (e.code === "consent_required") return strings.consentRequired;
  return (e.code ? codes[e.code] : undefined) ?? (e.message || strings.networkError);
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
  const [threads, setThreads] = useState<Record<string, Thread>>({});
  const [streaming, setStreaming] = useState<Record<string, true>>({});
  const controllers = useRef(new Map<string, AbortController>());
  const active = useRef(activeId);
  useEffect(() => {
    active.current = activeId;
  }, [activeId]);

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
    api.listChats().then(setChats, (e: Error) => setListError({ kind: "load", detail: e.message }));
    const initial = readHash();
    if (initial) queueMicrotask(() => select(initial, false));
    const onPop = () => select(readHash(), false);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [select]);

  const send = useCallback(
    async (content: string, { model, images = [], files = [] }: SendExtras = {}) => {
      let id = isLocal(activeId) ? null : activeId;
      if (!id) {
        try {
          const chat = await api.createChat();
          id = chat.id;
          setChats((cs) => [chat, ...cs]);
          setThreads((all) => ({ ...all, [chat.id]: { turns: [] } }));
          setActiveId(chat.id);
          setHash(chat.id);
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
            ...(all[chatId]?.turns ?? []),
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
        patchTurn(chatId, replyKey, (t) =>
          aborted
            ? { ...settle(t), stopped: true }
            : { ...settle(t), error: describe(e, strings, strings.sendErrors, strings.dailyLimit(limit)) },
        );
      } finally {
        controllers.current.delete(chatId);
        setStreaming((s) => without(s, chatId));
        onSettled?.();
      }
    },
    [activeId, patchTurn, touch, lang, t, onSettled, limit, onMemory],
  );

  const compare = useCallback(
    async (content: string, pair: [string, string], { images = [], files = [] }: Omit<SendExtras, "model"> = {}) => {
      const strings = t;
      const stamp = Date.now().toString(36);
      const local = `${LOCAL}${stamp}`;
      const userKey = `u-${stamp}`;
      const lanes = [`a0-${stamp}`, `a1-${stamp}`] as const;
      const user: Turn = { key: userKey, role: "user", parts: [{ kind: "text", text: content }], sources: [], images, files };
      const answer = (lane: Lane): Turn => ({ key: lanes[lane], role: "assistant", parts: [], sources: [], model: pair[lane], streaming: true });
      setThreads((all) => ({ ...all, [local]: { turns: [user, answer(0), answer(1)] } }));
      setActiveId(local);
      setHash(null);
      const eachLane = (fn: (t: Turn) => Turn) => lanes.forEach((key) => patchTurn(local, key, (t) => (t.streaming ? fn(t) : t)));

      const ctl = new AbortController();
      controllers.current.set(local, ctl);
      setStreaming((s) => ({ ...s, [local]: true }));
      let chatId: string | null = null;
      let title: string | undefined;
      let started = false;
      try {
        const outgoing = { content, images: images.map((i) => i.id), files: files.map((f) => f.id) };
        for await (const ev of streamCompare(pair, outgoing, lang, ctl.signal)) {
          started = true;
          if (ev.event === "user") {
            const sent = ev.data;
            patchTurn(local, userKey, (t) => ({ ...t, images: sent.images ?? t.images, files: sent.files ?? t.files }));
          } else if (ev.event === "title") {
            title = ev.data.title;
            setThreads((all) => (all[local] ? { ...all, [local]: { ...all[local], title } } : all));
          } else if (ev.event === "compared") {
            chatId = ev.data.chat_id;
          } else {
            if (ev.event === "memory") onMemory?.(ev.data.memory);
            const lane = (ev.data as { lane?: Lane }).lane;
            if (lane === 0 || lane === 1) patchTurn(local, lanes[lane], (t) => applyEvent(t, ev));
          }
        }
        eachLane((t) => ({ ...settle(t), error: t.error ?? strings.connectionClosed }));
      } catch (e) {
        if (ctl.signal.aborted) eachLane((t) => ({ ...settle(t), stopped: true }));
        else if (!started) {
          // Refused before the stream: one reason, not one per column.
          const error = describe(e, strings, strings.compareErrors, strings.compareLimit);
          setThreads((all) => ({ ...all, [local]: { turns: [user, { ...settle(answer(0)), key: `a-${stamp}`, model: null, error }] } }));
        } else eachLane((t) => ({ ...settle(t), error: describe(e, strings, strings.compareErrors, strings.compareLimit) }));
      } finally {
        controllers.current.delete(local);
        setStreaming((s) => without(s, local));
        const id = chatId;
        if (id) {
          setThreads((all) => ({ ...without(all, local), [id]: all[local] }));
          setChats((cs) => [{ id, title: title ?? "New chat", updated_at: new Date().toISOString() }, ...cs.filter((c) => c.id !== id)]);
          if (active.current === local) {
            setActiveId(id);
            setHash(id, true);
          }
        } else if (started) {
          // The server made the chat but the stream ended before naming it.
          api.listChats().then(setChats, () => {});
        }
        onSettled?.();
      }
    },
    [patchTurn, lang, t, onSettled, onMemory],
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
    thread: activeId ? threads[activeId] : undefined,
    busy: !!(activeId && streaming[activeId]),
    select,
    send,
    compare,
    stop,
    rename,
    remove,
    dismissError: () => setListError(null),
  };
}

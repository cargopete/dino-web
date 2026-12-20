"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api, continueReply, followReply, retryReply, sendMessage } from "./api";
import { useI18n } from "./i18n";
import { joinOrStart } from "./inflight";
import { newMasker, readLocal, Unreadable, type LocalText, type Masker } from "./sensitive";
import { applyEvent, copiedUpTo, foldIn, fromMessage, openingTurn, settle, withInterruption, type Turn } from "./thread";
import type { Agent, ChatSummary, FileRef, ImageRef, StreamEvent } from "./types";

type Thread = { turns: Turn[]; error?: string; socratic?: boolean };
export type ListError = { kind: "load" | "start" | "rename" | "delete" | "split" | "move" | "pin" | "branch"; detail: string };
// `local` are files a sensitive chat reads in the browser instead of uploading.
// A call hears the reply as it streams; `restart` means it is being followed again from the start.
export type Listener = { event: (ev: StreamEvent) => void; restart: () => void };
export type SendExtras = { model?: string; images?: ImageRef[]; files?: FileRef[]; local?: File[]; call?: boolean; listen?: Listener; research?: boolean; bgmamma?: boolean; socratic?: boolean; document?: string; plan?: string[] };
// A sensitive chat is a ghost chat whose private details are masked in the tab.
export type Mode = "kept" | "ghost" | "sensitive";

// The server's prefix for a chat it holds in memory only.
export const isGhost = (id: string | null) => !!id?.startsWith("ghost-");

// A project's page is in the address as `#project-<id>`; a chat as `#<id>`.
const PROJECT = "project-";

const readHash = () => (typeof window === "undefined" ? null : window.location.hash.slice(1) || null);

function setHash(id: string | null) {
  const url = id ? `#${id}` : window.location.pathname + window.location.search;
  if (url !== window.location.hash) window.history.pushState(null, "", url);
}

// A hidden page cannot hold a connection open on iOS, so it waits to be seen.
function whenVisible(): Promise<void> {
  if (document.visibilityState === "visible") return Promise.resolve();
  return new Promise((resolve) => {
    const on = () => {
      if (document.visibilityState !== "visible") return;
      document.removeEventListener("visibilitychange", on);
      resolve();
    };
    document.addEventListener("visibilitychange", on);
  });
}

// The installed page stays open for days on a phone, so a question asked after
// this long away would otherwise land in whatever chat was last on screen.
const IDLE_MS = 6 * 60 * 60 * 1000;

// A chat's open streams, oldest first: the reply being written, then any
// questions sent while it was.
type Streams = Map<string, AbortController[]>;

function hold(streams: Streams, id: string, ctl: AbortController) {
  streams.set(id, [...(streams.get(id) ?? []), ctl]);
}

function abortAll(streams: Streams, id: string) {
  for (const ctl of streams.get(id) ?? []) ctl.abort();
}

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  const next = { ...record };
  delete next[key];
  return next;
}

export type DocumentWritten = { id: string; title: string; version: number };

export function useChats(onSettled?: () => void, limit = 0, onMemory?: (memory: string) => void, onDocument?: (chat: string, doc: DocumentWritten) => void) {
  const documentWritten = useRef(onDocument);
  useEffect(() => {
    documentWritten.current = onDocument;
  });
  const { lang, t } = useI18n();
  const [chats, setChats] = useState<ChatSummary[]>([]);
  const [listError, setListError] = useState<ListError | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [leftIdle, setLeftIdle] = useState<string | null>(null);
  // What the next chat started is; an open chat's id and masker say what it is.
  const [modeNext, setModeNext] = useState<Mode>("kept");
  // The project whose page is open, which the next chat started is in.
  const [projectNext, setProjectNext] = useState<string | null>(null);
  // The agent the next chat is with, made with its first question so none is left empty.
  const [agentNext, setAgentNext] = useState<Agent | null>(null);
  const active = useRef<string | null>(null);
  // Held only here, so the stand-ins mean nothing once the tab has gone.
  const maskers = useRef(new Map<string, Masker>());
  const [threads, setThreads] = useState<Record<string, Thread>>({});
  const [streaming, setStreaming] = useState<Record<string, true>>({});
  const controllers = useRef<Streams>(new Map());
  // Chats where a waiting question lost its connection; its reply is followed
  // once the chat's other streams have ended.
  const lost = useRef(new Set<string>());
  const resumeRef = useRef<(chatId: string) => Promise<void>>(async () => {});
  // Made or deleted here since the list was last fetched, which a fetch already
  // under way may not reflect.
  const made = useRef(new Set<string>());
  // A chat being made, so a second send before it exists joins it rather than making another.
  const making = useRef<Promise<string | null> | null>(null);
  const gone = useRef(new Set<string>());

  // Chats are also made in other tabs and on other devices, so the list is
  // fetched again whenever it is looked at afresh.
  const refresh = useCallback(async () => {
    const fresh = await api.listChats();
    setChats((cs) => {
      const listed = new Set(fresh.map((c) => c.id));
      for (const id of listed) made.current.delete(id);
      const local = cs.filter((c) => made.current.has(c.id));
      return [...local, ...fresh.filter((c) => !gone.current.has(c.id))];
    });
  }, []);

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
      setThreads((all) => ({ ...all, [id]: { turns, socratic: !!chat.socratic } }));
      return !!chat.answering;
    } catch (e) {
      setThreads((all) => ({ ...all, [id]: { turns: [], error: (e as Error).message } }));
      return false;
    }
  }, []);

  // Follows a reply the server is still writing, from its start. The server
  // finishes a reply whether or not anyone is listening, so a dropped
  // connection (a locked phone, Safari in the background) only means
  // following it again once the page is back.
  const follow = useCallback(
    async (chatId: string, replyKey: string, ctl: AbortController, listen?: Listener) => {
      for (let attempt = 0; attempt < 40 && !ctl.signal.aborted; attempt++) {
        await whenVisible();
        let fresh = true;
        let ended = false;
        try {
          for await (const ev of followReply(chatId, ctl.signal)) {
            if (fresh) {
              fresh = false;
              listen?.restart();
              patchTurn(chatId, replyKey, (t) => ({ ...t, parts: [], sources: [], error: undefined, streaming: true }));
            }
            listen?.event(ev);
            if (ev.event === "user") continue;
            if (ev.event === "memory") onMemory?.(ev.data.memory);
            if (ev.event === "document") documentWritten.current?.(chatId, ev.data);
            if (ev.event === "title") touch(chatId, { title: ev.data.title });
            else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
            if (ev.event === "done" || ev.event === "error") ended = true;
            patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
          }
          if (fresh) {
            // Finished while nobody was following: the saved chat has it.
            await load(chatId);
            return;
          }
          if (ended) return;
        } catch {
          if (ctl.signal.aborted) return;
        }
        await new Promise((r) => setTimeout(r, Math.min(1000 * 2 ** attempt, 8000)));
      }
    },
    [patchTurn, touch, load, onMemory],
  );

  const release = useCallback(
    (chatId: string, ctl: AbortController) => {
      const left = (controllers.current.get(chatId) ?? []).filter((c) => c !== ctl);
      if (left.length) {
        controllers.current.set(chatId, left);
      } else {
        controllers.current.delete(chatId);
        setStreaming((s) => without(s, chatId));
        if (lost.current.delete(chatId)) {
          void load(chatId).then((answering) => {
            if (answering) void resumeRef.current(chatId);
          });
        }
      }
      onSettled?.();
    },
    [onSettled, load],
  );

  const resume = useCallback(
    async (chatId: string) => {
      if (controllers.current.get(chatId)?.length) return;
      const replyKey = `a-live-${chatId}`;
      setThreads((all) => {
        const th = all[chatId];
        if (!th) return all;
        const turns = th.turns.filter((t) => !t.interrupted && t.key !== replyKey);
        return { ...all, [chatId]: { ...th, turns: [...turns, { key: replyKey, role: "assistant", parts: [], sources: [], streaming: true }] } };
      });
      const ctl = new AbortController();
      hold(controllers.current, chatId, ctl);
      setStreaming((s) => ({ ...s, [chatId]: true }));
      try {
        await follow(chatId, replyKey, ctl);
      } finally {
        if (ctl.signal.aborted) patchTurn(chatId, replyKey, (t) => ({ ...settle(t), stopped: true }));
        release(chatId, ctl);
      }
    },
    [follow, patchTurn, release],
  );
  resumeRef.current = resume;

  const open_ = useCallback(
    async (id: string) => {
      if (await load(id)) void resume(id);
    },
    [load, resume],
  );

  // A ghost chat is deleted once left, and never put in the address, so back
  // and forward cannot lead to one that has gone.
  const open = useCallback((id: string | null) => {
    const left = active.current;
    if (left && left !== id && isGhost(left)) {
      abortAll(controllers.current, left);
      maskers.current.get(left)?.free();
      maskers.current.delete(left);
      setThreads((all) => without(all, left));
      void api.deleteChat(left).catch(() => {});
    }
    active.current = id;
    setActiveId(id);
    if (id) setLeftIdle(null);
  }, []);

  const select = useCallback(
    (id: string | null, push = true) => {
      open(id);
      setModeNext("kept");
      setProjectNext(null);
      setAgentNext(null);
      if (push) setHash(id);
      if (id && !controllers.current.get(id)?.length) void open_(id);
    },
    [open, open_],
  );

  const startWithAgent = useCallback(
    (agent: Agent) => {
      select(null);
      setAgentNext(agent);
    },
    [select],
  );

  const openProject = useCallback(
    (project: string, push = true) => {
      open(null);
      setModeNext("kept");
      setProjectNext(project);
      setAgentNext(null);
      if (push) setHash(`${PROJECT}${project}`);
      void refresh().catch(() => {});
    },
    [open, refresh],
  );

  const route = useCallback(
    (hash: string | null) => (hash?.startsWith(PROJECT) ? openProject(hash.slice(PROJECT.length), false) : select(hash, false)),
    [select, openProject],
  );

  const modeOf = useCallback(
    (id: string | null): Mode => (!id ? modeNext : maskers.current.has(id) ? "sensitive" : isGhost(id) ? "ghost" : "kept"),
    [modeNext],
  );

  // Pressing the mode already on leaves it for an ordinary chat.
  const switchMode = useCallback(
    (to: Mode) => {
      const now = modeOf(active.current);
      select(null);
      setModeNext(now === to ? "kept" : to);
    },
    [select, modeOf],
  );

  useEffect(() => {
    const onHide = (e: PageTransitionEvent) => {
      if (!e.persisted && isGhost(active.current)) api.deleteOnExit(active.current!);
    };
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }, []);

  const latest = useRef({ chats, streaming });
  latest.current = { chats, streaming };
  useEffect(() => {
    const onShow = () => {
      if (document.visibilityState !== "visible") return;
      const id = active.current;
      // A ghost or sensitive chat is deleted once left, so it is never left for the person.
      if (!id || isGhost(id) || latest.current.streaming[id]) return;
      const chat = latest.current.chats.find((c) => c.id === id);
      // A project's chat is somewhere to come back to, so it is not left.
      if (!chat || chat.project_id || Date.now() - Date.parse(chat.updated_at) <= IDLE_MS) return;
      select(null);
      setLeftIdle(id);
    };
    document.addEventListener("visibilitychange", onShow);
    return () => document.removeEventListener("visibilitychange", onShow);
  }, [select]);

  useEffect(() => {
    refresh().catch((e: Error) => setListError({ kind: "load", detail: e.message }));
    const initial = readHash();
    if (initial) queueMicrotask(() => route(initial));
    const onPop = () => route(readHash());
    const onShow = () => document.visibilityState === "visible" && void refresh().catch(() => {});
    window.addEventListener("popstate", onPop);
    document.addEventListener("visibilitychange", onShow);
    return () => {
      window.removeEventListener("popstate", onPop);
      document.removeEventListener("visibilitychange", onShow);
    };
  }, [route, refresh]);

  const send = useCallback(
    async (content: string, { model, images = [], files = [], local = [], call, listen, research, bgmamma, socratic, document: openDocument, plan }: SendExtras = {}) => {
      let id = activeId;
      if (!id) {
        id = await joinOrStart(making, async () => {
          try {
            const masker = modeNext === "sensitive" ? await newMasker() : null;
            const agent = modeNext === "kept" && !projectNext ? agentNext : null;
            const chat = await api.createChat(modeNext !== "kept", modeNext === "kept" ? (projectNext ?? undefined) : undefined, agent?.id);
            if (masker) maskers.current.set(chat.id, masker);
            const opening = agent?.opening.trim();
            setThreads((all) => ({ ...all, [chat.id]: { turns: opening ? [openingTurn(opening)] : [], socratic: !!socratic } }));
            setAgentNext(null);
            open(chat.id);
            if (modeNext === "kept") {
              made.current.add(chat.id);
              setChats((cs) => [chat, ...cs]);
              setHash(chat.id);
            }
            return chat.id;
          } catch (e) {
            setListError({ kind: "start", detail: (e as Error).message });
            return null;
          }
        });
        if (!id) return;
      }
      const strings = t;
      const chatId = id;
      const masker = maskers.current.get(chatId);
      let sent = content;
      let texts: LocalText[] = [];
      let masked = 0;
      if (masker) {
        const before = masker.count;
        try {
          sent = masker.mask(content);
          texts = await Promise.all(local.map((f) => readLocal(f, masker)));
        } catch (e) {
          setListError({ kind: "start", detail: e instanceof Unreadable ? strings.cannotReadHere : (e as Error).message });
          return;
        }
        masked = masker.count - before;
        files = local.map((f, i) => ({ id: `local-${i}-${f.name}`, url: "", name: f.name, media_type: f.type }));
      }
      const stamp = Date.now().toString(36);
      const userKey = `u-${stamp}`;
      const replyKey = `a-${stamp}`;
      // A question sent mid-reply waits its turn, and the running reply may take it in.
      const queued = !!controllers.current.get(chatId)?.length;
      const replyTurn: Turn = { key: replyKey, role: "assistant", parts: [], sources: [], model, streaming: true };
      setThreads((all) => ({
        ...all,
        [chatId]: {
          turns: [
            ...(all[chatId]?.turns ?? []).filter((t) => !t.interrupted),
            { key: userKey, role: "user", parts: [{ kind: "text", text: content }], sources: [], images, files, masked, queued },
            ...(queued ? [] : [replyTurn]),
          ],
        },
      }));
      // A waiting question's reply turn appears once its reply starts.
      let started = !queued;
      const start = () => {
        if (started) return;
        started = true;
        setThreads((all) => {
          const th = all[chatId];
          if (!th) return all;
          const turns = th.turns.map((t) => (t.key === userKey ? { ...t, queued: false } : t));
          const at = turns.findIndex((t) => t.key === userKey);
          turns.splice(at < 0 ? turns.length : at + 1, 0, replyTurn);
          return { ...all, [chatId]: { ...th, turns } };
        });
      };

      const ctl = new AbortController();
      hold(controllers.current, chatId, ctl);
      setStreaming((s) => ({ ...s, [chatId]: true }));
      try {
        const outgoing = masker
          ? { content: sent, model, sensitive: true, texts, call }
          : { content, model, images: images.map((i) => i.id), files: files.map((f) => f.id), call, research, bgmamma, socratic, document: openDocument, plan };
        let finished = false;
        let asked = false;
        for await (const ev of sendMessage(chatId, outgoing, lang, ctl.signal)) {
          if (ev.event === "folded") {
            finished = true;
            onSettled?.();
            const taken = ev.data;
            setThreads((all) => {
              const th = all[chatId];
              return th ? { ...all, [chatId]: { ...th, turns: foldIn(th.turns, userKey, taken, !!masker) } } : all;
            });
            continue;
          }
          start();
          listen?.event(ev);
          if (ev.event === "done" || ev.event === "error") finished = true;
          if (ev.event === "user") {
            // Any after the first are questions this reply took in; their own streams place them.
            if (asked) continue;
            asked = true;
            // Counted against today's allowance by now; the reply may run for minutes yet.
            onSettled?.();
            // The server saw only stand-ins and no files; the turn keeps what was typed.
            if (masker) continue;
            const sent = ev.data;
            patchTurn(chatId, userKey, (t) => ({ ...t, images: sent.images ?? t.images, files: sent.files ?? t.files }));
            continue;
          }
          if (ev.event === "memory") onMemory?.(ev.data.memory);
          if (ev.event === "document") documentWritten.current?.(chatId, ev.data);
          if (ev.event === "title") touch(chatId, { title: ev.data.title });
          else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
          // A sensitive chat's stand-ins and a ghost chat belong to this chat alone.
          if (ev.event === "title" && ev.data.changed && !masker && !isGhost(chatId)) {
            patchTurn(chatId, replyKey, (t) => ({ ...t, newSubject: ev.data.title }));
          }
          patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
        }
        if (!finished && !started) throw new Error("the connection dropped while the question waited");
        // The stream ended without the reply finishing: follow it where it went on.
        if (!finished) await follow(chatId, replyKey, ctl, listen);
        if (ctl.signal.aborted) patchTurn(chatId, replyKey, (t) => ({ ...settle(t), stopped: true }));
      } catch (e) {
        const aborted = ctl.signal.aborted;
        // The question reached the server before the connection went, so the
        // reply is being written; anything refused up front is an ApiError.
        if (!aborted && !(e instanceof ApiError) && !started) {
          // Still waiting on the server: its reply is followed once this chat's streams end.
          lost.current.add(chatId);
          return;
        }
        if (!aborted && !(e instanceof ApiError)) {
          await follow(chatId, replyKey, ctl, listen);
          if (ctl.signal.aborted) patchTurn(chatId, replyKey, (t) => ({ ...settle(t), stopped: true }));
          return;
        }
        const limited = e instanceof ApiError && e.status === 429;
        // onSettled refreshes `me`, which takes the gate back to the consent screen.
        const consent = e instanceof ApiError && e.code === "consent_required";
        const known = e instanceof ApiError && e.code ? strings.sendErrors[e.code] : undefined;
        const gone = e instanceof ApiError && e.status === 404 && isGhost(chatId);
        if (!aborted) listen?.event({ event: "error", data: { message: (e as Error).message, code: e instanceof ApiError ? (e.code ?? undefined) : undefined } });
        start();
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
        release(chatId, ctl);
      }
    },
    [activeId, modeNext, projectNext, agentNext, open, patchTurn, touch, lang, t, release, limit, onMemory, follow, onSettled],
  );

  // Appends to a reply the model cut off, instead of asking the question again.
  const carryOn = useCallback(async () => {
    if (!activeId || streaming[activeId]) return;
    const chatId = activeId;
    const last = threads[chatId]?.turns.at(-1);
    if (!last || last.role !== "assistant" || !last.truncated) return;
    const replyKey = last.key;
    patchTurn(chatId, replyKey, (t) => ({ ...t, streaming: true, error: undefined }));
    const ctl = new AbortController();
    hold(controllers.current, chatId, ctl);
    setStreaming((s) => ({ ...s, [chatId]: true }));
    try {
      for await (const ev of continueReply(chatId, lang, ctl.signal)) {
        if (ev.event === "memory") onMemory?.(ev.data.memory);
        if (ev.event === "document") documentWritten.current?.(chatId, ev.data);
        if (ev.event === "title") touch(chatId, { title: ev.data.title });
        else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
        patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
      }
    } catch (e) {
      if (ctl.signal.aborted) return;
      patchTurn(chatId, replyKey, (turn) => ({
        ...settle(turn),
        truncated: true,
        error: e instanceof ApiError ? e.message : (e as Error).message || t.networkError,
      }));
    } finally {
      release(chatId, ctl);
    }
  }, [activeId, streaming, threads, patchTurn, lang, t, onMemory, touch, release]);

  // Asks the last question again, in place of its reply or of one that never came.
  const retry = useCallback(
    async (model?: string) => {
      if (!activeId || streaming[activeId]) return;
      const chatId = activeId;
      const before = threads[chatId]?.turns ?? [];
      if (before.at(-1)?.role !== "assistant") return;
      const replyKey = `a-${Date.now().toString(36)}`;
      const replyTurn: Turn = { key: replyKey, role: "assistant", parts: [], sources: [], model, streaming: true };
      setThreads((all) => (all[chatId] ? { ...all, [chatId]: { ...all[chatId], turns: [...before.slice(0, -1), replyTurn] } } : all));
      const ctl = new AbortController();
      hold(controllers.current, chatId, ctl);
      setStreaming((s) => ({ ...s, [chatId]: true }));
      let finished = false;
      let started = false;
      try {
        for await (const ev of retryReply(chatId, { model, sensitive: maskers.current.has(chatId) }, lang, ctl.signal)) {
          started = true;
          if (ev.event === "done" || ev.event === "error") finished = true;
          if (ev.event === "user") {
            onSettled?.();
            continue;
          }
          if (ev.event === "memory") onMemory?.(ev.data.memory);
          if (ev.event === "document") documentWritten.current?.(chatId, ev.data);
          if (ev.event === "title") touch(chatId, { title: ev.data.title });
          else if (ev.event === "done") touch(chatId, { updated_at: ev.data.created_at });
          patchTurn(chatId, replyKey, (t) => applyEvent(t, ev));
        }
        if (!finished) await follow(chatId, replyKey, ctl);
        if (ctl.signal.aborted) patchTurn(chatId, replyKey, (t) => ({ ...settle(t), stopped: true }));
      } catch (e) {
        if (ctl.signal.aborted) {
          patchTurn(chatId, replyKey, (t) => ({ ...settle(t), stopped: true }));
        } else if (e instanceof ApiError && !started) {
          // Refused before it began: what was there is still what the server has.
          const known = e.code === "daily_limit" ? t.dailyLimit(limit) : e.code ? t.sendErrors[e.code] : undefined;
          setThreads((all) => (all[chatId] ? { ...all, [chatId]: { ...all[chatId], turns: before } } : all));
          patchTurn(chatId, before.at(-1)!.key, (turn) => ({ ...turn, error: known ?? e.message }));
        } else {
          await follow(chatId, replyKey, ctl);
        }
      } finally {
        release(chatId, ctl);
      }
    },
    [activeId, streaming, threads, lang, t, limit, patchTurn, touch, follow, release, onMemory, onSettled],
  );

  // A dropped connection no longer stops a reply, so Stop says so in words.
  const stop = useCallback(() => {
    if (!activeId) return;
    const chatId = activeId;
    // Only the reply being written; a question waiting its turn is answered next.
    // Shown as stopped at once; the saved chat says what was kept once the server has ended it.
    controllers.current.get(chatId)?.[0]?.abort();
    void api
      .stopReply(chatId)
      .catch(() => {})
      .finally(() => {
        if (!controllers.current.get(chatId)?.length) void load(chatId);
      });
  }, [activeId, load]);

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

  // Moves the subject a reply began, with everything after, into a new chat.
  const split = useCallback(
    async (chatId: string, replyId: string) => {
      try {
        const moved = await api.splitChat(chatId, replyId);
        setThreads((all) => without(all, chatId));
        made.current.add(moved.id);
        setChats((cs) => [moved, ...cs]);
        void refresh().catch(() => {});
        select(moved.id);
      } catch (e) {
        setListError({ kind: "split", detail: (e as Error).message });
      }
    },
    [select, refresh],
  );

  const remove = useCallback(
    async (id: string) => {
      try {
        abortAll(controllers.current, id);
        await api.deleteChat(id);
        gone.current.add(id);
        setChats((cs) => cs.filter((c) => c.id !== id));
        setThreads((all) => without(all, id));
        if (id === activeId) select(null);
      } catch (e) {
        setListError({ kind: "delete", detail: (e as Error).message });
      }
    },
    [activeId, select],
  );

  // The chat's next question is answered with the new project's instructions and files.
  const move = useCallback(
    async (id: string, project: string | null) => {
      const prev = chats.find((c) => c.id === id);
      if (!prev || (prev.project_id ?? null) === project) return;
      touch(id, { project_id: project });
      try {
        await api.moveChat(id, project);
      } catch (e) {
        touch(id, { project_id: prev.project_id });
        setListError({ kind: "move", detail: (e as Error).message });
      }
    },
    [chats, touch],
  );

  const pin = useCallback(
    async (id: string, pinned: boolean) => {
      touch(id, { pinned });
      try {
        await api.pinChat(id, pinned);
      } catch (e) {
        touch(id, { pinned: !pinned });
        setListError({ kind: "pin", detail: (e as Error).message });
      }
    },
    [touch],
  );

  // A copy of the chat up to a reply, to go on from there another way.
  const branch = useCallback(
    async (chatId: string, replyId: string) => {
      try {
        const copy = await api.branchChat(chatId, replyId);
        made.current.add(copy.id);
        setChats((cs) => [copy, ...cs]);
        setThreads((all) => {
          const turns = copiedUpTo(all[chatId]?.turns ?? [], replyId);
          return turns.length ? { ...all, [copy.id]: { turns } } : all;
        });
        select(copy.id);
      } catch (e) {
        setListError({ kind: "branch", detail: (e as Error).message });
      }
    },
    [select],
  );

  // The project is gone on the server already, and its chats with it unless kept.
  const dropProject = useCallback(
    (project: string, kept = false) => {
      if (kept) {
        setChats((cs) => cs.map((c) => (c.project_id === project ? { ...c, project_id: null } : c)));
      } else {
        for (const c of chats) if (c.project_id === project) abortAll(controllers.current, c.id);
        setChats((cs) => cs.filter((c) => c.project_id !== project));
      }
      select(null);
    },
    [chats, select],
  );

  // Kept with the chat on the server, so it holds across reloads and devices.
  const setSocratic = useCallback((chatId: string, on: boolean) => {
    setThreads((all) => (all[chatId] ? { ...all, [chatId]: { ...all[chatId], socratic: on } } : all));
    api.setSocratic(chatId, on).catch(() => {
      setThreads((all) => (all[chatId] ? { ...all, [chatId]: { ...all[chatId], socratic: !on } } : all));
    });
  }, []);

  return {
    chats,
    startWithAgent,
    refreshChats: refresh,
    projectNext: activeId ? null : projectNext,
    agentNext: activeId ? null : agentNext,
    openProject,
    dropProject,
    listError,
    activeId,
    mode: modeOf(activeId),
    switchMode,
    // Stand-ins in a sensitive chat's reply put back, here and nowhere else.
    restore: activeId && maskers.current.has(activeId) ? (text: string) => maskers.current.get(activeId)!.restore(text) : undefined,
    thread: activeId ? threads[activeId] : undefined,
    busy: !!(activeId && streaming[activeId]),
    select,
    // The chat a long absence took the person out of, for a way back to it.
    leftIdle: chats.find((c) => c.id === leftIdle),
    send,
    carryOn,
    retry,
    stop,
    rename,
    remove,
    split,
    move,
    pin,
    branch,
    setSocratic,
    dismissError: () => setListError(null),
  };
}

"use client";

import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import { useModels } from "@/lib/models";
import { useChats } from "@/lib/useChats";
import type { FileRef, ImageRef, Me } from "@/lib/types";
import { Composer } from "./Composer";
import { EmptyState } from "./EmptyState";
import { IconGhost, IconMenu, IconPlus } from "./Icons";
import { LangToggle } from "./LangToggle";
import { MemoryPanel } from "./MemoryPanel";
import { Sidebar } from "./Sidebar";
import { Thread } from "./Thread";

type Props = { me: Me; onUsage: () => void; onSignOut: () => void; onDeleteAccount: () => void };

export function ChatApp({ me, onUsage, onSignOut, onDeleteAccount }: Props) {
  // Unknown until the panel first loads it; kept fresh by the stream's memory events.
  const [memory, setMemory] = useState<string | null>(null);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const c = useChats(onUsage, me.usage.limit, setMemory);
  const models = useModels();
  const names = Object.fromEntries(models.list.map((m) => [m.key, m.name]));
  const send = (text: string, images: ImageRef[] = [], files: FileRef[] = []) =>
    c.send(text, { model: models.current?.key, images, files });
  const { t, chatTitle } = useI18n();
  const [drawer, setDrawer] = useState(false);
  const found = c.chats.find((x) => x.id === c.activeId);
  const title = c.ghost ? t.ghostChat : found ? chatTitle(found.title) : t.newChat;
  const turns = c.thread?.turns ?? [];
  const close = <T extends unknown[]>(fn: (...a: T) => void) => (...a: T) => {
    setDrawer(false);
    fn(...a);
  };

  return (
    <div className="flex h-dvh overflow-hidden">
      <Sidebar
        chats={c.chats}
        activeId={c.activeId}
        open={drawer}
        onClose={() => setDrawer(false)}
        onNew={close(() => c.select(null))}
        onSelect={close((id: string) => c.select(id))}
        onRename={c.rename}
        onDelete={c.remove}
        me={me}
        onSignOut={onSignOut}
        onDeleteAccount={onDeleteAccount}
        onMemory={close(() => setMemoryOpen(true))}
      />
      {memoryOpen && <MemoryPanel memory={memory} onChange={setMemory} onClose={() => setMemoryOpen(false)} />}
      <main className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line px-3 sm:px-5">
          <button
            type="button"
            onClick={() => setDrawer(true)}
            aria-label={t.openList}
            className="grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
          >
            <IconMenu />
          </button>
          <p className="flex min-w-0 flex-1 items-center gap-2 text-[0.95rem] font-medium">
            {c.ghost && <IconGhost width={16} height={16} className="shrink-0 text-accent" />}
            <span className="truncate">{title}</span>
          </p>
          <button
            type="button"
            onClick={close(c.toggleGhost)}
            aria-pressed={c.ghost}
            aria-label={c.ghost ? t.ghostLeave : t.ghostStart}
            title={c.ghost ? t.ghostLeave : t.ghostStart}
            className={`grid size-9 place-items-center rounded-[6px] transition hover:text-ink ${c.ghost ? "text-accent" : "text-muted"}`}
          >
            <IconGhost />
          </button>
          <button
            type="button"
            onClick={() => c.select(null)}
            aria-label={t.newChat}
            className="grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
          >
            <IconPlus />
          </button>
          <LangToggle />
        </header>
        {c.listError && (
          <div role="alert" className="flex items-center gap-3 border-b border-line bg-wash-rust px-5 py-2 text-sm">
            <span className="label text-rust">{t.error}</span>
            <span className="min-w-0 flex-1 truncate">{t[`${c.listError.kind}Failed`]}: {c.listError.detail}</span>
            <button type="button" onClick={c.dismissError} className="label text-muted hover:text-ink">
              {t.dismiss}
            </button>
          </div>
        )}
        {c.thread?.error ? (
          <div className="mx-auto w-full max-w-3xl flex-1 px-6 py-10">
            <p className="kicker mb-2">{t.chatUnavailable}</p>
            <p className="text-muted">{c.thread.error}</p>
          </div>
        ) : turns.length ? (
          <Thread turns={turns} names={names} busy={c.busy} ghost={c.ghost} onSend={(text) => void send(text)} />
        ) : c.activeId && !c.thread ? (
          <div className="flex-1" aria-busy="true" />
        ) : (
          <EmptyState ghost={c.ghost} onPick={(prompt) => void send(prompt)} />
        )}
        <Composer
          key={c.ghost ? "ghost" : "kept"}
          busy={c.busy}
          onSend={send}
          onStop={c.stop}
          autoFocusKey={c.activeId ?? "new"}
          models={models}
          ghost={c.ghost}
        />
      </main>
    </div>
  );
}

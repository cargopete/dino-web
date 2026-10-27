"use client";

import type { ChatSummary } from "@/lib/types";
import { ChatItem } from "./ChatItem";
import { IconClose, IconPlus } from "./Icons";

type Props = {
  chats: ChatSummary[];
  activeId: string | null;
  open: boolean;
  onClose: () => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onDelete: (id: string) => void;
};

export function Sidebar({ chats, activeId, open, onClose, onNew, onSelect, onRename, onDelete }: Props) {
  return (
    <>
      <div
        className={`fixed inset-0 z-30 bg-bg/70 transition-opacity duration-200 md:hidden ${
          open ? "opacity-100" : "pointer-events-none opacity-0"
        }`}
        onClick={onClose}
        aria-hidden="true"
      />
      <aside
        className={`fixed inset-y-0 left-0 z-40 flex w-[17rem] flex-col border-r border-line bg-bg transition-transform duration-200 ease-house md:static md:translate-x-0 ${
          open ? "translate-x-0" : "-translate-x-full"
        }`}
        aria-label="Chats"
      >
        <div className="flex h-14 shrink-0 items-center justify-between border-b border-line px-4">
          <span className="font-mono text-sm font-medium tracking-[0.04em] text-ink">
            dancho<span className="text-rust">.</span>
          </span>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close chat list"
            className="grid size-8 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
          >
            <IconClose />
          </button>
        </div>
        <div className="p-3">
          <button
            type="button"
            onClick={onNew}
            className="flex w-full items-center gap-2 rounded-[6px] border border-line-hi px-3 py-2 text-sm text-ink transition hover:border-accent hover:text-accent active:scale-[0.98]"
          >
            <IconPlus width={16} height={16} />
            New chat
          </button>
        </div>
        <p className="kicker px-4 pt-2 pb-2">Chats</p>
        <nav className="min-h-0 flex-1 overflow-y-auto px-2 pb-4">
          {chats.length === 0 ? (
            <p className="px-2.5 text-sm text-muted">Nothing yet.</p>
          ) : (
            <ul className="flex flex-col gap-0.5">
              {chats.map((c) => (
                <ChatItem
                  key={c.id}
                  chat={c}
                  active={c.id === activeId}
                  onSelect={() => onSelect(c.id)}
                  onRename={(t) => onRename(c.id, t)}
                  onDelete={() => onDelete(c.id)}
                />
              ))}
            </ul>
          )}
        </nav>
        <p className="label border-t border-line px-4 py-3 text-faint">Searches Google · reads pages</p>
      </aside>
    </>
  );
}

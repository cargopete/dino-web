"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import type { ChatSummary, ProjectSummary } from "@/lib/types";
import { IconMore, IconPencil, IconPin, IconTrash } from "./Icons";

// What a dragged chat carries, so a project can take it.
export const CHAT_DRAG = "application/x-dancho-chat";

// Pinned first, then as given.
export const pinnedFirst = (chats: ChatSummary[]) => [...chats.filter((c) => c.pinned), ...chats.filter((c) => !c.pinned)];

type Props = {
  chat: ChatSummary;
  active: boolean;
  onSelect: () => void;
  onRename: (title: string) => void;
  onDelete: () => void;
  // Absent where the chat cannot be filed.
  projects?: ProjectSummary[];
  onMove?: (project: string | null) => void;
  onPin?: (pinned: boolean) => void;
};

export function ChatItem({ chat, active, onSelect, onRename, onDelete, projects, onMove, onPin }: Props) {
  const [editing, setEditing] = useState(false);
  const [menu, setMenu] = useState(false);
  const box = useRef<HTMLLIElement>(null);
  const { t, chatTitle } = useI18n();
  const title = chatTitle(chat.title);
  const filing = !!(onMove || onPin);

  useEffect(() => {
    if (!menu) return;
    const outside = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setMenu(false);
    };
    const escape = (e: KeyboardEvent) => e.key === "Escape" && setMenu(false);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [menu]);

  if (editing) {
    const commit = (value: string) => {
      setEditing(false);
      const t = value.trim();
      if (t && t !== chat.title) onRename(t);
    };
    return (
      <li>
        <input
          autoFocus
          defaultValue={title}
          aria-label={t.chatTitle}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => commit(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit(e.currentTarget.value);
            if (e.key === "Escape") setEditing(false);
          }}
          className="w-full rounded-[6px] border border-accent bg-inset px-2.5 py-1.5 text-sm text-ink outline-none"
        />
      </li>
    );
  }

  const pick = (action: () => void) => () => {
    setMenu(false);
    action();
  };
  const elsewhere = (projects ?? []).filter((p) => p.id !== chat.project_id);

  return (
    <li ref={box} className="group relative">
      <button
        type="button"
        onClick={onSelect}
        title={chat.agent_name ? `${chat.agent_name} · ${title}` : title}
        draggable={!!onMove}
        onDragStart={(e) => {
          e.dataTransfer.setData(CHAT_DRAG, chat.id);
          e.dataTransfer.effectAllowed = "move";
        }}
        aria-current={active ? "page" : undefined}
        className={`block w-full truncate rounded-[6px] border px-2.5 py-1.5 text-left text-[0.9375rem] transition-colors duration-150 ${
          menu ? (filing ? "pr-24" : "pr-16") : filing ? HOVER_ROOM.filing : HOVER_ROOM.plain
        } ${active ? "border-line bg-elev text-ink" : "border-transparent text-muted hover:bg-elev hover:text-ink"}`}
      >
        {active && <span className="mr-2 inline-block size-1.5 rounded-full bg-accent align-middle" aria-hidden="true" />}
        {chat.pinned && (
          <>
            <IconPin width={13} height={13} className="mr-1.5 inline-block align-[-2px] text-faint" />
            <span className="sr-only">{t.pinned}: </span>
          </>
        )}
        {chat.agent_name && <span className="text-faint">{chat.agent_avatar || chat.agent_name} · </span>}
        {title}
      </button>
      <div
        className={`absolute top-1/2 right-1 flex -translate-y-1/2 gap-0.5 ${
          menu ? "flex" : "flex sm:hidden sm:group-focus-within:flex sm:group-hover:flex"
        }`}
      >
        {filing && (
          <IconButton label={`${t.chatOptions}: ${title}`} onClick={() => setMenu((m) => !m)} expanded={menu}>
            <IconMore width={15} height={15} />
          </IconButton>
        )}
        <IconButton label={`${t.rename}: ${title}`} onClick={() => setEditing(true)}>
          <IconPencil width={15} height={15} />
        </IconButton>
        <IconButton
          label={`${t.delete}: ${title}`}
          onClick={() => {
            if (window.confirm(t.confirmDelete(title))) onDelete();
          }}
          danger
        >
          <IconTrash width={15} height={15} />
        </IconButton>
      </div>
      {menu && (
        <div
          role="menu"
          aria-label={`${t.chatOptions}: ${title}`}
          className="absolute top-full right-0 z-50 mt-1 flex max-h-72 w-56 flex-col gap-0.5 overflow-y-auto rounded-[10px] border border-line-hi bg-elev p-1.5 shadow-lg shadow-black/20"
        >
          {onPin && (
            <button type="button" role="menuitem" onClick={pick(() => onPin(!chat.pinned))} className={ITEM}>
              {chat.pinned ? t.unpin : t.pin}
            </button>
          )}
          {onMove && chat.project_id && (
            <button type="button" role="menuitem" onClick={pick(() => onMove(null))} className={ITEM}>
              {t.moveOutOfProject}
            </button>
          )}
          {onMove && elsewhere.length > 0 && (
            <>
              <p className="label px-2.5 pt-1.5 pb-0.5 text-faint">{t.moveToProject}</p>
              {elsewhere.map((p) => (
                <button key={p.id} type="button" role="menuitem" onClick={pick(() => onMove(p.id))} className={`${ITEM} truncate`}>
                  {p.name}
                </button>
              ))}
            </>
          )}
        </div>
      )}
    </li>
  );
}

// The row keeps room for its buttons only while they show, or the title stops a third short.
const HOVER_ROOM = {
  filing: "pr-24 sm:pr-2.5 sm:group-hover:pr-24 sm:group-focus-within:pr-24",
  plain: "pr-16 sm:pr-2.5 sm:group-hover:pr-16 sm:group-focus-within:pr-16",
};

const ITEM = "block w-full rounded-[6px] px-2.5 py-1.5 text-left text-sm text-ink hover:bg-inset";

function IconButton({
  label,
  onClick,
  danger,
  expanded,
  children,
}: {
  label: string;
  onClick: () => void;
  danger?: boolean;
  expanded?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label.split(":")[0]}
      onClick={onClick}
      aria-haspopup={expanded === undefined ? undefined : "menu"}
      aria-expanded={expanded}
      className={`grid size-7 place-items-center rounded-[6px] text-muted transition-colors hover:bg-inset ${
        danger ? "hover:text-rust" : "hover:text-ink"
      }`}
    >
      {children}
    </button>
  );
}

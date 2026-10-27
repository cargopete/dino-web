"use client";

import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import type { ChatSummary } from "@/lib/types";
import { IconPencil, IconTrash } from "./Icons";

type Props = {
  chat: ChatSummary;
  active: boolean;
  onSelect: () => void;
  onRename: (title: string) => void;
  onDelete: () => void;
};

export function ChatItem({ chat, active, onSelect, onRename, onDelete }: Props) {
  const [editing, setEditing] = useState(false);
  const { t, chatTitle } = useI18n();
  const title = chatTitle(chat.title);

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

  return (
    <li className="group relative">
      <button
        type="button"
        onClick={onSelect}
        aria-current={active ? "page" : undefined}
        className={`block w-full truncate rounded-[6px] border px-2.5 py-1.5 pr-16 text-left text-sm transition-colors duration-150 ${
          active ? "border-line bg-elev text-ink" : "border-transparent text-muted hover:bg-elev hover:text-ink"
        }`}
      >
        {active && <span className="mr-2 inline-block size-1.5 rounded-full bg-rust align-middle" aria-hidden="true" />}
        {title}
      </button>
      <div
        className={`absolute top-1/2 right-1 flex -translate-y-1/2 gap-0.5 ${
          active ? "flex" : "flex sm:hidden sm:group-focus-within:flex sm:group-hover:flex"
        }`}
      >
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
    </li>
  );
}

function IconButton({
  label,
  onClick,
  danger,
  children,
}: {
  label: string;
  onClick: () => void;
  danger?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label.split(":")[0]}
      onClick={onClick}
      className={`grid size-7 place-items-center rounded-[6px] text-muted transition-colors hover:bg-inset ${
        danger ? "hover:text-rust" : "hover:text-ink"
      }`}
    >
      {children}
    </button>
  );
}

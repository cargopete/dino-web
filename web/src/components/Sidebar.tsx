"use client";

import { Version } from "./Version";
import Link from "next/link";
import { useI18n } from "@/lib/i18n";
import type { ChatSummary, Me, ProjectSummary } from "@/lib/types";
import { ChatItem } from "./ChatItem";
import { IconClose, IconPlus } from "./Icons";
import { InstallButton } from "./InstallButton";

type Props = {
  chats: ChatSummary[];
  activeId: string | null;
  open: boolean;
  onClose: () => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onDelete: (id: string) => void;
  me: Me;
  onSignOut: () => void;
  onDeleteAccount: () => void;
  onMemory: () => void;
  projects: ProjectSummary[];
  projectsFailed: boolean;
  // The project open, or the one the open chat is in.
  activeProject: string | null;
  onNewProject: () => void;
  onOpenProject: (id: string) => void;
};

export function Sidebar({
  chats,
  activeId,
  open,
  onClose,
  onNew,
  onSelect,
  onRename,
  onDelete,
  me,
  onSignOut,
  onDeleteAccount,
  onMemory,
  projects,
  projectsFailed,
  activeProject,
  onNewProject,
  onOpenProject,
}: Props) {
  const { t } = useI18n();
  // A project's chats are listed on its own page, unless the projects did not load.
  const loose = projectsFailed ? chats : chats.filter((c) => !c.project_id);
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
        aria-label={t.chats}
      >
        <div className="flex h-14 shrink-0 items-center justify-between border-b border-line px-4">
          {/* The chat lives in the hash, which a client-side link to / leaves alone. */}
          <Link
            href="/"
            onClick={onNew}
            className="font-mono text-sm font-medium tracking-[0.04em] text-ink transition-colors hover:text-accent"
          >
            dancho<span className="text-rust">.</span>
          </Link>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.closeList}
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
            {t.newChat}
          </button>
        </div>
        <nav className="min-h-0 flex-1 overflow-y-auto px-2 pb-4">
          <div className="flex items-center justify-between px-2 pt-2 pb-2">
            <p className="kicker">{t.projects}</p>
            <button
              type="button"
              onClick={onNewProject}
              aria-label={t.newProject}
              title={t.newProject}
              className="-mr-1 grid size-7 place-items-center rounded-[6px] text-muted hover:bg-elev hover:text-ink"
            >
              <IconPlus width={15} height={15} />
            </button>
          </div>
          {projectsFailed ? (
            <p className="px-2.5 pb-3 text-sm text-rust">{t.projectsFailed}</p>
          ) : (
            projects.length > 0 && (
              <ul className="flex flex-col gap-0.5 pb-3">
                {projects.map((p) => (
                  <li key={p.id}>
                    <button
                      type="button"
                      onClick={() => onOpenProject(p.id)}
                      aria-current={p.id === activeProject ? "page" : undefined}
                      className={`block w-full truncate rounded-[6px] border px-2.5 py-1.5 text-left text-sm transition-colors duration-150 ${
                        p.id === activeProject ? "border-line bg-elev text-ink" : "border-transparent text-muted hover:bg-elev hover:text-ink"
                      }`}
                    >
                      {p.name}
                    </button>
                  </li>
                ))}
              </ul>
            )
          )}
          <p className="kicker px-2 pt-2 pb-2">{t.chats}</p>
          {loose.length === 0 ? (
            <p className="px-2.5 text-sm text-muted">{t.nothingYet}</p>
          ) : (
            <ul className="flex flex-col gap-0.5">
              {loose.map((c) => (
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
        <Account me={me} onSignOut={onSignOut} onDeleteAccount={onDeleteAccount} onMemory={onMemory} />
      </aside>
    </>
  );
}

type AccountProps = { me: Me; onSignOut: () => void; onDeleteAccount: () => void; onMemory: () => void };

function Account({ me, onSignOut, onDeleteAccount, onMemory }: AccountProps) {
  const { t } = useI18n();
  const { used, limit, images_used, images_limit } = me.usage;
  return (
    <div className="flex flex-col gap-2 border-t border-line px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]" aria-label={t.account}>
      {me.username && (
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="grid size-6 shrink-0 place-items-center rounded-full bg-inset font-mono text-[0.7rem] text-ink">
            {me.name.slice(0, 1).toUpperCase()}
          </span>
          <span className="min-w-0 flex-1 truncate text-sm text-ink">
            {me.name}
          </span>
          <button type="button" onClick={onSignOut} className="label shrink-0 text-muted hover:text-ink">
            {t.signOut}
          </button>
        </div>
      )}
      <p className={`label ${used >= limit ? "text-rust" : "text-faint"}`}>
        {limit < 4_000_000_000 ? t.usage(used, limit) : t.footer}
      </p>
      {images_limit !== undefined && images_limit < 4_000_000_000 && (
        <p className={`label -mt-1.5 ${(images_used ?? 0) >= images_limit ? "text-rust" : "text-faint"}`}>
          {t.imageUsage(images_used ?? 0, images_limit)}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
        <button type="button" onClick={onMemory} aria-haspopup="dialog" className="label text-faint hover:text-ink">
          {t.memory}
        </button>
        <InstallButton />
        {me.admin && (
          <Link href="/admin" className="label text-faint hover:text-ink">
            {t.admin}
          </Link>
        )}
        <button type="button" onClick={onDeleteAccount} className="label text-faint hover:text-rust">
          {t.deleteAccount}
        </button>
      </div>
      <Version />
    </div>
  );
}

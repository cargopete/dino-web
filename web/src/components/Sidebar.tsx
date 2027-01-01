"use client";

import { useRelease, Version } from "./Version";
import Link from "next/link";
import type { HelpProgress } from "@/lib/help";
import { useI18n } from "@/lib/i18n";
import type { Agent, ChatSummary, Me, ProjectSummary, SnippetPart } from "@/lib/types";
import { useChatSearch, type ChatSearch } from "@/lib/useChatSearch";
import { CHAT_DRAG, ChatItem, pinnedFirst } from "./ChatItem";
import { IconClose, IconPencil, IconPlus, IconRefresh, IconSearch } from "./Icons";
import { InstallButton } from "./InstallButton";
import { DinoMark } from "./DinoMark";
import { LangToggle } from "./LangToggle";
import { useEffect, useRef, useState } from "react";
import { TEXT_SIZES, useTextSize } from "@/lib/textSize";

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
  onHelp: () => void;
  onFeedback: () => void;
  help: HelpProgress | null;
  projects: ProjectSummary[];
  projectsFailed: boolean;
  // The project open, or the one the open chat is in.
  activeProject: string | null;
  onNewProject: (name: string) => void;
  onOpenProject: (id: string) => void;
  onMove: (id: string, project: string | null) => void;
  onPin: (id: string, pinned: boolean) => void;
  agents: Agent[];
  // The agent of the open chat.
  activeAgent: string | null;
  onStartAgent: (agent: Agent) => void;
  // Null makes a new one.
  onEditAgent: (agent: Agent | null) => void;
};

// Where a dragged chat can be dropped: a project, or the list of chats in none.
function dropTarget(onDrop: (chat: string) => void, setOver: (over: boolean) => void) {
  return {
    onDragOver: (e: React.DragEvent) => {
      if (!e.dataTransfer.types.includes(CHAT_DRAG)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      setOver(true);
    },
    onDragLeave: () => setOver(false),
    onDrop: (e: React.DragEvent) => {
      setOver(false);
      const chat = e.dataTransfer.getData(CHAT_DRAG);
      if (!chat) return;
      e.preventDefault();
      onDrop(chat);
    },
  };
}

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
  onHelp,
  onFeedback,
  help,
  projects,
  projectsFailed,
  activeProject,
  onNewProject,
  onOpenProject,
  onMove,
  onPin,
  agents,
  activeAgent,
  onStartAgent,
  onEditAgent,
}: Props) {
  const { t } = useI18n();
  const search = useChatSearch();
  const release = useRelease();
  const field = useRef<HTMLInputElement>(null);
  // A project's chats are listed under it while it is open, unless the projects did not load.
  const loose = pinnedFirst(projectsFailed ? chats : chats.filter((c) => !c.project_id));
  const [over, setOver] = useState<string | null>(null);
  const [addingProject, setAddingProject] = useState(false);
  const hover = (target: string) => (on: boolean) => setOver((o) => (on ? target : o === target ? null : o));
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
        className={`fixed inset-y-0 left-0 z-40 flex w-[18.5rem] flex-col border-r border-line bg-bg transition-transform duration-200 ease-house md:static md:translate-x-0 ${
          open ? "translate-x-0" : "-translate-x-full"
        }`}
        aria-label={t.chats}
      >
        <div className="flex h-14 shrink-0 items-center justify-between border-b border-line px-4">
          {/* The chat lives in the hash, which a client-side link to / leaves alone. */}
          <Link
            href="/"
            onClick={onNew}
            className="flex items-center gap-2 font-mono text-sm font-medium tracking-[0.04em] text-ink transition-colors hover:text-accent"
          >
            <DinoMark size={28} />
            <span>
              dino web<span className="text-person">.</span>
            </span>
          </Link>
          <div className="flex items-center gap-1">
            {/* An installed app has no reload of its own, and keeps an old release until asked. */}
            <button
              type="button"
              onClick={() => window.location.reload()}
              aria-label={release.stale ? t.reloadNew : t.reload}
              title={release.stale ? t.reloadNew : t.reload}
              className={`relative grid size-8 place-items-center rounded-[6px] transition-colors active:scale-[0.96] ${
                release.stale ? "text-accent" : "text-muted hover:text-ink"
              }`}
            >
              <IconRefresh />
              {release.stale && <span className="absolute top-1 right-1 size-2 rounded-full bg-accent" aria-hidden="true" />}
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label={t.closeList}
              className="grid size-8 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
            >
              <IconClose />
            </button>
          </div>
        </div>
        <div className="flex flex-col gap-2 p-3">
          <button
            type="button"
            onClick={onNew}
            className="flex w-full items-center gap-2 rounded-[6px] border border-line-hi px-3 py-2 text-sm text-ink transition hover:border-accent hover:text-accent active:scale-[0.98]"
          >
            <IconPlus width={16} height={16} />
            {t.newChat}
          </button>
          <div role="search" className="relative">
            <IconSearch width={15} height={15} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-faint" />
            {/* 1rem on a phone: iOS zooms the page into a field with smaller text. */}
            <input
              ref={field}
              type="search"
              value={search.query}
              onChange={(e) => search.setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") search.setQuery("");
              }}
              placeholder={t.searchChats}
              aria-label={t.searchChats}
              enterKeyHint="search"
              autoComplete="off"
              className="w-full rounded-[6px] border border-line bg-inset py-1.5 pr-9 pl-8 text-base text-ink outline-none placeholder:text-faint focus:border-accent md:text-sm [&::-webkit-search-cancel-button]:appearance-none"
            />
            {search.query && (
              <button
                type="button"
                onClick={() => {
                  search.setQuery("");
                  field.current?.focus();
                }}
                aria-label={t.clearSearch}
                title={t.clearSearch}
                className="absolute top-1/2 right-1 grid size-7 -translate-y-1/2 place-items-center rounded-[6px] text-muted hover:text-ink"
              >
                <IconClose width={14} height={14} />
              </button>
            )}
          </div>
        </div>
        {search.active && <Found search={search} activeId={activeId} projects={projects} onSelect={onSelect} />}
        {/* Hidden, not unmounted, so clearing the search gives the list back as it was. */}
        <nav className={`min-h-0 flex-1 overflow-y-auto px-2 pb-4 ${search.active ? "hidden" : ""}`}>
          <div className="flex items-center justify-between px-2 pt-2 pb-2">
            <p className="kicker">{t.projects}</p>
            <button
              type="button"
              onClick={() => setAddingProject(true)}
              aria-label={t.newProject}
              title={t.newProject}
              className="-mr-1 grid size-7 place-items-center rounded-[6px] text-muted hover:bg-elev hover:text-ink"
            >
              <IconPlus width={15} height={15} />
            </button>
          </div>
          {addingProject && (
            <input
              autoFocus
              maxLength={80}
              placeholder={t.projectSubject}
              aria-label={t.projectSubject}
              onBlur={() => setAddingProject(false)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setAddingProject(false);
                if (e.key !== "Enter") return;
                const name = e.currentTarget.value.trim();
                if (!name) return;
                setAddingProject(false);
                onNewProject(name);
              }}
              className="mb-2 w-full rounded-[6px] border border-accent bg-inset px-2.5 py-1.5 text-sm text-ink outline-none placeholder:text-muted"
            />
          )}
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
                      title={p.shared_by ? `${p.name} · ${t.sharedProject(p.shared_by)}` : p.name}
                      {...dropTarget((chat) => onMove(chat, p.id), hover(p.id))}
                      aria-current={p.id === activeProject ? "page" : undefined}
                      className={`block w-full truncate rounded-[6px] border px-2.5 py-1.5 text-left text-[0.9375rem] transition-colors duration-150 ${
                        over === p.id
                          ? "border-accent bg-inset text-ink"
                          : p.id === activeProject
                            ? "border-line bg-elev text-ink"
                            : "border-transparent text-muted hover:bg-elev hover:text-ink"
                      }`}
                    >
                      {p.name}
                      {p.shared_by && <span className="label ml-1.5 normal-case tracking-normal text-faint">{t.sharedProject(p.shared_by)}</span>}
                    </button>
                    {p.id === activeProject && chats.some((c) => c.project_id === p.id) && (
                      <ul className="mt-0.5 ml-3 flex flex-col gap-0.5 border-l border-line pl-1.5">
                        {pinnedFirst(chats.filter((c) => c.project_id === p.id)).map((c) => (
                          <ChatItem
                            key={c.id}
                            chat={c}
                            active={c.id === activeId}
                            onSelect={() => onSelect(c.id)}
                            onRename={(t) => onRename(c.id, t)}
                            onDelete={() => onDelete(c.id)}
                            projects={projects}
                            onMove={(project) => onMove(c.id, project)}
                            onPin={(pinned) => onPin(c.id, pinned)}
                          />
                        ))}
                      </ul>
                    )}
                  </li>
                ))}
              </ul>
            )
          )}
          <div className="flex items-center justify-between px-2 pt-2 pb-2">
            <p className="kicker">{t.agents}</p>
            <button
              type="button"
              onClick={() => onEditAgent(null)}
              aria-label={t.agentNew}
              title={t.agentNew}
              className="-mr-1 grid size-7 place-items-center rounded-[6px] text-muted hover:bg-elev hover:text-ink"
            >
              <IconPlus width={15} height={15} />
            </button>
          </div>
          {agents.length > 0 && (
            <ul className="flex flex-col gap-0.5 pb-3">
              {agents.map((a) => (
                <li key={a.id} className="group relative">
                  <button
                    type="button"
                    onClick={() => onStartAgent(a)}
                    title={a.description || t.agentStart(a.name)}
                    aria-current={a.id === activeAgent ? "page" : undefined}
                    className={`block w-full truncate rounded-[6px] border py-1.5 pr-9 pl-2.5 text-left text-[0.9375rem] transition-colors duration-150 ${
                      a.id === activeAgent ? "border-line bg-elev text-ink" : "border-transparent text-muted hover:bg-elev hover:text-ink"
                    }`}
                  >
                    {a.avatar && <span className="mr-1.5">{a.avatar}</span>}
                    {a.name}
                  </button>
                  <button
                    type="button"
                    onClick={() => onEditAgent(a)}
                    aria-label={`${t.agentEdit}: ${a.name}`}
                    title={t.agentEdit}
                    className="absolute top-1/2 right-1 grid size-7 -translate-y-1/2 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink sm:hidden sm:group-focus-within:grid sm:group-hover:grid"
                  >
                    <IconPencil width={15} height={15} />
                  </button>
                </li>
              ))}
            </ul>
          )}
          <div {...dropTarget((chat) => onMove(chat, null), hover(""))} className={`rounded-[8px] ${over === "" ? "bg-inset ring-1 ring-accent" : ""}`}>
            <p className="kicker px-2 pt-2 pb-2">{t.chats}</p>
            {loose.length === 0 ? (
              <p className="px-2.5 pb-2 text-sm text-muted">{t.nothingYet}</p>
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
                    projects={projectsFailed ? undefined : projects}
                    onMove={projectsFailed ? undefined : (project) => onMove(c.id, project)}
                    onPin={(pinned) => onPin(c.id, pinned)}
                  />
                ))}
              </ul>
            )}
          </div>
        </nav>
        <button type="button" onClick={onFeedback} aria-haspopup="dialog" className="mx-3 my-2 shrink-0 rounded-md border border-line-hi px-3 py-2 text-sm text-ink hover:bg-elev">Нещо не е както трябва?</button>
        <HelpButton progress={help} onOpen={onHelp} />
        <Account me={me} onSignOut={onSignOut} onDeleteAccount={onDeleteAccount} onMemory={onMemory} onHelp={onHelp} release={release} />
      </aside>
    </>
  );
}

type FoundProps = { search: ChatSearch; activeId: string | null; projects: ProjectSummary[]; onSelect: (id: string) => void };

function Found({ search: { hits, pending, failed }, activeId, projects, onSelect }: FoundProps) {
  const { t, chatTitle } = useI18n();
  const status = failed ? t.searchFailed : hits.length ? t.chatsFound(hits.length) : pending ? t.searchingChats : t.nothingFound;
  return (
    <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-4" aria-busy={pending}>
      <p className="kicker px-2 pt-2 pb-2">{t.searchResults}</p>
      {/* Read out as it changes; the list speaks for itself to those who see it. */}
      <p role="status" className={hits.length ? "sr-only" : `px-2.5 text-sm ${failed ? "text-rust" : "text-muted"}`}>
        {status}
      </p>
      <ul className="flex flex-col gap-0.5">
        {hits.map((h) => {
          const project = projects.find((p) => p.id === h.project_id)?.name;
          return (
            <li key={h.id}>
              <button
                type="button"
                onClick={() => onSelect(h.id)}
                aria-current={h.id === activeId ? "page" : undefined}
                className={`block w-full rounded-[6px] border px-2.5 py-1.5 text-left transition-colors duration-150 ${
                  h.id === activeId ? "border-line bg-elev" : "border-transparent hover:bg-elev"
                }`}
              >
                <span className="block truncate text-sm text-ink">
                  {project && <span className="text-faint">{project} / </span>}
                  {h.matched === "title" ? <Marked parts={h.snippet} /> : chatTitle(h.title)}
                </span>
                {h.matched === "message" && (
                  <span className="mt-0.5 line-clamp-2 text-xs leading-snug break-words text-muted">
                    <Marked parts={h.snippet} />
                  </span>
                )}
              </button>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function Marked({ parts }: { parts: SnippetPart[] }) {
  return parts.map((p, i) =>
    p.hit ? (
      <mark key={i} className="rounded-[2px] bg-wash-blue text-accent-ink">
        {p.text}
      </mark>
    ) : (
      p.text
    ),
  );
}

// Answering the Help Dancho questions, with how far the person has got.
function HelpButton({ progress, onOpen }: { progress: HelpProgress | null; onOpen: () => void }) {
  const { t } = useI18n();
  const share = progress?.total ? (progress.answered + progress.declined) / progress.total : 0;
  const r = 9;
  const round = 2 * Math.PI * r;
  return (
    <div className="border-t border-line px-3 pt-3">
      <button
        type="button"
        onClick={onOpen}
        aria-haspopup="dialog"
        className="flex w-full items-center gap-2.5 rounded-[8px] border border-accent bg-wash-blue px-2.5 py-2 text-left text-sm text-ink transition hover:bg-accent hover:text-bg"
      >
        <svg width={22} height={22} viewBox="0 0 22 22" className="shrink-0 -rotate-90" aria-hidden="true">
          <circle cx={11} cy={11} r={r} fill="none" stroke="currentColor" strokeOpacity={0.2} strokeWidth={2.5} />
          <circle cx={11} cy={11} r={r} fill="none" stroke="currentColor" strokeWidth={2.5} strokeDasharray={round} strokeDashoffset={round * (1 - share)} strokeLinecap="round" />
        </svg>
        <span className="min-w-0 flex-1 leading-snug">{t.helpButton}</span>
        {progress && <span className="label shrink-0 opacity-70">{t.helpProgress(progress.answered + progress.declined, progress.total)}</span>}
      </button>
    </div>
  );
}

type AccountProps = { me: Me; onSignOut: () => void; onDeleteAccount: () => void; onMemory: () => void; onHelp: () => void; release: ReturnType<typeof useRelease> };

function Account({ me, onSignOut, onDeleteAccount, onMemory, onHelp, release }: AccountProps) {
  const { t } = useI18n();
  const { used, limit, images_used, images_limit } = me.usage;
  const [menu, setMenu] = useState(false);
  const box = useRef<HTMLDivElement>(null);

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

  const pick = (action: () => void) => () => {
    setMenu(false);
    action();
  };

  return (
    <div className="flex flex-col gap-2 border-t border-line px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]" aria-label={t.account}>
      <div ref={box} className="relative flex min-w-0 items-center gap-2.5">
        <button
          type="button"
          onClick={() => setMenu((m) => !m)}
          aria-haspopup="menu"
          aria-expanded={menu}
          title={t.settings}
          className="-mx-1.5 flex min-w-0 flex-1 items-center gap-2.5 rounded-[6px] px-1.5 py-1 text-left hover:bg-elev"
        >
          <span className="grid size-6 shrink-0 place-items-center rounded-full bg-inset font-mono text-[0.75rem] text-ink">
            {me.name.slice(0, 1).toUpperCase()}
          </span>
          <span className="min-w-0 flex-1 truncate text-sm text-ink">{me.name}</span>
        </button>
        {me.username && (
          <button type="button" onClick={onSignOut} className="label shrink-0 text-muted hover:text-ink">
            {t.signOut}
          </button>
        )}
        {menu && (
          <div
            role="menu"
            aria-label={t.settings}
            className="absolute bottom-full left-0 z-50 mb-2 flex w-full flex-col gap-0.5 rounded-[10px] border border-line-hi bg-elev p-1.5 shadow-lg shadow-black/20"
          >
            <TextSizePicker />
            <div className="flex items-center justify-between gap-2 px-2.5 pb-1.5">
              <p className="label text-muted">{t.language}</p>
              <LangToggle />
            </div>
            <div className="my-1 border-t border-line" />
            <button type="button" role="menuitem" onClick={pick(onMemory)} aria-haspopup="dialog" className={ITEM}>
              {t.memory}
            </button>
            <button type="button" role="menuitem" onClick={pick(onHelp)} aria-haspopup="dialog" className={ITEM}>
              {t.helpTitle}
            </button>
            <InstallButton className={ITEM} />
            <Link href="/chorus" role="menuitem" onClick={() => setMenu(false)} className={ITEM}>
              {t.chorus}
            </Link>
            {me.admin && (
              <Link href="/admin" role="menuitem" onClick={() => setMenu(false)} className={ITEM}>
                {t.admin}
              </Link>
            )}
            <button type="button" role="menuitem" onClick={pick(onDeleteAccount)} className={`${ITEM} hover:text-rust`}>
              {t.deleteAccount}
            </button>
          </div>
        )}
      </div>
      <p className={`label ${used >= limit ? "text-rust" : "text-muted"}`}>
        {limit < 4_000_000_000 ? t.usage(used, limit) : t.footer}
      </p>
      {images_limit !== undefined && images_limit < 4_000_000_000 && (
        <p className={`label -mt-1.5 ${(images_used ?? 0) >= images_limit ? "text-rust" : "text-muted"}`}>
          {t.imageUsage(images_used ?? 0, images_limit)}
        </p>
      )}
      <Version server={release.server} stale={release.stale} />
    </div>
  );
}

const ITEM = "block w-full rounded-[6px] px-2.5 py-1.5 text-left text-sm text-ink hover:bg-inset";

function TextSizePicker() {
  const { t } = useI18n();
  const [size, setSize] = useTextSize();
  return (
    <div className="flex flex-col gap-1.5 px-2.5 pt-1 pb-1.5">
      <p className="label text-muted">{t.textSize}</p>
      <div role="radiogroup" aria-label={t.textSize} className="flex rounded-[6px] border border-line-hi p-0.5">
        {TEXT_SIZES.map((s) => {
          const on = s === size;
          return (
            <button
              key={s}
              type="button"
              role="radio"
              aria-checked={on}
              onClick={() => setSize(s)}
              className={`flex-1 rounded-[4px] px-1 py-1 text-xs transition-colors ${on ? "bg-inset text-ink" : "text-muted hover:text-ink"}`}
            >
              {t.textSizes[s]}
            </button>
          );
        })}
      </div>
    </div>
  );
}

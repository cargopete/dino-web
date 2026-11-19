"use client";

import { useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { DOCUMENT_ACCEPT, kindOf, MAX_PROJECT_FILE_BYTES } from "@/lib/files";
import { useI18n, type Strings } from "@/lib/i18n";
import { uploadProjectFile } from "@/lib/upload";
import type { ChatSummary, Model, Project, ProjectFile, ProjectSummary } from "@/lib/types";
import { ChatItem, pinnedFirst } from "./ChatItem";
import { ProjectSearch } from "./ProjectSearch";
import { ProjectSettings } from "./ProjectSettings";
import { StudyPanel } from "./StudyPanel";
import { IconClose, IconPage, IconPencil, IconPlus, IconTrash } from "./Icons";

const LIMIT = 12000;
const ACCEPT = DOCUMENT_ACCEPT;

type Pending = { key: number; name: string; progress: number; error?: string };

const inflight = (status: string) => status === "queued" || status === "reading" || status === "indexing";

function fileSummary(file: ProjectFile, t: Strings): string {
  const bits: string[] = [];
  if (file.pages && file.pages > 0) {
    const kind = file.media_type.includes("presentation")
      ? t.fileSlides(file.pages)
      : file.media_type.includes("sheet") || file.media_type.includes("excel") || file.media_type === "text/csv"
        ? t.fileSheets(file.pages)
        : t.filePages(file.pages);
    bits.push(kind);
  }
  if (file.ocr_pages > 0) bits.push(t.fileOcr(file.ocr_pages));
  if (file.empty_pages > 0) bits.push(t.fileEmpty(file.empty_pages));
  if (file.status === "ready") bits.push(t.fileChars(file.chars));
  if (file.status === "ready" && file.in_context !== undefined) bits.push(file.in_context ? t.fileInContext : t.fileSearched);
  return bits.join(" · ");
}

// Keyed by project in the parent, so moving to another one starts afresh.
type Props = {
  id: string;
  // Just made: open with the name ready to be typed.
  naming: boolean;
  onNamed: () => void;
  chats: ChatSummary[];
  onOpenChat: (id: string) => void;
  onRenameChat: (id: string, title: string) => void;
  onDeleteChat: (id: string) => void;
  projects: ProjectSummary[];
  onMoveChat: (id: string, project: string | null) => void;
  onPinChat: (id: string, pinned: boolean) => void;
  onChanged: (project: ProjectSummary) => void;
  models: Model[];
  // Sends a starter question, which opens a chat in the project.
  onStart: (prompt: string) => void;
  // `kept` when its chats were moved out instead of deleted with it.
  onDeleted: (kept: boolean) => void;
};

export function ProjectView({ id, naming, onNamed, chats, onOpenChat, onRenameChat, onDeleteChat, projects, onMoveChat, onPinChat, onChanged, models, onStart, onDeleted }: Props) {
  const { t, chatTitle } = useI18n();
  const [project, setProject] = useState<Project | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [editingName, setEditingName] = useState(naming);
  const [draft, setDraft] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [pending, setPending] = useState<Pending[]>([]);
  const [over, setOver] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [order, setOrder] = useState<"recent" | "title">("recent");
  const picker = useRef<HTMLInputElement>(null);
  const seq = useRef(0);
  const reading = project?.files.some((file) => inflight(file.status)) ?? false;

  useEffect(() => {
    api.projects.get(id).then(setProject, (e: Error) => setFailed(e.message));
  }, [id]);

  useEffect(() => {
    if (!reading) return;
    const timer = window.setInterval(() => {
      api.projects.get(id).then(
        (next) => {
          setProject(next);
          onChanged(next);
        },
        () => {},
      );
    }, 2000);
    return () => window.clearInterval(timer);
  }, [id, reading, onChanged]);

  if (!project) {
    return failed ? (
      <div className="mx-auto w-full max-w-3xl flex-1 px-6 py-10">
        <p className="kicker mb-2">{t.projectUnavailable}</p>
        <p className="text-muted">{failed}</p>
      </div>
    ) : (
      <div className="flex-1" aria-busy="true" />
    );
  }

  const update = (next: Project) => {
    setProject(next);
    onChanged(next);
  };
  const reason = (e: unknown) => (e instanceof ApiError && e.code && t.projectFileErrors[e.code]) || (e as Error).message;

  const stopNaming = () => {
    setEditingName(false);
    if (naming) onNamed();
  };

  const rename = async (value: string) => {
    stopNaming();
    const name = value.trim();
    if (!name || name === project.name) return;
    try {
      update(await api.projects.update(id, { name }));
    } catch (e) {
      setProblem((e as Error).message);
    }
  };

  const value = draft ?? project.instructions;
  const save = async () => {
    setSaving(true);
    setNote(null);
    try {
      const sent = value;
      update(await api.projects.update(id, { instructions: sent }));
      // Anything typed while it saved stays a draft.
      setDraft((d) => (d === sent ? null : d));
      setNote(t.saved);
    } catch (e) {
      setNote(e instanceof ApiError && e.code === "too_long" ? t.instructionsTooLong : t.notSaved);
    } finally {
      setSaving(false);
    }
  };

  // A few at a time. Each one uploads with a bar, then the server reads it
  // after the request has returned, so the page can be closed.
  const add = async (files: File[]) => {
    const queue = [...files];
    const one = async (file: File) => {
      const key = ++seq.current;
      const fail = (error: string) => setPending((ps) => ps.map((p) => (p.key === key ? { ...p, error } : p)));
      setPending((ps) => [...ps, { key, name: file.name, progress: 0 }]);
      const kind = kindOf(file.type, file.name);
      if (!kind) {
        fail(t.projectFileErrors.not_supported);
        return;
      }
      if (file.size > MAX_PROJECT_FILE_BYTES) {
        fail(t.projectFileErrors.too_large);
        return;
      }
      try {
        const upload = await uploadProjectFile(file, (ratio) => {
          const progress = Math.round(ratio * 100);
          setPending((ps) => ps.map((p) => (p.key === key ? { ...p, progress } : p)));
        });
        await api.projects.addFile(id, upload.id);
        setPending((ps) => ps.filter((p) => p.key !== key));
        update(await api.projects.get(id));
      } catch (e) {
        fail(reason(e));
      }
    };
    const workers = Array.from({ length: Math.min(3, queue.length) }, async () => {
      for (;;) {
        const file = queue.shift();
        if (!file) return;
        await one(file);
      }
    });
    await Promise.all(workers);
  };

  const retry = async (file: string) => {
    try {
      await api.projects.retryFile(id, file);
      update(await api.projects.get(id));
    } catch (e) {
      setProblem(reason(e));
    }
  };

  const removeFile = async (file: string) => {
    try {
      await api.projects.removeFile(id, file);
      update(await api.projects.get(id));
    } catch (e) {
      setProblem(reason(e));
    }
  };

  const remove = async (keepChats: boolean) => {
    setDeleting(false);
    try {
      await api.projects.remove(id, keepChats);
      onDeleted(keepChats);
    } catch (e) {
      setProblem((e as Error).message);
    }
  };
  const askRemove = () => {
    if (chats.length) setDeleting(true);
    else if (window.confirm(t.confirmDeleteProject(project.name))) void remove(false);
  };
  const listed = pinnedFirst(
    order === "title" ? [...chats].sort((a, b) => chatTitle(a.title).localeCompare(chatTitle(b.title), undefined, { sensitivity: "base" })) : chats,
  );

  const button =
    "rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";
  const icon = "grid size-8 shrink-0 place-items-center rounded-[6px] text-muted hover:bg-inset";

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="rise mx-auto flex w-full max-w-3xl flex-col gap-9 px-4 py-8 sm:px-6">
        <div>
          <p className="kicker mb-2">{t.project}</p>
          {editingName ? (
            <input
              autoFocus
              defaultValue={project.name}
              maxLength={80}
              aria-label={t.projectName}
              onFocus={(e) => e.currentTarget.select()}
              onBlur={(e) => void rename(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
                if (e.key === "Escape") stopNaming();
              }}
              className="w-full rounded-[6px] border border-accent bg-inset px-2.5 py-1 text-[clamp(1.4rem,4vw,1.9rem)] font-semibold tracking-[-0.03em] text-ink outline-none"
            />
          ) : (
            <div className="flex items-start gap-1">
              <h1 className="min-w-0 flex-1 text-[clamp(1.4rem,4vw,1.9rem)] leading-[1.2] font-semibold tracking-[-0.03em] break-words">
                {project.name}
              </h1>
              <button type="button" onClick={() => setEditingName(true)} aria-label={`${t.rename}: ${project.name}`} title={t.rename} className={`${icon} hover:text-ink`}>
                <IconPencil width={16} height={16} />
              </button>
              <button type="button" onClick={askRemove} aria-label={t.deleteProject} title={t.deleteProject} className={`${icon} hover:text-rust`}>
                <IconTrash width={16} height={16} />
              </button>
            </div>
          )}
          {deleting && (
            <div role="alertdialog" aria-label={t.deleteProject} className="mt-3 rounded-[10px] border border-line-hi bg-elev px-3.5 py-3 text-sm">
              <p className="text-ink">{t.deleteProjectChats(project.name, chats.length)}</p>
              <div className="mt-3 flex flex-wrap gap-2">
                <button type="button" autoFocus onClick={() => void remove(true)} className={button}>
                  {t.keepChats}
                </button>
                <button type="button" onClick={() => void remove(false)} className={`${button} hover:border-rust hover:text-rust`}>
                  {t.deleteChatsToo}
                </button>
                <button type="button" onClick={() => setDeleting(false)} className="label px-2 text-muted hover:text-ink">
                  {t.cancel}
                </button>
              </div>
            </div>
          )}
          {problem && (
            <p role="alert" className="mt-3 flex items-center gap-3 text-sm">
              <span className="label text-rust">{t.error}</span>
              <span className="min-w-0 flex-1 text-muted">{problem}</span>
              <button type="button" onClick={() => setProblem(null)} className="label text-muted hover:text-ink">
                {t.dismiss}
              </button>
            </p>
          )}
        </div>

        {project.description && <p className="-mt-6 text-sm text-muted">{project.description}</p>}

        {project.starters.length > 0 && (
          <section aria-label={t.projectStart}>
            <ul className="flex flex-wrap gap-2">
              {project.starters.map((s) => (
                <li key={s}>
                  <button type="button" onClick={() => onStart(s)} className="rounded-full border border-line bg-elev px-3 py-1.5 text-left text-sm text-ink transition hover:border-accent hover:text-accent">
                    {s}
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        <ProjectSearch project={id} onOpenChat={onOpenChat} />

        <StudyPanel project={id} />

        <section aria-labelledby="project-instructions">
          <h2 id="project-instructions" className="kicker">
            {t.projectInstructions}
          </h2>
          <p className="mt-1 text-sm text-muted">{t.projectInstructionsLead}</p>
          <textarea
            value={value}
            maxLength={LIMIT}
            rows={4}
            aria-labelledby="project-instructions"
            placeholder={t.projectInstructionsEmpty}
            onChange={(e) => {
              setDraft(e.target.value);
              setNote(null);
            }}
            className="mt-3 min-h-28 w-full resize-y rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm leading-relaxed text-ink outline-none placeholder:text-faint focus:border-accent focus-visible:outline-none"
          />
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <span className={`label mr-auto ${value.length >= LIMIT ? "text-rust" : "text-faint"}`}>{t.instructionsCount(value.length)}</span>
            {note && (
              <span role="status" className="label text-faint">
                {note}
              </span>
            )}
            <button type="button" onClick={() => void save()} disabled={saving || draft === null} className={button}>
              {t.save}
            </button>
          </div>
        </section>

        <ProjectSettings project={project} models={models} onSaved={update} />

        <section aria-labelledby="project-files">
          <div className="flex items-center justify-between gap-3">
            <h2 id="project-files" className="kicker">
              {t.projectFiles}
            </h2>
            <button type="button" onClick={() => picker.current?.click()} className={`${button} flex items-center gap-1.5`}>
              <IconPlus width={14} height={14} />
              {t.addFiles}
            </button>
            <input
              ref={picker}
              type="file"
              multiple
              accept={ACCEPT}
              hidden
              onChange={(e) => {
                const files = Array.from(e.target.files ?? []);
                e.target.value = "";
                void add(files);
              }}
            />
          </div>
          <p className="mt-1 text-sm text-muted">
            {t.projectFilesLead} {t.projectUsage(project.used.files, project.limits.files, project.used.chars, project.limits.chars)}
            {project.files.some((f) => f.status === "ready") && <> {project.mode === "whole"
                  ? t.projectWhole
                  : project.mode === "search"
                    ? t.projectSearch
                    : t.projectMixed(project.in_context.files, project.in_context.chars, project.searched.files, project.searched.chars)}</>}
            {project.files.some((f) => inflight(f.status)) && <> {t.projectWhileReading}</>}
          </p>
          <div
            onDragOver={(e) => {
              e.preventDefault();
              setOver(true);
            }}
            onDragLeave={() => setOver(false)}
            onDrop={(e) => {
              e.preventDefault();
              setOver(false);
              void add(Array.from(e.dataTransfer.files));
            }}
            className={`mt-3 rounded-[8px] ${over ? "bg-inset ring-1 ring-accent" : ""}`}
          >
            {over && <p className="px-3 pt-2 text-sm text-accent">{t.dropFiles}</p>}
            {project.files.length === 0 && pending.length === 0 ? (
              <p className="px-1 text-sm text-faint">{t.projectNoFiles}</p>
            ) : (
              <ul className="flex flex-col gap-1.5">
                {project.files.map((f) => {
                  const summary = fileSummary(f, t);
                  const failed = f.status === "failed";
                  const live = inflight(f.status);
                  const label = failed
                    ? `${t.fileNotAdded}: ${f.error_code && t.projectFileErrors[f.error_code] ? t.projectFileErrors[f.error_code] : f.error || t.projectFileErrors.unreadable}`
                    : f.status === "queued"
                      ? t.fileQueued
                      : f.status === "indexing"
                        ? t.fileIndexing
                        : f.status === "reading"
                          ? t.fileReading(f.read_pages, f.pages)
                          : summary;
                  return (
                    <li key={f.id} className="rounded-[8px] border border-line bg-elev px-3 py-1.5 text-sm">
                      <div className="flex min-w-0 items-center gap-2.5">
                        <IconPage width={15} height={15} className="shrink-0 text-faint" />
                        {f.status === "ready" ? (
                          <a href={f.url} className="min-w-0 flex-1 truncate text-ink hover:text-accent">
                            {f.name}
                          </a>
                        ) : (
                          <span className="min-w-0 flex-1 truncate text-ink">{f.name}</span>
                        )}
                        {live && (
                          <span className="label shrink-0 normal-case tracking-normal text-muted" role="status">
                            {label}
                          </span>
                        )}
                        {failed && (
                          <button type="button" onClick={() => void retry(f.id)} className="label shrink-0 text-accent hover:underline">
                            {t.fileRetry}
                          </button>
                        )}
                        <button type="button" onClick={() => void removeFile(f.id)} aria-label={`${t.removeFile}: ${f.name}`} title={t.removeFile} className={`${icon} size-7 hover:text-rust`}>
                          <IconClose width={14} height={14} />
                        </button>
                      </div>
                      {live && (
                        <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-inset" aria-hidden="true">
                          <div className="h-full bg-accent transition-[width]" style={{ width: `${Math.max(4, f.progress)}%` }} />
                        </div>
                      )}
                      {failed && (
                        <p className="mt-0.5 truncate text-xs text-rust" title={label}>
                          {label}
                        </p>
                      )}
                      {f.status === "ready" && summary && <p className="mt-0.5 truncate text-xs text-faint">{summary}</p>}
                    </li>
                  );
                })}
                {pending.map((p) => (
                  <li key={`pending-${p.key}`} className="rounded-[8px] border border-line px-3 py-1.5 text-sm text-muted">
                    <div className="flex min-w-0 items-center gap-2.5">
                      <IconPage width={15} height={15} className="shrink-0 text-faint" />
                      <span className="min-w-0 flex-1 truncate">{p.name}</span>
                      {p.error ? (
                        <>
                          <span className="label max-w-[55%] truncate normal-case tracking-normal text-rust" title={p.error}>
                            {t.fileNotAdded}: {p.error}
                          </span>
                          <button type="button" onClick={() => setPending((ps) => ps.filter((x) => x.key !== p.key))} aria-label={t.dismiss} className={`${icon} size-7 hover:text-ink`}>
                            <IconClose width={14} height={14} />
                          </button>
                        </>
                      ) : (
                        <span className="label shrink-0 normal-case tracking-normal" role="status">
                          {t.fileUploading(p.progress)}
                        </span>
                      )}
                    </div>
                    {!p.error && (
                      <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-inset" aria-hidden="true">
                        <div className="h-full bg-accent transition-[width]" style={{ width: `${Math.max(4, p.progress)}%` }} />
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        <section aria-labelledby="project-chats">
          <div className="flex items-center justify-between gap-3">
            <h2 id="project-chats" className="kicker">
              {t.projectChats}
            </h2>
            {chats.length > 1 && (
              <div role="radiogroup" aria-label={t.sortChats} className="flex rounded-[6px] border border-line-hi p-0.5">
                {(["recent", "title"] as const).map((o) => (
                  <button
                    key={o}
                    type="button"
                    role="radio"
                    aria-checked={order === o}
                    onClick={() => setOrder(o)}
                    className={`rounded-[4px] px-2 py-0.5 text-xs transition-colors ${order === o ? "bg-inset text-ink" : "text-muted hover:text-ink"}`}
                  >
                    {o === "recent" ? t.sortRecent : t.sortTitle}
                  </button>
                ))}
              </div>
            )}
          </div>
          {chats.length ? (
            <ul className="mt-2 -mx-2.5 flex flex-col gap-0.5">
              {listed.map((c) => (
                <ChatItem
                  key={c.id}
                  chat={c}
                  active={false}
                  onSelect={() => onOpenChat(c.id)}
                  onRename={(title) => onRenameChat(c.id, title)}
                  onDelete={() => onDeleteChat(c.id)}
                  projects={projects}
                  onMove={(project) => onMoveChat(c.id, project)}
                  onPin={(pinned) => onPinChat(c.id, pinned)}
                />
              ))}
            </ul>
          ) : (
            <p className="mt-2 text-sm text-faint">{t.projectNoChats}</p>
          )}
        </section>
      </div>
    </div>
  );
}

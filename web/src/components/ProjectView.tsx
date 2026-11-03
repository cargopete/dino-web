"use client";

import { useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { kindOf, MAX_FILE_BYTES } from "@/lib/files";
import { useI18n } from "@/lib/i18n";
import type { ChatSummary, Project, ProjectSummary } from "@/lib/types";
import { ChatItem } from "./ChatItem";
import { IconClose, IconPage, IconPencil, IconPlus, IconTrash } from "./Icons";

const LIMIT = 4000;
const ACCEPT = ".pdf,.docx,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document";

type Pending = { key: number; name: string; error?: string };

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
  onChanged: (project: ProjectSummary) => void;
  onDeleted: () => void;
};

export function ProjectView({ id, naming, onNamed, chats, onOpenChat, onRenameChat, onDeleteChat, onChanged, onDeleted }: Props) {
  const { t } = useI18n();
  const [project, setProject] = useState<Project | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [editingName, setEditingName] = useState(naming);
  const [draft, setDraft] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [pending, setPending] = useState<Pending[]>([]);
  const picker = useRef<HTMLInputElement>(null);
  const seq = useRef(0);

  useEffect(() => {
    api.projects.get(id).then(setProject, (e: Error) => setFailed(e.message));
  }, [id]);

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

  // One at a time, so the server's limits are met in the order chosen.
  const add = async (files: File[]) => {
    for (const file of files) {
      const key = ++seq.current;
      const fail = (error: string) => setPending((ps) => ps.map((p) => (p.key === key ? { ...p, error } : p)));
      setPending((ps) => [...ps, { key, name: file.name }]);
      const kind = kindOf(file.type, file.name);
      if (kind !== "PDF" && kind !== "DOCX") {
        fail(t.projectFileErrors.not_supported);
        continue;
      }
      if (file.size > MAX_FILE_BYTES) {
        fail(t.projectFileErrors.too_large);
        continue;
      }
      try {
        const upload = await api.uploadFile(file);
        await api.projects.addFile(id, upload.id);
        setPending((ps) => ps.filter((p) => p.key !== key));
        update(await api.projects.get(id));
      } catch (e) {
        fail(reason(e));
      }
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

  const remove = async () => {
    if (!window.confirm(t.confirmDeleteProject(project.name))) return;
    try {
      await api.projects.remove(id);
      onDeleted();
    } catch (e) {
      setProblem((e as Error).message);
    }
  };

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
              <button type="button" onClick={() => void remove()} aria-label={t.deleteProject} title={t.deleteProject} className={`${icon} hover:text-rust`}>
                <IconTrash width={16} height={16} />
              </button>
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
            {t.projectFilesLead}
            {project.files.length > 0 && <> {project.mode === "whole" ? t.projectWhole : t.projectSearch}</>}
          </p>
          {project.files.length === 0 && pending.length === 0 ? (
            <p className="mt-3 text-sm text-faint">{t.projectNoFiles}</p>
          ) : (
            <ul className="mt-3 flex flex-col gap-1.5">
              {project.files.map((f) => (
                <li key={f.id} className="flex min-w-0 items-center gap-2.5 rounded-[8px] border border-line bg-elev py-1.5 pr-1.5 pl-3 text-sm">
                  <IconPage width={15} height={15} className="shrink-0 text-faint" />
                  <a href={f.url} className="min-w-0 flex-1 truncate text-ink hover:text-accent">
                    {f.name}
                  </a>
                  <button type="button" onClick={() => void removeFile(f.id)} aria-label={`${t.removeFile}: ${f.name}`} title={t.removeFile} className={`${icon} size-7 hover:text-rust`}>
                    <IconClose width={14} height={14} />
                  </button>
                </li>
              ))}
              {pending.map((p) => (
                <li key={`pending-${p.key}`} className="flex min-w-0 items-center gap-2.5 rounded-[8px] border border-line py-1.5 pr-1.5 pl-3 text-sm text-muted">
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
                    <span className="flex size-7 items-center justify-center" role="status" aria-label={t.uploading}>
                      <span className="pulse size-1.5 rounded-full bg-rust" />
                    </span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>

        <section aria-labelledby="project-chats">
          <h2 id="project-chats" className="kicker">
            {t.projectChats}
          </h2>
          {chats.length ? (
            <ul className="mt-2 -mx-2.5 flex flex-col gap-0.5">
              {chats.map((c) => (
                <ChatItem
                  key={c.id}
                  chat={c}
                  active={false}
                  onSelect={() => onOpenChat(c.id)}
                  onRename={(title) => onRenameChat(c.id, title)}
                  onDelete={() => onDeleteChat(c.id)}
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

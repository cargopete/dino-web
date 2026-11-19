"use client";

import { useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { DOCUMENT_ACCEPT, isPhoto, isRecording, kindOf, MAX_PROJECT_FILE_BYTES, PHOTO_TYPES, RECORDING_ACCEPT } from "@/lib/files";
import { useI18n, type Strings } from "@/lib/i18n";
import { type Dropped, dropped, isZip, nameFor, picked } from "@/lib/dropped";
import { isPlaceholderName, nameFromUpload } from "@/lib/projectName";
import { uploadProjectFile } from "@/lib/upload";
import type { ChatSummary, GoogleStatus, Model, Project, ProjectFile, ProjectRole, ProjectSummary } from "@/lib/types";
import { pickDriveFiles } from "@/lib/drive";
import { ChatItem, pinnedFirst } from "./ChatItem";
import { FilePreview } from "./FilePreview";
import { ProjectSearch } from "./ProjectSearch";
import { ProjectSettings } from "./ProjectSettings";
import { StudyPanel } from "./StudyPanel";
import { IconChevron, IconClose, IconDownload, IconPage, IconPencil, IconPlus, IconTrash } from "./Icons";

const LIMIT = 12000;
const ACCEPT = [DOCUMENT_ACCEPT, ...PHOTO_TYPES, RECORDING_ACCEPT, ".zip", "application/zip"].join(",");

type Pending = { key: number; name: string; progress: number; error?: string };
// Files added together, for one line of how many are ready. `lost` never reached the server.
type Batch = { added: string[]; lost: number; skipped: string[] };
type Sort = "added" | "name" | "size";

// Past this many files the list gets a filter, a sort and bulk removal.
const MANY = 6;

const inflight = (status: string) => status === "queued" || status === "reading" || status === "indexing";

const hostOf = (url: string) => {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
};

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
  if (file.origin_url) bits.push(t.fileFrom(hostOf(file.origin_url)));
  if (file.pinned && file.enabled) bits.push(t.filePinned);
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
  const { t, chatTitle, lang } = useI18n();
  const [project, setProject] = useState<Project | null>(null);
  const [google, setGoogle] = useState<GoogleStatus | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [editingName, setEditingName] = useState(naming);
  const [draft, setDraft] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [pasting, setPasting] = useState<{ title: string; text: string; file?: string } | null>(null);
  const [pending, setPending] = useState<Pending[]>([]);
  const [over, setOver] = useState(false);
  const [batch, setBatch] = useState<Batch | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [previewing, setPreviewing] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [sort, setSort] = useState<Sort>("added");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [link, setLink] = useState("");
  const [linking, setLinking] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [order, setOrder] = useState<"recent" | "title">("recent");
  const picker = useRef<HTMLInputElement>(null);
  const folderPicker = useRef<HTMLInputElement>(null);
  const nameField = useRef<HTMLInputElement>(null);
  const replacer = useRef<HTMLInputElement>(null);
  const replacing = useRef<string | null>(null);
  const seq = useRef(0);
  const reading = (project?.files.some((file) => inflight(file.status)) || project?.folders.some((folder) => folder.syncing)) ?? false;

  useEffect(() => {
    api.projects.get(id).then(setProject, (e: Error) => setFailed(e.message));
  }, [id]);

  useEffect(() => {
    api.google.status().then(setGoogle, () => {});
  }, []);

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
  // after the request has returned, so the page can be closed. A .zip is
  // unpacked by the server, and a folder's files keep their folder as a tag.
  const add = async (items: Dropped[]) => {
    // A new subject takes the folder's name, or else the first file's, unless one was typed.
    const suggested = nameFromUpload(items);
    const untyped = !editingName || nameField.current?.value.trim() === project.name;
    if (owner && suggested && !project.files.length && isPlaceholderName(project.name) && untyped) await rename(suggested);
    const queue = [...items];
    const taken = new Set(project.files.map((f) => f.name.toLowerCase()));
    const track = (change: (b: Batch) => Batch) => setBatch((b) => (b ? change(b) : b));
    setBatch(items.length > 1 || items.some((i) => isZip(i.file.name)) ? { added: [], lost: 0, skipped: [] } : null);
    const one = async ({ file, tag }: Dropped) => {
      const key = ++seq.current;
      const fail = (error: string) => {
        setPending((ps) => ps.map((p) => (p.key === key ? { ...p, error } : p)));
        track((b) => ({ ...b, lost: b.lost + 1 }));
      };
      setPending((ps) => [...ps, { key, name: tag ? `${tag}/${file.name}` : file.name, progress: 0 }]);
      const zip = isZip(file.name);
      if (!zip && !kindOf(file.type, file.name) && !isPhoto(file) && !isRecording(file)) {
        fail(t.projectFileErrors.not_supported);
        return;
      }
      if (file.size > MAX_PROJECT_FILE_BYTES) {
        fail(t.projectFileErrors.too_large);
        return;
      }
      let name = file.name;
      let same: ProjectFile | undefined;
      if (!zip) {
        const free = nameFor(file.name, tag, taken);
        if (free) {
          name = free;
          taken.add(free.toLowerCase());
        } else {
          same = project.files.find((f) => f.name.toLowerCase() === file.name.toLowerCase());
          if (same && !window.confirm(t.fileReplaceConfirm(same.name))) {
            setPending((ps) => ps.filter((p) => p.key !== key));
            return;
          }
        }
      }
      try {
        const upload = await uploadProjectFile(
          file,
          (ratio) => {
            const progress = Math.round(ratio * 100);
            setPending((ps) => ps.map((p) => (p.key === key ? { ...p, progress } : p)));
          },
          name,
        );
        if (zip) {
          const { added, skipped } = await api.projects.unzip(id, upload.id);
          const why = (code: string) => t.projectFileErrors[code] ?? code;
          track((b) => ({ ...b, added: [...b.added, ...added.map((f) => f.id)], skipped: [...b.skipped, ...skipped.map((s) => `${s.name}: ${why(s.code)}`)] }));
        } else {
          const added = same ? await api.projects.replaceFile(id, same.id, upload.id) : await api.projects.addFile(id, upload.id, tag);
          track((b) => ({ ...b, added: [...b.added, added.id] }));
        }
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

  const addNote = async () => {
    if (!pasting?.text.trim()) return;
    try {
      if (pasting.file) {
        const next = await api.projects.editNote(id, pasting.file, pasting.title, pasting.text);
        setOpen(next.id);
      } else {
        const title = pasting.title.trim();
        const untyped = !editingName || nameField.current?.value.trim() === project.name;
        if (owner && untyped && title && !project.files.length && isPlaceholderName(project.name) && !isPlaceholderName(title)) await rename(title);
        await api.projects.addNote(id, pasting.title, pasting.text);
      }
      setPasting(null);
      update(await api.projects.get(id));
    } catch (e) {
      setProblem(reason(e));
    }
  };

  // The stored Markdown, not the read text, so editing changes only what was typed.
  const editNote = async (file: ProjectFile) => {
    try {
      const response = await fetch(file.url, { credentials: "include" });
      if (!response.ok) throw new Error(response.statusText);
      setPasting({ title: file.name.replace(/\.md$/i, ""), text: await response.text(), file: file.id });
    } catch (e) {
      setProblem(reason(e));
    }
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

  const addLink = async () => {
    setLinking(true);
    try {
      await api.projects.addSource(id, link.trim());
      setLink("");
      update(await api.projects.get(id));
    } catch (e) {
      const known = e instanceof ApiError && e.code ? t.linkErrors[e.code] : undefined;
      setProblem(known ? `${known} ${(e as Error).message}` : (e as Error).message);
    } finally {
      setLinking(false);
    }
  };

  // Not connected yet, the page goes to Google's consent screen and comes back.
  const addFromDrive = async () => {
    if (!google?.available) return;
    if (!google.connected) {
      window.location.href = api.google.connectUrl;
      return;
    }
    setLinking(true);
    try {
      const { access_token } = await api.google.token();
      const picked = await pickDriveFiles({ token: access_token, apiKey: google.picker_key ?? "", appId: google.app_id ?? "", locale: lang });
      for (const doc of picked) {
        try {
          await api.projects.addDriveFile(id, doc.id);
        } catch (e) {
          setProblem(`${doc.name}: ${reason(e)}`);
        }
      }
      update(await api.projects.get(id));
    } catch (e) {
      if (e instanceof ApiError && e.code === "not_connected") setGoogle({ ...google, connected: false });
      setProblem(reason(e));
    } finally {
      setLinking(false);
    }
  };

  const disconnectGoogle = async () => {
    if (!window.confirm(t.googleDisconnectConfirm)) return;
    try {
      await api.google.disconnect();
      setGoogle(google && { ...google, connected: false });
    } catch (e) {
      setProblem(reason(e));
    }
  };

  const removeSelected = async () => {
    const ids = [...selected];
    if (!ids.length || !window.confirm(t.confirmRemoveFiles(ids.length))) return;
    try {
      for (const file of ids) await api.projects.removeFile(id, file);
    } catch (e) {
      setProblem(reason(e));
    }
    setSelected(new Set());
    update(await api.projects.get(id));
  };

  // The project again after a change, as its mode and usage follow from the files.
  const changeFile = async (run: () => Promise<unknown>) => {
    try {
      await run();
      update(await api.projects.get(id));
    } catch (e) {
      setProblem(reason(e));
    }
  };

  const replace = async (target: string, file: File) => {
    if (!kindOf(file.type, file.name) && !isPhoto(file) && !isRecording(file)) {
      setProblem(t.projectFileErrors.not_supported);
      return;
    }
    if (file.size > MAX_PROJECT_FILE_BYTES) {
      setProblem(t.projectFileErrors.too_large);
      return;
    }
    await changeFile(async () => {
      const upload = await uploadProjectFile(file, () => {});
      const next = await api.projects.replaceFile(id, target, upload.id);
      setOpen(next.id);
    });
  };

  const q = filter.trim().toLowerCase();
  const many = project.files.length > MANY;
  const shownFiles = project.files
    .filter((f) => !q || f.name.toLowerCase().includes(q) || f.description.toLowerCase().includes(q))
    .sort((a, b) => (sort === "name" ? a.name.localeCompare(b.name) : sort === "size" ? b.chars - a.chars : 0));
  const toggle = (file: string) =>
    setSelected((s) => {
      const next = new Set(s);
      if (next.has(file)) next.delete(file);
      else next.add(file);
      return next;
    });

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
  const owner = project.role === "owner";
  const editor = owner || project.role === "editor";
  const leave = async () => {
    if (!window.confirm(t.confirmLeaveProject(project.name))) return;
    try {
      await api.projects.removeMember(id, "me");
      onDeleted(true);
    } catch (e) {
      setProblem((e as Error).message);
    }
  };
  const listed = pinnedFirst(
    order === "title" ? [...chats].sort((a, b) => chatTitle(a.title).localeCompare(chatTitle(b.title), undefined, { sensitivity: "base" })) : chats,
  );

  const button =
    "rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";
  const icon = "grid size-8 shrink-0 place-items-center rounded-[6px] text-muted hover:bg-inset";
  // Nothing to talk about yet, so adding the subject's material comes first.
  const filesFirst = chats.length === 0;
  const filesSection = (
    <section aria-labelledby="project-files">
      <div className="flex items-center justify-between gap-3">
        <h2 id="project-files" className="kicker">
          {t.projectFiles}
        </h2>
        {editor && (
        <div className="flex items-center gap-2">
          <button type="button" onClick={() => setPasting((p) => (p ? null : { title: "", text: "" }))} className={button}>
            {t.pasteText}
          </button>
          <button type="button" onClick={() => folderPicker.current?.click()} className={button}>
            {t.addFolder}
          </button>
          <button type="button" onClick={() => picker.current?.click()} className={`${button} flex items-center gap-1.5`}>
            <IconPlus width={14} height={14} />
            {t.addFiles}
          </button>
        </div>
        )}
        <input
          ref={picker}
          type="file"
          multiple
          accept={ACCEPT}
          hidden
          onChange={(e) => {
            const files = picked(e.target.files ?? []);
            e.target.value = "";
            void add(files);
          }}
        />
        <input
          ref={folderPicker}
          type="file"
          hidden
          {...{ webkitdirectory: "" }}
          onChange={(e) => {
            const files = picked(e.target.files ?? []).filter((d) => !d.file.name.startsWith("."));
            e.target.value = "";
            void add(files);
          }}
        />
        <input
          ref={replacer}
          type="file"
          accept={ACCEPT}
          hidden
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = "";
            const target = replacing.current;
            replacing.current = null;
            if (file && target) void replace(target, file);
          }}
        />
      </div>
      {pasting && (
        <div className="mt-3 flex flex-col gap-2">
          <input
            value={pasting.title}
            maxLength={80}
            placeholder={t.noteTitle}
            aria-label={t.noteTitle}
            onChange={(e) => setPasting({ ...pasting, title: e.target.value })}
            className="w-full rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          <textarea
            value={pasting.text}
            rows={6}
            placeholder={t.noteText}
            aria-label={t.noteText}
            onChange={(e) => setPasting({ ...pasting, text: e.target.value })}
            className="min-h-32 w-full resize-y rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm leading-relaxed text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          <button type="button" disabled={!pasting.text.trim()} onClick={() => void addNote()} className={`${button} self-end`}>
            {pasting.file ? t.saveNote : t.addNote}
          </button>
        </div>
      )}
      <p className="mt-1 text-sm text-muted">
        {t.projectFilesLead} {t.projectUsage(project.used.files, project.limits.files, project.used.chars, project.limits.chars)}
        {project.files.some((f) => f.status === "ready") && <> {project.mode === "whole"
              ? t.projectWhole
              : project.mode === "search"
                ? t.projectSearch
                : t.projectMixed(project.in_context.files, project.in_context.chars, project.searched.files, project.searched.chars)}</>}
        {project.files.some((f) => inflight(f.status)) && <> {t.projectWhileReading}</>}
      </p>
      {editor && (
        <form
          className="mt-3 flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void addLink();
          }}
        >
          <input
            type="url"
            value={link}
            onChange={(e) => setLink(e.target.value)}
            placeholder={t.linkPlaceholder}
            aria-label={t.addLink}
            className="min-w-0 flex-1 rounded-[6px] border border-line-hi bg-bg px-2.5 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          <button type="submit" disabled={linking || !link.trim()} className={button}>
            {linking ? t.linkAdding : t.addLink}
          </button>
          {google?.available && (
            <button type="button" disabled={linking} onClick={() => void addFromDrive()} className={button}>
              {google.connected ? t.addFromDrive : t.connectDrive}
            </button>
          )}
          {google?.connected && (
            <button type="button" onClick={() => void disconnectGoogle()} className="label text-muted underline decoration-line-hi underline-offset-4 hover:text-rust">
              {t.googleDisconnect}
            </button>
          )}
        </form>
      )}
      {project.folders.length > 0 && (
        <Folders project={project} editor={editor} onChanged={update} onProblem={(e) => setProblem(reason(e))} />
      )}
      {many && (
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <input
            type="search"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t.filterFiles}
            aria-label={t.filterFiles}
            className="min-w-0 flex-1 rounded-[6px] border border-line-hi bg-bg px-2.5 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          <select
            value={sort}
            onChange={(e) => setSort(e.target.value as Sort)}
            aria-label={t.sortFiles}
            className="rounded-[6px] border border-line-hi bg-bg px-2 py-1.5 text-sm text-ink outline-none focus:border-accent"
          >
            <option value="added">{t.sortAdded}</option>
            <option value="name">{t.sortName}</option>
            <option value="size">{t.sortSize}</option>
          </select>
          {selected.size > 0 && (
            <button type="button" onClick={() => void removeSelected()} className={`${button} hover:border-rust hover:text-rust`}>
              {t.removeSelected(selected.size)}
            </button>
          )}
        </div>
      )}
      {project.overview && (
        <p className="mt-3 text-sm leading-relaxed text-muted">
          <span className="label mr-2 text-faint">{t.projectOverview}</span>
          {project.overview}
        </p>
      )}
      {batch && (batch.added.length + batch.lost > 1 || batch.skipped.length > 0) && <BatchLine batch={batch} files={project.files} editor={editor} onRetry={retry} onDismiss={() => setBatch(null)} />}
      <div className={`mt-3 rounded-[8px] ${over ? "bg-inset ring-1 ring-accent" : ""}`}>
        {over && <p className="px-3 pt-2 text-sm text-accent">{t.dropFiles}</p>}
        {project.files.length === 0 && pending.length === 0 ? (
          editor ? (
            <div className={`flex flex-col items-center gap-3 rounded-[10px] border border-dashed px-4 py-8 text-center ${over ? "border-accent" : "border-line-hi"}`}>
              <p className="max-w-md text-sm text-muted">{t.startSubject}</p>
              <div className="flex flex-wrap justify-center gap-2">
                <button type="button" onClick={() => folderPicker.current?.click()} className={button}>
                  {t.addFolder}
                </button>
                <button type="button" onClick={() => picker.current?.click()} className={`${button} flex items-center gap-1.5`}>
                  <IconPlus width={14} height={14} />
                  {t.addFiles}
                </button>
              </div>
            </div>
          ) : (
            <p className="px-1 text-sm text-faint">{t.projectNoFiles}</p>
          )
        ) : (
          <ul className="flex flex-col gap-1.5">
            {shownFiles.map((f) => {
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
                <li key={f.id} className={`rounded-[8px] border border-line bg-elev px-3 py-1.5 text-sm ${f.enabled ? "" : "opacity-70"}`}>
                  <div className="flex min-w-0 items-center gap-2.5">
                    {many && editor ? (
                      <input
                        type="checkbox"
                        checked={selected.has(f.id)}
                        onChange={() => toggle(f.id)}
                        aria-label={t.selectFile(f.name)}
                        className="size-4 shrink-0 accent-accent"
                      />
                    ) : (
                      <IconPage width={15} height={15} className="shrink-0 text-faint" />
                    )}
                    {f.status === "ready" ? (
                      <a href={f.url} className="min-w-0 flex-1 truncate text-ink hover:text-accent">
                        {f.name}
                      </a>
                    ) : (
                      <span className="min-w-0 flex-1 truncate text-ink">{f.name}</span>
                    )}
                    {f.tag && (
                      <span className="max-w-[40%] shrink-0 truncate rounded-full border border-line px-2 text-xs text-muted" title={f.tag}>
                        {f.tag}
                      </span>
                    )}
                    {!f.enabled && <span className="label shrink-0 text-faint">{t.fileOff}</span>}
                    {live && (
                      <span className="label shrink-0 normal-case tracking-normal text-muted" role="status">
                        {label}
                      </span>
                    )}
                    {failed && editor && (
                      <button type="button" onClick={() => void retry(f.id)} className="label shrink-0 text-accent hover:underline">
                        {t.fileRetry}
                      </button>
                    )}
                    {f.status === "ready" && (
                      <a
                        href={`${f.url}${f.url.includes("?") ? "&" : "?"}download=1`}
                        aria-label={`${t.download}: ${f.name}`}
                        title={t.download}
                        className={`${icon} size-7 hover:text-ink`}
                      >
                        <IconDownload width={14} height={14} />
                      </a>
                    )}
                    <button
                      type="button"
                      onClick={() => setOpen(open === f.id ? null : f.id)}
                      aria-expanded={open === f.id}
                      aria-label={`${t.fileDetails}: ${f.name}`}
                      title={t.fileDetails}
                      className={`${icon} size-7 hover:text-ink`}
                    >
                      <IconChevron width={14} height={14} className={`transition-transform ${open === f.id ? "rotate-90" : ""}`} />
                    </button>
                    {editor && (
                      <button type="button" onClick={() => void removeFile(f.id)} aria-label={`${t.removeFile}: ${f.name}`} title={t.removeFile} className={`${icon} size-7 hover:text-rust`}>
                        <IconClose width={14} height={14} />
                      </button>
                    )}
                  </div>
                  {open === f.id && (
                    <FileDetails
                      file={f}
                      editor={editor}
                      onNote={(description) => void changeFile(() => api.projects.changeFile(id, f.id, { description }))}
                      onSwitch={() => void changeFile(() => api.projects.changeFile(id, f.id, { enabled: !f.enabled }))}
                      onPin={() => void changeFile(() => api.projects.changeFile(id, f.id, { pinned: !f.pinned }))}
                      onPreview={() => setPreviewing(f.id)}
                      onEdit={() => void editNote(f)}
                      onReplace={() => {
                        replacing.current = f.id;
                        replacer.current?.click();
                      }}
                      onRestore={(version) =>
                        void changeFile(async () => {
                          const next = await api.projects.restoreFile(id, f.id, version);
                          setOpen(next.id);
                        })
                      }
                      onRefresh={() =>
                        void changeFile(async () => {
                          const next = await api.projects.refreshFile(id, f.id);
                          setOpen(next.id);
                        })
                      }
                    />
                  )}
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
                  {f.status === "ready" && f.summary && (
                    <p className="mt-1 line-clamp-3 text-xs leading-relaxed text-muted" title={f.topics.length ? `${t.fileTopics}: ${f.topics.join("; ")}` : undefined}>
                      {f.summary}
                      {f.topics.length > 0 && <span className="text-faint"> · {f.topics.join(" · ")}</span>}
                    </p>
                  )}
                  {f.sync_error && (
                    <p className="mt-0.5 truncate text-xs text-rust" title={f.sync_error}>
                      {t.fileSyncFailed(f.sync_error)}
                    </p>
                  )}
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
  );

  return (
    <div
      className="min-h-0 flex-1 overflow-y-auto"
      onDragOver={(e) => {
        if (!editor || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(e) => {
        if (!editor || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(false);
        void dropped(e.dataTransfer).then(add);
      }}
    >
      <div className="rise mx-auto flex w-full max-w-3xl flex-col gap-9 px-4 py-8 sm:px-6">
        <div>
          <p className="kicker mb-2">{t.project}</p>
          {editingName ? (
            <input
              ref={nameField}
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
              {owner && (
                <>
                  <button type="button" onClick={() => setEditingName(true)} aria-label={`${t.rename}: ${project.name}`} title={t.rename} className={`${icon} hover:text-ink`}>
                    <IconPencil width={16} height={16} />
                  </button>
                  <button type="button" onClick={askRemove} aria-label={t.deleteProject} title={t.deleteProject} className={`${icon} hover:text-rust`}>
                    <IconTrash width={16} height={16} />
                  </button>
                </>
              )}
            </div>
          )}
          {!owner && (
            <p className="mt-2 flex flex-wrap items-baseline gap-x-3 gap-y-1 text-sm text-muted">
              <span>
                {t.projectSharedBy(project.owner.name)} {!editor && t.projectViewerLead}
              </span>
              <button type="button" onClick={() => void leave()} className="label text-muted underline decoration-line-hi underline-offset-4 hover:text-rust">
                {t.leaveProject}
              </button>
            </p>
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

        {filesFirst && filesSection}

        {(project.files.length > 0 || chats.length > 0) && <ProjectSearch project={id} onOpenChat={onOpenChat} />}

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

        {!filesFirst && filesSection}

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
            readOnly={!editor}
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
            {editor && (
              <button type="button" onClick={() => void save()} disabled={saving || draft === null} className={button}>
                {t.save}
              </button>
            )}
          </div>
        </section>

        <details className="group">
          <summary className="kicker flex w-fit cursor-pointer list-none items-center gap-2 select-none hover:text-ink [&::-webkit-details-marker]:hidden">
            <IconChevron width={14} height={14} className="transition-transform duration-200 group-open:rotate-90" />
            {t.projectMore}
          </summary>
          <div className="mt-5 flex flex-col gap-9">
            {editor && <ProjectSettings project={project} models={models} onSaved={update} />}
            <Sharing project={project} owner={owner} onChanged={update} onProblem={setProblem} />
          </div>
        </details>
      </div>
      {previewing && <FilePreview project={id} file={previewing} onClose={() => setPreviewing(null)} />}
    </div>
  );
}

type DetailsProps = {
  file: ProjectFile;
  // A viewer sees the note and the text, and changes nothing.
  editor: boolean;
  onNote: (description: string) => void;
  onSwitch: () => void;
  onPin: () => void;
  onPreview: () => void;
  onEdit: () => void;
  onReplace: () => void;
  onRestore: (version: string) => void;
  onRefresh: () => void;
};

function BatchLine({ batch, files, editor, onRetry, onDismiss }: { batch: Batch; files: ProjectFile[]; editor: boolean; onRetry: (file: string) => Promise<void>; onDismiss: () => void }) {
  const { t } = useI18n();
  const mine = files.filter((f) => batch.added.includes(f.id));
  const ready = mine.filter((f) => f.status === "ready").length;
  const failed = mine.filter((f) => f.status === "failed");
  return (
    <div className="mt-3 text-sm" role="status">
      <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="text-ink">{t.batchStatus(ready, batch.added.length + batch.lost, failed.length + batch.lost)}</span>
        {editor && failed.length > 0 && (
          <button type="button" onClick={() => void Promise.all(failed.map((f) => onRetry(f.id)))} className="label text-accent hover:underline">
            {t.retryFailed}
          </button>
        )}
        <button type="button" onClick={onDismiss} className="label text-muted hover:text-ink">
          {t.dismiss}
        </button>
      </p>
      {batch.skipped.length > 0 && (
        <details className="mt-1 text-muted">
          <summary className="cursor-pointer">{t.zipSkipped(batch.skipped.length)}</summary>
          <ul className="mt-1 list-disc pl-5 text-xs">
            {batch.skipped.map((s) => (
              <li key={s} className="[overflow-wrap:anywhere]">
                {s}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

function FileDetails({ file, editor, onNote, onSwitch, onPin, onPreview, onEdit, onReplace, onRestore, onRefresh }: DetailsProps) {
  const { t } = useI18n();
  const link = "label text-muted underline decoration-line-hi underline-offset-4 transition hover:text-accent disabled:text-faint disabled:no-underline";
  return (
    <div className="mt-2 flex flex-col gap-2.5 border-t border-line pt-2.5 pb-1">
      {editor ? (
        <label className="flex flex-col gap-1">
          <span className="label text-faint">{t.fileNote}</span>
          <textarea
            defaultValue={file.description}
            maxLength={300}
            rows={2}
            placeholder={t.fileNotePlaceholder}
            onBlur={(e) => {
              if (e.currentTarget.value.trim() !== file.description) onNote(e.currentTarget.value);
            }}
            className="w-full resize-y rounded-[6px] border border-line-hi bg-bg px-2.5 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
        </label>
      ) : (
        file.description && <p className="text-sm text-muted">{file.description}</p>
      )}
      {!file.enabled && <p className="text-xs text-muted">{t.fileOffLead}</p>}
      {file.enabled && file.pinned && <p className="text-xs text-muted">{t.filePinLead}</p>}
      <div className="flex flex-wrap gap-x-4 gap-y-1.5">
        <button type="button" onClick={onPreview} disabled={file.status !== "ready"} className={link}>
          {t.filePreview}
        </button>
        {editor && (
          <>
            <button type="button" onClick={onSwitch} className={link}>
              {file.enabled ? t.fileSwitchOff : t.fileSwitchOn}
            </button>
            {file.enabled && file.status === "ready" && (
              <button type="button" onClick={onPin} className={link}>
                {file.pinned ? t.fileUnpin : t.filePin}
              </button>
            )}
            {file.media_type === "text/markdown" && !file.origin && (
              <button type="button" onClick={onEdit} className={link}>
                {t.editNote}
              </button>
            )}
            {file.origin_url ? (
              <button type="button" onClick={onRefresh} className={link}>
                {t.fileRefresh}
              </button>
            ) : (
              <button type="button" onClick={onReplace} className={link}>
                {t.fileReplace}
              </button>
            )}
          </>
        )}
      </div>
      {file.origin_url && (
        <p className="truncate text-xs text-muted">
          <a href={file.origin_url} target="_blank" rel="noreferrer" className="hover:text-accent">
            {file.origin_url}
          </a>
          {file.fetched_at && <> · {t.fileFetched(new Date(file.fetched_at).toLocaleString())}</>}
        </p>
      )}
      {editor && file.versions.length > 0 && (
        <div>
          <p className="label text-faint">{t.fileVersions}</p>
          <ul className="mt-1 flex flex-col gap-1">
            {file.versions.map((v) => (
              <li key={v.id} className="flex items-center gap-3 text-xs text-muted">
                <span className="min-w-0 flex-1 truncate">
                  {v.name} · {new Date(v.replaced_at).toLocaleDateString()}
                </span>
                <button type="button" onClick={() => onRestore(v.id)} className="label shrink-0 text-accent hover:underline">
                  {t.fileRestore}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

type FoldersProps = {
  project: Project;
  editor: boolean;
  onChanged: (project: Project) => void;
  onProblem: (error: unknown) => void;
};

function Folders({ project, editor, onChanged, onProblem }: FoldersProps) {
  const { t } = useI18n();
  const [leaving, setLeaving] = useState<string | null>(null);
  const link = "label text-muted underline decoration-line-hi underline-offset-4 transition hover:text-accent disabled:text-faint disabled:no-underline";
  const act = async (run: () => Promise<unknown>) => {
    try {
      await run();
      onChanged(await api.projects.get(project.id));
    } catch (e) {
      onProblem(e);
    }
  };
  return (
    <div className="mt-3">
      <p className="label text-faint">{t.projectFolders}</p>
      <ul className="mt-1 flex flex-col gap-1.5">
        {project.folders.map((folder) => (
          <li key={folder.id} className="rounded-[8px] border border-line bg-elev px-3 py-1.5 text-sm">
            <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
              <a href={folder.url} target="_blank" rel="noreferrer" className="min-w-0 flex-1 truncate text-ink hover:text-accent">
                {folder.name}
              </a>
              <span className="label shrink-0 normal-case tracking-normal text-muted" role="status">
                {folder.syncing ? t.folderSyncing : folder.synced_at ? t.folderSynced(new Date(folder.synced_at).toLocaleString()) : ""}
              </span>
              {editor && (
                <>
                  <button type="button" disabled={folder.syncing} onClick={() => void act(() => api.projects.syncFolder(project.id, folder.id))} className={link}>
                    {t.folderSync}
                  </button>
                  <button type="button" onClick={() => setLeaving(leaving === folder.id ? null : folder.id)} className={link}>
                    {t.folderDisconnect}
                  </button>
                </>
              )}
            </div>
            {folder.sync_error && (
              <p className="mt-0.5 truncate text-xs text-rust" title={folder.sync_error}>
                {folder.sync_error}
              </p>
            )}
            {leaving === folder.id && (
              <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1.5 border-t border-line pt-2">
                <span className="text-xs text-muted">{t.folderDisconnectLead}</span>
                <button type="button" onClick={() => void act(() => api.projects.disconnectFolder(project.id, folder.id, true))} className={link}>
                  {t.folderKeep}
                </button>
                <button type="button" onClick={() => void act(() => api.projects.disconnectFolder(project.id, folder.id, false))} className={`${link} hover:text-rust`}>
                  {t.folderRemove}
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}

type SharingProps = {
  project: Project;
  owner: boolean;
  onChanged: (project: Project) => void;
  onProblem: (problem: string) => void;
};

// Who else is in the project. Only the owner adds, changes or removes them.
function Sharing({ project, owner, onChanged, onProblem }: SharingProps) {
  const { t } = useI18n();
  const [username, setUsername] = useState("");
  const [role, setRole] = useState<ProjectRole>("editor");
  const [busy, setBusy] = useState(false);
  const reason = (e: unknown) => (e instanceof ApiError && e.code && t.shareErrors[e.code]) || (e as Error).message;
  const run = async (work: () => Promise<Project | void>) => {
    setBusy(true);
    try {
      const next = await work();
      onChanged(next ?? (await api.projects.get(project.id)));
      return true;
    } catch (e) {
      onProblem(reason(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const share = async () => {
    const name = username.trim();
    if (!name) return;
    if (await run(() => api.projects.addMember(project.id, name, role))) setUsername("");
  };
  if (!owner && project.members.length === 0) return null;
  const roleName = (r: ProjectRole) => (r === "owner" ? t.roleOwner : r === "editor" ? t.roleEditor : t.roleViewer);
  const field = "rounded-[6px] border border-line-hi bg-bg px-2.5 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent";

  return (
    <section aria-labelledby="project-sharing">
      <h2 id="project-sharing" className="kicker">
        {t.projectSharing}
      </h2>
      {owner && <p className="mt-1 text-sm text-muted">{t.projectSharingLead}</p>}
      <ul className="mt-3 flex flex-col gap-1.5 text-sm">
        {!owner && (
          <li className="flex items-center gap-3">
            <span className="min-w-0 flex-1 truncate text-ink">{project.owner.name}</span>
            <span className="label text-faint">{t.roleOwner}</span>
          </li>
        )}
        {project.members.map((m) => (
          <li key={m.id} className="flex items-center gap-3">
            <span className="min-w-0 flex-1 truncate text-ink">{m.name}</span>
            {owner ? (
              <>
                <select
                  value={m.role}
                  disabled={busy}
                  onChange={(e) => void run(() => api.projects.changeMember(project.id, m.id, e.target.value as ProjectRole))}
                  aria-label={`${m.name}: ${roleName(m.role)}`}
                  className={field}
                >
                  <option value="editor">{t.roleEditor}</option>
                  <option value="viewer">{t.roleViewer}</option>
                </select>
                <button type="button" disabled={busy} onClick={() => void run(() => api.projects.removeMember(project.id, m.id))} className="label text-muted hover:text-rust">
                  {t.unshare}
                </button>
              </>
            ) : (
              <span className="label text-faint">{roleName(m.role)}</span>
            )}
          </li>
        ))}
        {owner && project.members.length === 0 && <li className="text-faint">{t.projectNotShared}</li>}
      </ul>
      {owner && (
        <form
          className="mt-3 flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void share();
          }}
        >
          <input
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            placeholder={t.shareUsername}
            aria-label={t.shareUsername}
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            className={`min-w-0 flex-1 ${field}`}
          />
          <select value={role} onChange={(e) => setRole(e.target.value as ProjectRole)} aria-label={t.projectSharing} className={field}>
            <option value="editor">{t.roleEditor}</option>
            <option value="viewer">{t.roleViewer}</option>
          </select>
          <button type="submit" disabled={busy || !username.trim()} className="rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint">
            {t.share}
          </button>
        </form>
      )}
    </section>
  );
}

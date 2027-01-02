import { readSse } from "./sse";
import type { AdminChat, AdminChatSummary, AdminUser, Agent, AgentChange, Chat, ChatDocument, ChatHit, ChatSummary, DocumentSummary, Feedback, FilePreview, FileRef, GoogleStatus, Grade, Me, MemoryMode, NewCard, PasswordRequest, PlanUsage, Project, ProjectFile, ProjectFolder, ProjectFound, ProjectRole, ProjectSettings, ProjectSummary, Rating, StreamEvent, StudyCard, StudyOverview, Upload } from "./types";
import type { Lang } from "./i18n";
import type { HelpPage, HelpProgress, HelpResults, HelpValue } from "./help";

// Empty means same origin, through the Next rewrite.
const BASE = (process.env.NEXT_PUBLIC_API_URL ?? "").replace(/\/$/, "");

export class ApiError extends Error {
    constructor(
    message: string,
    readonly status: number,
    readonly code: string | null = null,
    readonly offset: number | null = null,
  ) {
    super(message);
  }
}

// The I18nProvider keeps the page's lang attribute on the chosen language; the server writes
// file summaries in the one a project's files were added in.
const uiLang = () => (typeof document === "undefined" ? undefined : document.documentElement.lang || undefined);

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${BASE}/api${path}`, {
    ...init,
    credentials: "include",
    headers: { "content-type": "application/json", ...init?.headers },
  });
  if (!res.ok) throw await toError(res);
  // Some routes answer 201 with no body, as well as the 204s.
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

async function toError(res: Response): Promise<ApiError> {
  try {
    const body = (await res.json()) as { error?: string; code?: string | null; offset?: number };
    if (body.error) return new ApiError(body.error, res.status, body.code ?? null, body.offset ?? null);
  } catch {}
  return new ApiError(`${res.status} ${res.statusText}`, res.status);
}

export const api = {
  productFeedback: (body: { message: string; chat_id: string | null; page: string; app_version: string; attach_chat: boolean }) =>
    call<void>("/feedback", { method: "POST", body: JSON.stringify(body) }),
  listChats: () => call<ChatSummary[]>("/chats"),
  searchChats: (q: string, signal: AbortSignal) => call<ChatHit[]>(`/chats/search?q=${encodeURIComponent(q)}`, { signal }),
  createChat: (ghost = false, project?: string, agent?: string) =>
    call<ChatSummary>(
      `/chats${ghost ? "?ghost=true" : project ? `?project=${encodeURIComponent(project)}` : agent ? `?agent=${encodeURIComponent(agent)}` : ""}`,
      { method: "POST", body: "{}" },
    ),
  getChat: (id: string) => call<Chat>(`/chats/${id}`),
  renameChat: (id: string, title: string) =>
    call<ChatSummary>(`/chats/${id}`, { method: "PATCH", body: JSON.stringify({ title }) }),
  setSocratic: (id: string, on: boolean) => call<void>(`/chats/${id}/socratic`, { method: "PUT", body: JSON.stringify({ on }) }),
  deleteChat: (id: string) => call<void>(`/chats/${id}`, { method: "DELETE" }),
  splitChat: (id: string, reply: string) =>
    call<ChatSummary>(`/chats/${id}/split`, { method: "POST", body: JSON.stringify({ reply }) }),
  moveChat: (id: string, project: string | null) =>
    call<ChatSummary>(`/chats/${id}/project`, { method: "PUT", body: JSON.stringify({ project_id: project }) }),
  pinChat: (id: string, pinned: boolean) =>
    call<ChatSummary>(`/chats/${id}/pin`, { method: "PUT", body: JSON.stringify({ pinned }) }),
  branchChat: (id: string, reply: string) =>
    call<ChatSummary>(`/chats/${id}/branch`, { method: "POST", body: JSON.stringify({ reply }) }),
  // Survives the page closing; best effort, as the server sweeps idle ghosts anyway.
  deleteOnExit: (id: string) =>
    void fetch(`${BASE}/api/chats/${id}`, { method: "DELETE", credentials: "include", keepalive: true }).catch(() => {}),
  // Bounded, so an unreachable server shows a message instead of a blank page.
  me: () => call<Me>("/me", { signal: AbortSignal.timeout(8000) }),
  health: () => call<{ version?: string; commit?: string }>("/health", { signal: AbortSignal.timeout(8000) }),
  logout: () => call<void>("/auth/logout", { method: "POST" }),
  login: (username: string, password: string) =>
    call<Me>("/auth/login", { method: "POST", body: JSON.stringify({ username, password }) }),
  register: (username: string, password: string, code: string, town: string) =>
    call<Me>("/auth/register", {
      method: "POST",
      body: JSON.stringify({ username, password, code: code || undefined, town: town.trim() || undefined }),
    }),
  forgot: (username: string, note: string) =>
    call<void>("/auth/forgot", { method: "POST", body: JSON.stringify({ username, note: note.trim() || undefined }) }),
  // Through this site rather than the API's host, so Safari keeps the cookie a month, not a week.
  renewSession: () => void fetch("/session", { method: "POST" }).catch(() => {}),
  changePassword: (current: string, password: string) =>
    call<Me>("/auth/password", { method: "POST", body: JSON.stringify({ current, password }) }),
  consent: (accept: boolean) => call<Me>("/consent", { method: "POST", body: JSON.stringify({ accept }) }),
  newsSeen: (version: string) => call<void>("/me/news", { method: "POST", body: JSON.stringify({ version }) }),
  deleteAccount: () => call<void>("/me", { method: "DELETE" }),
  feedback: (messageId: string, rating: Rating, comment?: string) =>
    call<Feedback>(`/messages/${messageId}/feedback`, { method: "POST", body: JSON.stringify({ rating, comment: comment || undefined }) }),
  voice: () => call<{ available: boolean; call: boolean }>("/voice"),
  // One sentence of a spoken answer, as MP3.
  speak: async (text: string, lang: Lang, signal: AbortSignal, previous?: string) => {
    const res = await fetch(`${BASE}/api/speak`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text, lang, previous: previous || undefined }),
      signal,
    });
    if (!res.ok) throw await toError(res);
    return res.arrayBuffer();
  },
  // The .docx of a reply, back as a PDF rendered by LibreOffice.
  pdf: async (docx: Uint8Array) => {
    const res = await fetch(`${BASE}/api/pdf`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/octet-stream" },
      body: new Blob([docx as BlobPart]),
    });
    if (!res.ok) throw await toError(res);
    return res.blob();
  },
  // A call names its language; dictation leaves it to be guessed.
  transcribe: (audio: Blob, lang?: Lang) =>
    call<{ text: string }>(`/transcribe${lang ? `?lang=${lang}` : ""}`, { method: "POST", body: audio, headers: { "content-type": audio.type || "audio/webm" } }),
  callTiming: (messageId: string, timing: { transcribed: number; accepted?: number; first_text?: number; first_sound?: number; answer_sound?: number; unspoken?: number; silent?: number; filler?: "tool" | "wait"; revived?: number; unheard?: number; pieces?: number; ignored?: number }) =>
    call<void>(`/messages/${messageId}/call-timing`, { method: "POST", body: JSON.stringify(timing) }),
  misheard: (questionId: string) => call<void>(`/messages/${questionId}/misheard`, { method: "POST" }),
  upload: (jpeg: Blob, ghost = false) =>
    call<Upload>(uploads(ghost), { method: "POST", body: jpeg, headers: { "content-type": "image/jpeg" } }),
  uploadFile: (file: File, ghost = false) =>
    call<FileRef>(uploads(ghost), {
      method: "POST",
      body: file,
      headers: { "content-type": file.type || "application/octet-stream", "x-filename": encodeURIComponent(file.name) },
    }),
  stopReply: (id: string) => call<void>(`/chats/${id}/stop`, { method: "POST" }),
  memory: () => call<{ memory: string }>("/me/memory"),
  setMemory: (memory: string) => call<{ memory: string }>("/me/memory", { method: "PUT", body: JSON.stringify({ memory }) }),
  help: {
    get: () => call<HelpPage>("/help"),
    progress: () => call<HelpProgress>("/help/progress"),
    answer: (id: string, value: HelpValue) => call<HelpPage>(`/help/answers/${id}`, { method: "PUT", body: JSON.stringify({ value }) }),
    put: (id: string, status: "later" | "never") => call<HelpPage>(`/help/answers/${id}`, { method: "PUT", body: JSON.stringify({ status }) }),
    forget: (id: string) => call<HelpPage>(`/help/answers/${id}`, { method: "DELETE" }),
    forgetAll: () => call<HelpPage>("/help/answers", { method: "DELETE" }),
  },
  google: {
    status: () => call<GoogleStatus>("/google"),
    token: () => call<{ access_token: string }>("/google/token", { method: "POST" }),
    disconnect: () => call<void>("/google", { method: "DELETE" }),
    // A page the browser is sent to, not a call: it ends on Google's consent screen.
    connectUrl: `${BASE}/api/google/connect`,
  },
  agents: {
    list: () => call<Agent[]>("/agents"),
    create: (agent: AgentChange & { name: string }) => call<Agent>("/agents", { method: "POST", body: JSON.stringify(agent) }),
    update: (id: string, patch: AgentChange) => call<Agent>(`/agents/${id}`, { method: "PATCH", body: JSON.stringify(patch) }),
    remove: (id: string) => call<void>(`/agents/${id}`, { method: "DELETE" }),
    writeOpening: (draft: { name: string; instructions: string }) =>
      call<{ opening: string }>("/agents/opening", { method: "POST", body: JSON.stringify(draft) }),
  },
  projects: {
    list: () => call<ProjectSummary[]>("/projects"),
    create: (name: string) => call<Project>("/projects", { method: "POST", body: JSON.stringify({ name, lang: uiLang() }) }),
    get: (id: string) => call<Project>(`/projects/${id}`),
    update: (
      id: string,
      patch: { name?: string; instructions?: string; memory?: string; memory_mode?: MemoryMode } & Partial<Omit<ProjectSettings, "default_model"> & { default_model: string }>,
    ) =>
      call<Project>(`/projects/${id}`, { method: "PATCH", body: JSON.stringify(patch) }),
    remove: (id: string, keepChats = false) =>
      call<void>(`/projects/${id}${keepChats ? "?keep_chats=true" : ""}`, { method: "DELETE" }),
    search: (id: string, q: string, signal: AbortSignal) =>
      call<ProjectFound>(`/projects/${id}/search?q=${encodeURIComponent(q)}`, { signal }),
    addFile: (id: string, file: string, tag = "") =>
      call<ProjectFile>(`/projects/${id}/files`, { method: "POST", body: JSON.stringify({ file, tag: tag || undefined, lang: uiLang() }) }),
    unzip: (id: string, file: string) =>
      call<{ added: ProjectFile[]; skipped: { name: string; code: string }[] }>(`/projects/${id}/unzip`, { method: "POST", body: JSON.stringify({ file, lang: uiLang() }) }),
    replaceFile: (id: string, file: string, upload: string) =>
      call<ProjectFile>(`/projects/${id}/files/${file}`, { method: "PUT", body: JSON.stringify({ file: upload }) }),
    changeFile: (id: string, file: string, patch: { name?: string; description?: string; enabled?: boolean; pinned?: boolean }) =>
      call<ProjectFile>(`/projects/${id}/files/${file}`, { method: "PATCH", body: JSON.stringify(patch) }),
    restoreFile: (id: string, file: string, version: string) =>
      call<ProjectFile>(`/projects/${id}/files/${file}/restore`, { method: "POST", body: JSON.stringify({ version }) }),
    fileText: (id: string, file: string, part: number) =>
      call<FilePreview>(`/projects/${id}/files/${file}/preview?part=${part}`),
    addNote: (id: string, title: string, text: string) =>
      call<ProjectFile>(`/projects/${id}/notes`, { method: "POST", body: JSON.stringify({ title, text, lang: uiLang() }) }),
    editNote: (id: string, file: string, title: string, text: string) =>
      call<ProjectFile>(`/projects/${id}/notes/${file}`, { method: "PUT", body: JSON.stringify({ title, text, lang: uiLang() }) }),
    addSource: (id: string, url: string) =>
      call<ProjectFile>(`/projects/${id}/sources`, { method: "POST", body: JSON.stringify({ url }) }),
    addDriveFile: (id: string, drive: string) =>
      call<ProjectFile>(`/projects/${id}/sources`, { method: "POST", body: JSON.stringify({ drive }) }),
    refreshFile: (id: string, file: string) => call<ProjectFile>(`/projects/${id}/files/${file}/refresh`, { method: "POST" }),
    syncFolder: (id: string, folder: string) => call<ProjectFolder>(`/projects/${id}/folders/${folder}/sync`, { method: "POST" }),
    disconnectFolder: (id: string, folder: string, keep: boolean) =>
      call<void>(`/projects/${id}/folders/${folder}?keep=${keep}`, { method: "DELETE" }),
    saveAnswer: (id: string, message: string) =>
      call<ProjectFile[]>(`/projects/${id}/answers`, { method: "POST", body: JSON.stringify({ message }) }),
    addMember: (id: string, username: string, role: ProjectRole) =>
      call<Project>(`/projects/${id}/members`, { method: "POST", body: JSON.stringify({ username, role }) }),
    changeMember: (id: string, member: string, role: ProjectRole) =>
      call<Project>(`/projects/${id}/members/${member}`, { method: "PATCH", body: JSON.stringify({ role }) }),
    removeMember: (id: string, member: string) => call<void>(`/projects/${id}/members/${member}`, { method: "DELETE" }),
    retryFile: (id: string, file: string) =>
      call<ProjectFile>(`/projects/${id}/files/${file}/retry`, { method: "POST" }),
    removeFile: (id: string, file: string) => call<void>(`/projects/${id}/files/${file}`, { method: "DELETE" }),
    study: (id: string) => call<StudyOverview>(`/projects/${id}/study`),
    addCards: (id: string, deck: string, cards: NewCard[]) =>
      call<{ added: number; kept: number }>(`/projects/${id}/cards`, { method: "POST", body: JSON.stringify({ deck, cards }) }),
    ankiUrl: (id: string) => `${BASE}/api/projects/${id}/cards/anki`,
    dueCards: (id: string) => call<StudyCard[]>(`/projects/${id}/cards/due`),
    reviewCard: (id: string, card: string, grade: Grade) =>
      call<{ due_on: string; interval_days: number }>(`/projects/${id}/cards/${card}/review`, { method: "POST", body: JSON.stringify({ grade }) }),
    addQuiz: (id: string, result: { title: string; score: number; total: number; missed: string[]; weak: string[]; strong: string[]; lang: Lang }) =>
      call<void>(`/projects/${id}/quizzes`, { method: "POST", body: JSON.stringify(result) }),
  },
  documents: {
    list: (chat: string) => call<DocumentSummary[]>(`/chats/${chat}/documents`),
    open: (chat: string, markdown: string, messageId?: string) =>
      call<ChatDocument>(`/chats/${chat}/documents`, { method: "POST", body: JSON.stringify({ markdown, message_id: messageId }) }),
    get: (id: string) => call<ChatDocument>(`/documents/${id}`),
    save: (id: string, markdown: string, base: number, title?: string) =>
      call<ChatDocument>(`/documents/${id}`, { method: "PUT", body: JSON.stringify({ markdown, base, title }) }),
    version: (id: string, version: number) => call<{ markdown: string }>(`/documents/${id}/versions/${version}`),
    restore: (id: string, version: number) => call<ChatDocument>(`/documents/${id}/versions/${version}/restore`, { method: "POST" }),
    revise: (id: string, edit: { start: number; selection: string; instruction: string; base: number; cite?: boolean; lang?: Lang }) =>
      call<ChatDocument>(`/documents/${id}/revise`, { method: "POST", body: JSON.stringify(edit) }),
    remove: (id: string) => call<void>(`/documents/${id}`, { method: "DELETE" }),
    keep: (id: string) => call<ProjectFile[]>(`/documents/${id}/project`, { method: "POST" }),
  },
  push: {
    key: () => call<{ key: string }>("/push/key"),
    subscribe: (subscription: PushSubscriptionJSON) => call<void>("/push/subscriptions", { method: "POST", body: JSON.stringify(subscription) }),
  },
  admin: {
    usage: () => call<PlanUsage>("/admin/usage"),
    help: () => call<HelpResults>("/admin/help"),
    bulgarian: () => call<{ week: BulgarianWindow; month: BulgarianWindow }>("/admin/bulgarian"),
    family: () => call<{ note: string }>("/admin/family"),
    setFamily: (note: string) =>
      call<{ note: string }>("/admin/family", { method: "PUT", body: JSON.stringify({ note }) }),
    users: () => call<AdminUser[]>("/admin/users"),
    chats: (userId: string) => call<AdminChatSummary[]>(`/admin/users/${userId}/chats`),
    chat: (id: string) => call<AdminChat>(`/admin/chats/${id}`),
    passwordRequests: () => call<PasswordRequest[]>("/admin/password-requests"),
    dismissPasswordRequest: (id: string) => call<void>(`/admin/password-requests/${id}`, { method: "DELETE" }),
    resetPassword: (userId: string, password: string) =>
      call<void>(`/admin/users/${userId}/password`, { method: "POST", body: JSON.stringify({ password }) }),
    merge: (fromId: string, intoId: string) =>
      call<{ chats: number; files: number }>(`/admin/users/${fromId}/merge`, { method: "POST", body: JSON.stringify({ into: intoId }) }),
    exportUrl: `${BASE}/api/admin/export`,
  },
};

const uploads = (ghost: boolean) => (ghost ? "/uploads?ghost=true" : "/uploads");

export type Outgoing = {
  content: string;
  images?: string[];
  files?: string[];
  sensitive?: boolean;
  texts?: { name: string; text: string }[];
  call?: boolean;
  research?: boolean;
  // The БГ-мама switch: the forum is read as well, and cited apart.
  bgmamma?: boolean;
  // The document open beside the chat, which "this" may mean.
  document?: string;
  socratic?: boolean;
  // A research plan the person approved; without one a research reply drafts the plan.
  plan?: string[];
};

// The reply being written in a chat, from its start. Ends at once when none is,
// so the caller reads the saved chat instead.
export async function* followReply(id: string, signal: AbortSignal): AsyncGenerator<StreamEvent> {
  const res = await fetch(`${BASE}/api/chats/${id}/live`, { credentials: "include", headers: { accept: "text/event-stream" }, signal });
  if (res.status === 204) return;
  if (!res.ok || !res.body) throw await toError(res);
  yield* events(res.body);
}

async function* events(body: ReadableStream<Uint8Array>): AsyncGenerator<StreamEvent> {
  for await (const raw of readSse(body)) {
    let data: unknown;
    try {
      data = JSON.parse(raw.data);
    } catch {
      continue;
    }
    yield { event: raw.event, data } as StreamEvent;
  }
}

export async function* continueReply(id: string, lang: Lang, signal: AbortSignal): AsyncGenerator<StreamEvent> {
  const res = await fetch(`${BASE}/api/chats/${id}/continue`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "text/event-stream" },
    body: JSON.stringify({ lang }),
    credentials: "include",
    signal,
  });
  if (!res.ok || !res.body) throw await toError(res);
  yield* events(res.body);
}

// Answers the chat's last question again, in place of its reply or of one that never came.
export async function* retryReply(id: string, body: { sensitive?: boolean }, lang: Lang, signal: AbortSignal): AsyncGenerator<StreamEvent> {
  const res = await fetch(`${BASE}/api/chats/${id}/retry`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "text/event-stream" },
    body: JSON.stringify({ ...body, lang }),
    credentials: "include",
    signal,
  });
  if (!res.ok || !res.body) throw await toError(res);
  yield* events(res.body);
}

export async function* sendMessage(
  id: string,
  { content, images, files, sensitive, texts, call, research, bgmamma, socratic, document, plan }: Outgoing,
  lang: Lang,
  signal: AbortSignal,
): AsyncGenerator<StreamEvent> {
  const res = await fetch(`${BASE}/api/chats/${id}/messages`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "text/event-stream" },
    body: JSON.stringify({
      content,
      lang,
      images: images?.length ? images : undefined,
      files: files?.length ? files : undefined,
      sensitive: sensitive || undefined,
      texts: texts?.length ? texts : undefined,
      call: call || undefined,
      research: research || undefined,
      bgmamma: bgmamma || undefined,
      socratic,
      document,
      plan,
    }),
    credentials: "include",
    signal,
  });
  if (!res.ok || !res.body) throw await toError(res);
  yield* events(res.body);
}


export type BulgarianRow = { model: string; replies: number; proofread: number; with_fixes: number; fixes: number; words: number; cost: number; mixed: number };
export type BulgarianWindow = { models: BulgarianRow[]; words_left: string[] };

export type ChorusModel = { id: string; name: string; search?: boolean };
export type ChorusEvent = { model: string; kind: "text" | "thinking" | "searching" | "cost" | "done" | "error" | "ping" | "reset"; text: string };
export type ChorusAnswer = { name: string; text: string };

export const chorusModels = () => call<ChorusModel[]>("/chorus/models");

// Newline-delimited JSON, one event per line; the summary arrives as model "summary".
export async function* askChorus(question: string, signal: AbortSignal): AsyncGenerator<ChorusEvent> {
  yield* chorusStream("/chorus", { question }, signal);
}

// The summary alone, from the answers the page already has.
export async function* chorusSummary(question: string, answers: ChorusAnswer[], signal: AbortSignal): AsyncGenerator<ChorusEvent> {
  yield* chorusStream("/chorus/summary", { question, answers }, signal);
}

export const chorusToChat = (question: string, answers: ChorusAnswer[], summary: string | null) =>
  call<{ id: string; title: string }>("/chorus/chat", { method: "POST", body: JSON.stringify({ question, answers, summary }) });

async function* chorusStream(path: string, body: unknown, signal: AbortSignal): AsyncGenerator<ChorusEvent> {
  const res = await fetch(`${BASE}/api${path}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
    credentials: "include",
    signal,
  });
  if (!res.ok || !res.body) throw await toError(res);
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let end;
    while ((end = buffer.indexOf("\n")) >= 0) {
      const line = buffer.slice(0, end).trim();
      buffer = buffer.slice(end + 1);
      if (line) yield JSON.parse(line) as ChorusEvent;
    }
  }
}

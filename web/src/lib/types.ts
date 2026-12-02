// Wire types from RFC-0001 to RFC-0005.

// `image` is the picture a read page names for itself, such as a product photo.
// `read`: the model was given the page itself, not only a search result's line about it.
// `origin`: "bgmamma" when the БГ-мама switch read it; absent for everything else.
export type Source = { title: string; url: string; snippet: string; image?: string; read?: boolean; origin?: "bgmamma" };

export type ImageRef = { id: string; url: string };

export type Message = {
  id: string;
  role: "user" | "assistant";
  content: string;
  sources: Source[];
  created_at: string;
  feedback: Feedback | null;
  model: string | null;
  images: ImageRef[];
  files?: FileRef[];
  suggestions?: string[];
  // The model hit its output limit. The text is incomplete.
  truncated?: boolean;
  // What the reply cost at list price; a research reply also has the cap it ran under.
  cost?: ReplyCost;
  // The model asked, when its backup answered instead.
  instead_of?: string;
  // The reply ran out of time to look things up; sent with the reply only.
  offer_research?: boolean;
};

export type ReplyCost = { usd: number; cap?: number; billed: boolean };

// `pdf`: the same document or deck as a PDF, for a phone with no Office.
export type FileRef = { id: string; url: string; name: string; media_type: string; pdf?: string };

export type Level = "light" | "normal" | "ultra";
export type Model = { key: string; name: string; level: Level; default: boolean; expensive?: boolean; backup?: { key: string; name: string } };

export type Upload = { id: string; url: string; media_type: string };

export type ToolInput = { prompt?: string; image?: string; query?: string; url?: string; title?: string; name?: string; part?: number; page?: number; line?: string; stop?: string; action?: string; day?: string; from?: string; to?: string; place?: string; deck?: string; questions?: string[]; about?: string; folder?: string };

export type Rating = 1 | -1;

export type Feedback = { rating: Rating; comment: string | null };

// `agent_*`: the person's own agent the chat is with.
export type ChatSummary = { id: string; title: string; updated_at: string; project_id?: string | null; pinned?: boolean; agent_id?: string | null; agent_name?: string | null; agent_avatar?: string | null };

// A persona or task the person wrote, chatted with like a custom GPT. `default_model` null leaves their own pick.
export type Agent = {
  id: string;
  name: string;
  description: string;
  avatar: string;
  instructions: string;
  opening: string;
  default_model: string | null;
  web_search: boolean;
  bgmamma: boolean;
  updated_at: string;
};
export type AgentChange = Partial<Omit<Agent, "id" | "updated_at" | "default_model">> & { default_model?: string };

// A chat a search found. `snippet` is the words round the match in a message, or the title when only that matched.
export type SnippetPart = { text: string; hit: boolean };
export type ChatHit = ChatSummary & { matched: "title" | "message"; snippet: SnippetPart[] };

// What a project sets for every chat in it.
export type ProjectSettings = {
  description: string;
  // The model its chats start on; null leaves the person's own pick.
  default_model: string | null;
  web_search: boolean;
  strict_grounding: boolean;
  starters: string[];
};
export type ProjectRole = "owner" | "editor" | "viewer";
// `shared_by` is the owner's name, on a project shared with this person.
export type ProjectSummary = { id: string; name: string; updated_at: string; role?: ProjectRole; shared_by?: string | null } & Partial<ProjectSettings>;
export type ProjectMember = { id: string; name: string; role: ProjectRole };
// A project page's search: its chats, and passages of its files.
export type ProjectPassage = { file_id: string; name: string; page: number | null; url: string; snippet: string };
export type ProjectFound = { chats: ChatHit[]; files: ProjectPassage[] };
export type ProjectFileStatus = "uploading" | "queued" | "reading" | "indexing" | "ready" | "failed";
export type ProjectFile = {
  id: string;
  url: string;
  name: string;
  media_type: string;
  chars: number;
  status: ProjectFileStatus;
  progress: number;
  pages: number | null;
  read_pages: number;
  empty_pages: number;
  ocr_pages: number;
  error: string | null;
  error_code: string | null;
  description: string;
  // Off: kept, but never read or searched in a chat.
  enabled: boolean;
  // Read in full in every chat ahead of the other files, when it fits.
  pinned: boolean;
  // Earlier uploads this one replaced, newest first.
  versions: { id: string; name: string; replaced_at: string }[];
  // Added from a link, which can be fetched again.
  origin: "url" | "drive" | "youtube" | null;
  origin_url: string | null;
  fetched_at: string | null;
  // Why the last fetch failed; the copy before it is kept.
  sync_error: string | null;
  // The shared Drive folder it is synced from.
  folder_id: string | null;
  // The folder it was dropped or unzipped from, such as "Week 3".
  tag: string;
  // Ready files, once the small model has written them.
  summary: string | null;
  // Read, with its summary still to come.
  summarising?: boolean;
  topics: string[];
  // Ready files only: given to the model in full rather than searched.
  in_context?: boolean;
};
export type FilePreview = { name: string; part: number; parts: number; text: string };
// "whole": the files go to the model in full; "search": it searches them;
// "mixed": the short ones go in full and the long ones are searched.
export type MemoryMode = "default" | "project_only";
export type Project = ProjectSummary & ProjectSettings & {
  instructions: string;
  // A note the model keeps for the project, which the person can edit.
  memory: string;
  // "project_only": its chats leave out the person's own note and the family's.
  memory_mode: MemoryMode;
  files: ProjectFile[];
  mode: "whole" | "search" | "mixed";
  limits: { files: number; chars: number };
  used: { files: number; chars: number };
  in_context: { files: number; chars: number };
  searched: { files: number; chars: number };
  role: ProjectRole;
  owner: ProjectMember;
  members: ProjectMember[];
  folders: ProjectFolder[];
  // The files in brief, made from their summaries; empty until there are two.
  overview: string;
};

// A Drive folder shared by link, whose files the project keeps in sync.
export type ProjectFolder = {
  id: string;
  url: string;
  name: string;
  synced_at: string | null;
  sync_error: string | null;
  syncing: boolean;
};

// `answering` is true while a reply is being written, perhaps from another tab.
export type Chat = ChatSummary & { messages: Message[]; answering?: boolean; socratic?: boolean };

export type StreamEvent =
  | { event: "user"; data: Message }
  // The reply already running took this question in; it answers both.
  | { event: "folded"; data: Message }
  | { event: "text"; data: { text: string } }
  | { event: "reasoning"; data: { text: string } }
  | { event: "tool"; data: { id: string; name: string; input: ToolInput } }
  | { event: "tool_done"; data: { id: string; ok: boolean; summary: string } }
  | { event: "sources"; data: { sources: Source[] } }
  | { event: "file"; data: FileRef }
  | { event: "image"; data: ImageRef & { prompt: string } }
  | { event: "memory"; data: { memory: string } }
  | { event: "document"; data: { id: string; title: string; version: number } }
  | { event: "title"; data: { title: string; changed?: boolean } }
  | { event: "done"; data: Message }
  | { event: "error"; data: { message: string; code?: string } };

export type Me = {
  id: string;
  name: string;
  username: string | null;
  usage: { used: number; limit: number; images_used?: number; images_limit?: number };
  consent: Consent;
  must_change_password: boolean;
  admin: boolean;
};

export type Consent = "accepted" | "declined" | null;

export type AdminUser = {
  id: string;
  username: string;
  created_at: string;
  last_seen_at: string | null;
  consent: Consent;
  consent_at: string | null;
  must_change_password: boolean;
  // The latest "Forgotten password?" not yet answered.
  password_requested_at: string | null;
  chats: number;
  agents: number;
  messages: number;
  thumbs_up: number;
  thumbs_down: number;
};

// `user_id` is null when the name matched no account.
export type PasswordRequest = { id: string; username: string; user_id: string | null; note: string; created_at: string };

export type AdminChatSummary = { id: string; title: string; created_at: string; updated_at: string; messages: number; agent: string | null };

export type TraceTool = {
  id: string;
  name: string;
  input: Record<string, unknown>;
  ok: boolean;
  summary: string;
  output: string;
  duration_ms: number;
};

export type Trace = {
  model: string;
  started_at: string;
  duration_ms: number;
  ending: "finished" | "stopped" | "failed" | "truncated";
  error: string | null;
  usage: { input_tokens: number; cached_input_tokens?: number; output_tokens: number; reasoning_tokens: number };
  // Absent on replies traced before prices were recorded.
  cost?: Cost;
  reasoning: string;
  tools: TraceTool[];
};

// The trace sits on the user message when a reply stored no message of its own.
export type AdminMessage = Message & { trace: Trace | null };

export type AdminChat = { id: string; title: string; user: { id: string; username: string }; agent: string | null; messages: AdminMessage[] };

// `billed` is false on the flat-rate Token Plan, where `usd` is only what the tokens would cost at list price.
export type Cost = { usd: number; billed: boolean };

export type ModelUsage = {
  model: string;
  replies: number;
  input_tokens: number;
  cached_input_tokens: number;
  output_tokens: number;
  cost: Cost | null;
};

// `usd` is billed spend only; Token Plan replies count as replies but add nothing.
export type UserUsage = { name: string; replies: number; usd: number };

export type PlanUsage = {
  serper: { balance: number } | null;
  moonshot: { balance: number | null } | null;
  deepseek: { balance: number | null } | null;
  models: { today: ModelUsage[]; month: ModelUsage[] };
  users: { today: UserUsage[]; month: UserUsage[] };
  // Named "Agent (owner)".
  agents: { today: UserUsage[]; month: UserUsage[] };
  quota_exhausted: { at: string; error: string } | null;
  console_url: string;
};

export type Grade = "again" | "hard" | "good" | "easy";

export type NewCard = { front: string; back: string; source_title?: string; source_url?: string; page?: number };

export type StudyCard = {
  id: string;
  deck: string;
  front: string;
  back: string;
  source_title: string | null;
  source_url: string | null;
  page: number | null;
  reps: number;
  due_on: string;
};

export type StudyOverview = {
  cards: number;
  due: number;
  next_due: string | null;
  quizzes: { title: string; score: number; total: number; missed: string[]; taken_at: string }[];
};

export type DocVersion = { id: number; author: "dancho" | "person"; note: string; chars: number; created_at: string };

export type ChatDocument = {
  id: string;
  chat_id: string;
  message_id: string | null;
  title: string;
  sources: Source[];
  markdown: string;
  version: number;
  versions: DocVersion[];
};

export type DocumentSummary = { id: string; title: string; message_id: string | null; updated_at: string };

// Private Drive files through a connected Google account, when the server has it set up.
export type GoogleStatus = { available: boolean; connected: boolean; client_id?: string; picker_key?: string; app_id?: string };

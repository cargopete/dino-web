// Wire types from RFC-0001 to RFC-0004.

export type Source = { title: string; url: string; snippet: string };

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
};

export type FileRef = { id: string; url: string; name: string; media_type: string };

export type Model = { key: string; name: string; vision: boolean; default: boolean };

export type Upload = { id: string; url: string; media_type: string };

export type ToolInput = { query?: string; url?: string; prompt?: string; image?: string; title?: string };

export type Rating = 1 | -1;

export type Feedback = { rating: Rating; comment: string | null };

export type ChatSummary = { id: string; title: string; updated_at: string };

export type Chat = ChatSummary & { messages: Message[] };

export type StreamEvent =
  | { event: "user"; data: Message }
  | { event: "text"; data: { text: string } }
  | { event: "reasoning"; data: { text: string } }
  | { event: "tool"; data: { id: string; name: string; input: ToolInput } }
  | { event: "tool_done"; data: { id: string; ok: boolean; summary: string } }
  | { event: "sources"; data: { sources: Source[] } }
  | { event: "image"; data: ImageRef & { prompt: string } }
  | { event: "file"; data: FileRef }
  | { event: "memory"; data: { memory: string } }
  | { event: "title"; data: { title: string } }
  | { event: "done"; data: Message }
  | { event: "error"; data: { message: string } };

// RFC-0005: lane events carry `lane` in their data, and `compared` closes the stream.
export type Lane = 0 | 1;

export type CompareEvent = StreamEvent | { event: "compared"; data: { chat_id: string } };

export type Me = {
  id: string;
  name: string;
  username: string | null;
  usage: { used: number; limit: number; images_used: number; images_limit: number };
  consent: Consent;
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
  chats: number;
  messages: number;
  thumbs_up: number;
  thumbs_down: number;
};

export type AdminChatSummary = { id: string; title: string; created_at: string; updated_at: string; messages: number };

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
  ending: "finished" | "stopped" | "failed";
  error: string | null;
  usage: { input_tokens: number; output_tokens: number; reasoning_tokens: number };
  reasoning: string;
  tools: TraceTool[];
};

// The trace sits on the user message when a reply stored no message of its own.
export type AdminMessage = Message & { trace: Trace | null };

export type AdminChat = { id: string; title: string; user: { id: string; username: string }; messages: AdminMessage[] };

export type ModelUsage = { model: string; replies: number; input_tokens: number; output_tokens: number };

export type PlanUsage = {
  serper: { balance: number } | null;
  qwen: { today: ModelUsage[]; month: ModelUsage[] };
  images: { today: number; month: number };
  quota_exhausted: { at: string; error: string } | null;
  console_url: string;
};

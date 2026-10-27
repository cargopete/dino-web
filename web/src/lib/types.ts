// Wire types from RFC-0001 and RFC-0002.

export type Source = { title: string; url: string; snippet: string };

export type Message = {
  id: string;
  role: "user" | "assistant";
  content: string;
  sources: Source[];
  created_at: string;
  feedback: Feedback | null;
};

export type Rating = 1 | -1;

export type Feedback = { rating: Rating; comment: string | null };

export type ChatSummary = { id: string; title: string; updated_at: string };

export type Chat = ChatSummary & { messages: Message[] };

export type StreamEvent =
  | { event: "user"; data: Message }
  | { event: "text"; data: { text: string } }
  | { event: "reasoning"; data: { text: string } }
  | { event: "tool"; data: { id: string; name: string; input: { query?: string; url?: string } } }
  | { event: "tool_done"; data: { id: string; ok: boolean; summary: string } }
  | { event: "sources"; data: { sources: Source[] } }
  | { event: "title"; data: { title: string } }
  | { event: "done"; data: Message }
  | { event: "error"; data: { message: string } };

export type Me = {
  id: string;
  name: string;
  username: string | null;
  usage: { used: number; limit: number };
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

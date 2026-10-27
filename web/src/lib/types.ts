// Wire types from RFC-0001.

export type Source = { title: string; url: string; snippet: string };

export type Message = {
  id: string;
  role: "user" | "assistant";
  content: string;
  sources: Source[];
  created_at: string;
};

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
};

import { readSse } from "./sse";
import type { Chat, ChatSummary, StreamEvent } from "./types";

// Empty means same origin, through the Next rewrite.
const BASE = (process.env.NEXT_PUBLIC_API_URL ?? "").replace(/\/$/, "");

export class ApiError extends Error {}

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${BASE}/api${path}`, {
    ...init,
    headers: { "content-type": "application/json", ...init?.headers },
  });
  if (!res.ok) throw new ApiError(await errorText(res));
  return (res.status === 204 ? undefined : await res.json()) as T;
}

async function errorText(res: Response): Promise<string> {
  try {
    const body = (await res.json()) as { error?: string };
    if (body.error) return body.error;
  } catch {}
  return `${res.status} ${res.statusText}`;
}

export const api = {
  listChats: () => call<ChatSummary[]>("/chats"),
  createChat: () => call<ChatSummary>("/chats", { method: "POST", body: "{}" }),
  getChat: (id: string) => call<Chat>(`/chats/${id}`),
  renameChat: (id: string, title: string) =>
    call<ChatSummary>(`/chats/${id}`, { method: "PATCH", body: JSON.stringify({ title }) }),
  deleteChat: (id: string) => call<void>(`/chats/${id}`, { method: "DELETE" }),
};

export async function* sendMessage(
  id: string,
  content: string,
  signal: AbortSignal,
): AsyncGenerator<StreamEvent> {
  const res = await fetch(`${BASE}/api/chats/${id}/messages`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "text/event-stream" },
    body: JSON.stringify({ content }),
    signal,
  });
  if (!res.ok || !res.body) throw new ApiError(await errorText(res));
  for await (const raw of readSse(res.body)) {
    let data: unknown;
    try {
      data = JSON.parse(raw.data);
    } catch {
      continue;
    }
    yield { event: raw.event, data } as StreamEvent;
  }
}

import type { Feedback, Message, Source, StreamEvent } from "./types";

export type ToolStatus = "running" | "ok" | "failed";

export type Part =
  | { kind: "text"; text: string }
  | { kind: "reasoning"; text: string }
  | { kind: "tool"; id: string; name: string; input: { query?: string; url?: string }; status: ToolStatus; summary?: string };

export type Turn = {
  key: string;
  role: "user" | "assistant";
  parts: Part[];
  sources: Source[];
  streaming?: boolean;
  stopped?: boolean;
  error?: string;
  // The stored message, once there is one: feedback needs it.
  messageId?: string;
  feedback?: Feedback | null;
};

export function fromMessage(m: Message): Turn {
  return {
    key: m.id,
    role: m.role,
    parts: [{ kind: "text", text: m.content }],
    sources: m.sources,
    messageId: m.id,
    feedback: m.feedback ?? null,
  };
}

export function textOf(turn: Turn): string {
  return turn.parts.map((p) => (p.kind === "text" ? p.text : "")).join("");
}

function appendText(parts: Part[], kind: "text" | "reasoning", text: string): Part[] {
  const last = parts.at(-1);
  if (last?.kind === kind) return [...parts.slice(0, -1), { kind, text: last.text + text }];
  return [...parts, { kind, text }];
}

function mergeSources(a: Source[], b: Source[]): Source[] {
  const seen = new Set(a.map((s) => s.url));
  return [...a, ...b.filter((s) => !seen.has(s.url))];
}

// Applies one stream event to the in-flight assistant turn.
export function applyEvent(turn: Turn, ev: StreamEvent): Turn {
  switch (ev.event) {
    case "text":
    case "reasoning":
      return { ...turn, parts: appendText(turn.parts, ev.event, ev.data.text) };
    case "tool":
      return { ...turn, parts: [...turn.parts, { kind: "tool", ...ev.data, status: "running" }] };
    case "tool_done":
      return {
        ...turn,
        parts: turn.parts.map((p) =>
          p.kind === "tool" && p.id === ev.data.id
            ? { ...p, status: ev.data.ok ? "ok" : "failed", summary: ev.data.summary }
            : p,
        ),
      };
    case "sources":
      return { ...turn, sources: mergeSources(turn.sources, ev.data.sources) };
    case "done": {
      const final = ev.data;
      // The stored message is authoritative; keep the tool rows unless the text disagrees.
      const parts =
        textOf(turn) === final.content
          ? turn.parts
          : [...turn.parts.filter((p) => p.kind !== "text"), { kind: "text" as const, text: final.content }];
      return {
        ...turn,
        parts,
        sources: final.sources.length ? final.sources : turn.sources,
        streaming: false,
        messageId: final.id,
        feedback: final.feedback ?? null,
      };
    }
    case "error":
      return { ...turn, error: ev.data.message, streaming: false };
    default:
      return turn;
  }
}

export function settle(turn: Turn): Turn {
  return {
    ...turn,
    streaming: false,
    parts: turn.parts.map((p) => (p.kind === "tool" && p.status === "running" ? { ...p, status: "failed", summary: "interrupted" } : p)),
  };
}

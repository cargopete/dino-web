import type { Feedback, FileRef, ImageRef, Message, Source, StreamEvent, ToolInput } from "./types";

export type ToolStatus = "running" | "ok" | "failed";

export type Part =
  | { kind: "text"; text: string }
  | { kind: "reasoning"; text: string }
  | { kind: "tool"; id: string; name: string; input: ToolInput; status: ToolStatus; summary?: string }
  | { kind: "image"; id: string; url: string; prompt?: string }
  | ({ kind: "file" } & FileRef);

export type Turn = {
  key: string;
  role: "user" | "assistant";
  parts: Part[];
  sources: Source[];
  // Photos and documents a person sent; generated ones are parts of the reply.
  images?: ImageRef[];
  files?: FileRef[];
  model?: string | null;
  streaming?: boolean;
  stopped?: boolean;
  error?: string;
  // The stored message, once there is one: feedback needs it.
  messageId?: string;
  feedback?: Feedback | null;
};

const imageParts = (images: ImageRef[]): Part[] => images.map((i) => ({ kind: "image", id: i.id, url: i.url }));
const fileParts = (files: FileRef[]): Part[] => files.map((f) => ({ kind: "file", ...f }));

export function fromMessage(m: Message): Turn {
  const images = m.images ?? [];
  const user = m.role === "user";
  return {
    key: m.id,
    role: m.role,
    parts: user ? [{ kind: "text", text: m.content }] : [...imageParts(images), { kind: "text", text: m.content }, ...fileParts(m.files ?? [])],
    sources: m.sources,
    images: user ? images : undefined,
    files: user ? (m.files ?? []) : undefined,
    model: m.model ?? null,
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
    case "image":
      return { ...turn, parts: [...turn.parts, { kind: "image", ...ev.data }] };
    case "file":
      return { ...turn, parts: [...turn.parts, { kind: "file", ...ev.data }] };
    case "done": {
      const final = ev.data;
      // The stored message is authoritative; keep the tool rows unless the text disagrees.
      const kept =
        textOf(turn) === final.content
          ? turn.parts
          : [...turn.parts.filter((p) => p.kind !== "text"), { kind: "text" as const, text: final.content }];
      const shown = new Set(kept.flatMap((p) => (p.kind === "image" || p.kind === "file" ? [p.id] : [])));
      const parts = [
        ...imageParts((final.images ?? []).filter((i) => !shown.has(i.id))),
        ...kept,
        ...fileParts((final.files ?? []).filter((f) => !shown.has(f.id))),
      ];
      return {
        ...turn,
        parts,
        model: final.model ?? turn.model,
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

export type Row = { kind: "turn"; turn: Turn } | { kind: "pair"; turns: [Turn, Turn] };

// A question followed by exactly two answers from different models is a comparison
// (RFC-0005), whether it is streaming or was loaded from a stored chat. A stored one comes
// in the order the answers finished, so both are put in `order` (the offered models) to look alike.
export function rows(turns: Turn[], order: string[] = []): Row[] {
  const rank = (t: Turn) => order.indexOf(t.model ?? "");
  const out: Row[] = [];
  for (let i = 0; i < turns.length; i++) {
    const [prev, a, b, next] = [turns[i - 1], turns[i], turns[i + 1], turns[i + 2]];
    if (prev?.role === "user" && a.role === "assistant" && b?.role === "assistant" && next?.role !== "assistant" && a.model !== b.model) {
      out.push({ kind: "pair", turns: rank(b) >= 0 && rank(b) < rank(a) ? [b, a] : [a, b] });
      i++;
    } else out.push({ kind: "turn", turn: a });
  }
  return out;
}

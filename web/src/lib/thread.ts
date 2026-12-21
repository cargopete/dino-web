import type { Feedback, FileRef, ImageRef, Message, ReplyCost, Source, StreamEvent, ToolInput } from "./types";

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
  insteadOf?: string;
  streaming?: boolean;
  stopped?: boolean;
  // How many private details a sensitive chat masked in this message.
  masked?: number;
  // Sent while a reply was being written, and not yet taken in or answered.
  queued?: boolean;
  error?: string;
  /** Every model is out of money or quota. */
  spent?: boolean;
  // The stored message, once there is one: feedback needs it.
  messageId?: string;
  feedback?: Feedback | null;
  suggestions?: string[];
  // This reply began a new subject, which can be moved to a chat of its own; the chat's new title.
  newSubject?: string;
  // The model stopped at its output limit.
  truncated?: boolean;
  // What the reply cost, and a research reply's cap.
  cost?: ReplyCost;
  // It ran out of time to look things up, so it can be asked again as research.
  offerResearch?: boolean;
  // Stands in for a reply that never arrived; `retry` is the question to send again.
  interrupted?: { retry: string };
};

const TAGS = ["<suggestions>", "<topic>"];

// The suggestions and topic tags stream in as text; the server takes them off
// once the reply is done, so they are hidden from the first "<".
export function withoutSuggestions(text: string): string {
  const at = text.lastIndexOf("<");
  if (at < 0) return text;
  const tail = text.slice(at);
  const found = TAGS.map((tag) => text.indexOf(tag)).filter((i) => i >= 0);
  if (found.length) return text.slice(0, Math.min(...found)).trimEnd();
  return TAGS.some((tag) => tag.startsWith(tail)) ? text.slice(0, at).trimEnd() : text;
}

// A chunk can end mid-word, and "положениет" waits on screen for the next one,
// so a streaming reply shows only whole words. It also stops short of a word
// half in Latin, "мrazове", which the server spells right once the reply is done.
export function wholeWords(text: string): string {
  const mixed = text.match(/[\p{L}\p{M}]*(?:\p{Script=Cyrillic}[\p{L}\p{M}]*[a-zA-Z]|[a-zA-Z][\p{L}\p{M}]*\p{Script=Cyrillic})/u);
  const shown = mixed ? text.slice(0, mixed.index) : text;
  const tail = shown.match(/[\p{L}\p{M}\p{N}'’-]+$/u);
  return (tail ? shown.slice(0, tail.index) : shown).trimEnd();
}

const CITE = /[ \t]*\[cite ?:[^\]\n]*\]/gi;
const OPEN_CITE = /[ \t]*\[(?:c(?:i(?:t(?:e(?: ?(?::[^\]\n]*)?)?)?)?)?)?$/i;

// A `[cite: file, p. 3]` mark becomes a numbered link only once the reply is
// done, so while it streams the marks are hidden, a half-written one included.
export function withoutCites(text: string): string {
  let fenced = false;
  return text
    .split("\n")
    .map((line, i, lines) => {
      if (line.trimStart().startsWith("```")) fenced = !fenced;
      if (fenced) return line;
      const done = line.replace(CITE, "");
      return i === lines.length - 1 ? done.replace(OPEN_CITE, "") : done;
    })
    .join("\n");
}

const imageParts = (images: ImageRef[]): Part[] => images.map((i) => ({ kind: "image", id: i.id, url: i.url }));
const fileParts = (files: FileRef[]): Part[] => files.map((f) => ({ kind: "file", ...f }));

// Older saved replies and interrupted streams can bypass server-side parsing.
function recoverSuggestions(turn: Turn, interrupted = false): Turn {
  if (turn.role !== "assistant") return turn;
  if (!turn.parts.some((p) => p.kind === "text" && p.text.includes(interrupted ? "<" : TAGS[0]))) return turn;
  const chips = new Set(turn.suggestions);
  const parts = turn.parts.map((part) => {
    if (part.kind !== "text") return part;
    const text = part.text.replace(/<suggestions>([\s\S]*?)(?:<\/suggestions>|(?=<suggestions>|$))/g, (_, body: string) => {
      const end = body.lastIndexOf("<");
      if (end >= 0 && "</suggestions>".startsWith(body.slice(end))) body = body.slice(0, end);
      for (const item of body.split(/[|\n]/)) {
        const chip = item.trim().replace(/^[-*]+/, "").trim();
        if (chip && [...chip].length <= 80) chips.add(chip);
      }
      return "";
    });
    const end = text.lastIndexOf("<");
    const visible = interrupted && end >= 0 && TAGS[0].startsWith(text.slice(end)) ? text.slice(0, end) : text;
    return visible === part.text ? part : { ...part, text: visible.trimEnd() };
  });
  return { ...turn, parts, suggestions: [...chips].slice(0, 4) };
}

export function fromMessage(m: Message): Turn {
  const images = m.images ?? [];
  const user = m.role === "user";
  return recoverSuggestions({
    key: m.id,
    role: m.role,
    parts: user ? [{ kind: "text", text: m.content }] : [...imageParts(images), { kind: "text", text: m.content }, ...fileParts(m.files ?? [])],
    sources: m.sources,
    images: user ? images : undefined,
    files: user ? (m.files ?? []) : undefined,
    model: m.model ?? null,
    insteadOf: m.instead_of,
    messageId: m.id,
    feedback: m.feedback ?? null,
    suggestions: m.suggestions ?? [],
    truncated: m.truncated === true,
    cost: m.cost,
  });
}

// A branch's turns as this page already has them, shown until its own are loaded.
// Their ids are the original chat's, so nothing may rate or branch from them meanwhile.
export function copiedUpTo(turns: Turn[], reply: string): Turn[] {
  const at = turns.findIndex((t) => t.messageId === reply);
  if (at < 0) return [];
  return turns.slice(0, at + 1).map((t) => ({ ...t, messageId: undefined, suggestions: [], newSubject: undefined }));
}

// An agent's opening message, shown before its chat is made with the first question.
export function openingTurn(text: string): Turn {
  return { key: "opening", role: "assistant", parts: [{ kind: "text", text }], sources: [] };
}

// A question at the end of a chat with no reply and none being written was cut off.
export function withInterruption(turns: Turn[], answering: boolean, key: string): Turn[] {
  const last = turns.at(-1);
  if (!last || last.role !== "user" || answering) return turns;
  const interrupted = { retry: textOf(last) };
  return [...turns, { key, role: "assistant", parts: [], sources: [], interrupted }];
}

export function textOf(turn: Turn): string {
  return turn.parts.map((p) => (p.kind === "text" ? p.text : "")).join("");
}

// What Copy puts on the clipboard: the reply's Markdown, without any trailing tags.
export function copyableText(turn: Turn): string {
  const text = turn.parts.flatMap((p) => (p.kind === "text" && p.text.trim() ? [p.text.trim()] : [])).join("\n\n");
  return withoutSuggestions(text).trim();
}

// Space above a turn: close to the question it answers, wide before the next exchange.
export function spaceBefore(turns: Turn[], i: number): "none" | "answer" | "exchange" {
  if (i === 0) return "none";
  return turns[i].role === "assistant" && turns[i - 1].role === "user" ? "answer" : "exchange";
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
    case "tool": {
      // A file's row arrives twice: empty when the model starts writing it, then with its title.
      const known = turn.parts.some((p) => p.kind === "tool" && p.id === ev.data.id);
      if (!known) return { ...turn, parts: [...turn.parts, { kind: "tool", ...ev.data, status: "running" }] };
      return { ...turn, parts: turn.parts.map((p) => (p.kind === "tool" && p.id === ev.data.id ? { ...p, input: ev.data.input } : p)) };
    }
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
    case "file":
      return { ...turn, parts: [...turn.parts, { kind: "file", ...ev.data }] };
    case "image":
      return { ...turn, parts: [...turn.parts, { kind: "image", ...ev.data }] };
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
      return recoverSuggestions({
        ...turn,
        parts,
        model: final.model ?? turn.model,
        insteadOf: final.instead_of,
        sources: final.sources.length ? final.sources : turn.sources,
        streaming: false,
        messageId: final.id,
        feedback: final.feedback ?? null,
        suggestions: final.suggestions ?? [],
        truncated: final.truncated === true,
        cost: final.cost,
        offerResearch: final.offer_research === true,
      });
    }
    case "error":
      return recoverSuggestions({ ...turn, error: ev.data.message, spent: ev.data.code === "allowance_spent", streaming: false }, true);
    default:
      return turn;
  }
}

export function settle(turn: Turn): Turn {
  return recoverSuggestions({
    ...turn,
    streaming: false,
    parts: turn.parts.map((p) => (p.kind === "tool" && p.status === "running" ? { ...p, status: "failed", summary: "interrupted" } : p)),
  }, true);
}

// A question the running reply took in goes above that reply, where the saved
// chat has it too.
export function foldIn(turns: Turn[], userKey: string, sent: Message, keepFiles: boolean): Turn[] {
  const at = turns.findIndex((t) => t.key === userKey);
  if (at < 0) return turns;
  const asked: Turn = {
    ...turns[at],
    queued: false,
    images: keepFiles ? turns[at].images : (sent.images ?? turns[at].images),
    files: keepFiles ? turns[at].files : (sent.files ?? turns[at].files),
  };
  const rest = turns.filter((_, i) => i !== at);
  let reply = -1;
  for (let i = Math.min(at, rest.length) - 1; i >= 0; i--) {
    if (rest[i].role === "assistant" && rest[i].streaming) {
      reply = i;
      break;
    }
  }
  if (reply < 0) return turns.map((t, i) => (i === at ? asked : t));
  return [...rest.slice(0, reply), asked, ...rest.slice(reply)];
}

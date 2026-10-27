import type { Part } from "@/lib/thread";
import { hostOf } from "@/lib/url";
import { IconCheck, IconCross, IconPage, IconSearch } from "./Icons";

type Tool = Extract<Part, { kind: "tool" }>;

function describe(tool: Tool): { verb: string; object: string } {
  const running = tool.status === "running";
  if (tool.name === "web_search") {
    return { verb: running ? "Searching Google for" : "Searched Google for", object: tool.input.query ?? "" };
  }
  if (tool.name === "web_fetch") {
    return { verb: running ? "Reading" : "Read", object: tool.input.url ? hostOf(tool.input.url) : "" };
  }
  return { verb: running ? `Running ${tool.name}` : `Ran ${tool.name}`, object: "" };
}

export function ToolRow({ tool }: { tool: Tool }) {
  const { verb, object } = describe(tool);
  const Glyph = tool.name === "web_search" ? IconSearch : IconPage;
  return (
    <div className="flex min-w-0 items-center gap-2.5 py-1 text-sm text-muted" title={tool.input.url ?? tool.input.query}>
      <Glyph width={15} height={15} className="shrink-0 text-faint" />
      <span className="min-w-0 truncate">
        {verb} {object && <span className="text-ink">{tool.name === "web_search" ? `"${object}"` : object}</span>}
        {tool.status === "running" && <span aria-hidden="true">...</span>}
      </span>
      <Status tool={tool} />
    </div>
  );
}

function Status({ tool }: { tool: Tool }) {
  if (tool.status === "running") {
    return <span className="pulse ml-auto size-1.5 shrink-0 rounded-full bg-rust" aria-label="running" />;
  }
  const ok = tool.status === "ok";
  return (
    <span className={`label ml-auto flex shrink-0 items-center gap-1 ${ok ? "text-ok" : "text-warn"}`}>
      {ok ? <IconCheck width={13} height={13} /> : <IconCross width={13} height={13} />}
      <span className="hidden max-w-[16rem] truncate normal-case tracking-normal sm:inline">
        {tool.summary || (ok ? "done" : "failed")}
      </span>
      <span className="sm:hidden">{ok ? "done" : "failed"}</span>
    </span>
  );
}

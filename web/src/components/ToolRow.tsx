import { useI18n, type Strings } from "@/lib/i18n";
import type { Part } from "@/lib/thread";
import { hostOf } from "@/lib/url";
import { IconCheck, IconCross, IconImage, IconPage, IconSearch } from "./Icons";

type Tool = Extract<Part, { kind: "tool" }>;

function describe(tool: Tool, t: Strings): { verb: string; object: string } {
  const running = tool.status === "running";
  if (tool.name === "web_search") {
    return { verb: running ? t.searching : t.searched, object: tool.input.query ?? "" };
  }
  if (tool.name === "generate_image") {
    return { verb: running ? t.drawing : t.drew, object: tool.input.prompt ?? "" };
  }
  if (tool.name === "edit_image") {
    return { verb: running ? t.editingImage : t.editedImage, object: tool.input.prompt ?? "" };
  }
  if (tool.name === "search_project") {
    return { verb: running ? t.searchingProject : t.searchedProject, object: tool.input.query ?? "" };
  }
  if (tool.name === "list_project_files") {
    return { verb: running ? t.listingProject : t.listedProject, object: tool.input.about ?? tool.input.folder ?? "" };
  }
  if (tool.name === "view_project_page") {
    const object = [tool.input.name, tool.input.page].filter(Boolean).join(", ");
    return { verb: running ? t.lookingAtPage : t.lookedAtPage, object };
  }
  if (tool.name === "read_project_file" || tool.name === "cover_project_file") {
    return { verb: running ? t.reading : t.read, object: tool.input.name ?? "" };
  }
  if (tool.name === "web_fetch") {
    return { verb: running ? t.reading : t.read, object: tool.input.url ? hostOf(tool.input.url) : "" };
  }
  if (tool.name === "make_document") {
    return { verb: running ? t.writingDocument : t.wroteDocument, object: tool.input.title ?? "" };
  }
  if (tool.name === "write_document") {
    return { verb: running ? t.writingDocument : t.wroteDocument, object: tool.input.title ?? "" };
  }
  if (tool.name === "edit_document") {
    return { verb: running ? t.editingDocument : t.editedDocument, object: tool.input.title ?? "" };
  }
  if (tool.name === "add_to_document") {
    return { verb: running ? t.addingToDocument : t.addedToDocument, object: tool.input.title ?? "" };
  }
  if (tool.name === "make_slides") {
    return { verb: running ? t.makingSlides : t.madeSlides, object: tool.input.title ?? "" };
  }
  if (tool.name === "edit_slides") {
    return { verb: running ? t.editingSlides : t.editedSlides, object: tool.input.deck ?? tool.input.title ?? "" };
  }
  if (tool.name === "food_diary") {
    return { verb: tool.input.action === "save_day" ? t.savedToDiary : t.readDiary, object: tool.input.day ?? "" };
  }
  if (tool.name === "sofia_transport") {
    const object = [tool.input.line, tool.input.stop].filter(Boolean).join(", ");
    return { verb: running ? t.checkingTimetable : t.checkedTimetable, object };
  }
  if (tool.name === "flight_prices") {
    const object = [tool.input.from, tool.input.to].filter(Boolean).join(" → ");
    return { verb: running ? t.checkingFares : t.checkedFares, object };
  }
  if (tool.name === "hotel_prices") {
    return { verb: running ? t.checkingHotels : t.checkedHotels, object: tool.input.query ?? "" };
  }
  if (tool.name === "news") {
    return { verb: running ? t.readingHeadlines : t.readHeadlines, object: "" };
  }
  if (tool.name === "bg_mamma") {
    return { verb: running ? t.readingBgmamma : t.readBgmamma, object: "" };
  }
  if (tool.name === "weather") {
    return { verb: running ? t.checkingWeather : t.checkedWeather, object: tool.input.place ?? "" };
  }
  if (tool.name === "make_spreadsheet") {
    return { verb: running ? t.makingSpreadsheet : t.madeSpreadsheet, object: tool.input.title ?? "" };
  }
  if (tool.name === "update_memory") {
    return { verb: running ? t.remembering : t.remembered, object: "" };
  }
  return { verb: running ? t.running(tool.name) : t.ran(tool.name), object: "" };
}

export function ToolRow({ tool }: { tool: Tool }) {
  const { t } = useI18n();
  if (tool.name === "plan_research") return <Plan tool={tool} />;
  const { verb, object } = describe(tool, t);
  const Glyph = tool.name === "web_search" || tool.name === "search_project" ? IconSearch : tool.name.endsWith("_image") ? IconImage : IconPage;
  const quoted = tool.name !== "web_fetch";
  return (
    <div className="flex min-w-0 items-center gap-2.5 py-1 text-sm text-muted" title={tool.input.url ?? tool.input.query ?? tool.input.prompt}>
      <Glyph width={15} height={15} className="shrink-0 text-faint" />
      <span className="min-w-0 truncate">
        {verb}
        {object && <> <span className="text-ink">{quoted ? `"${object}"` : object}</span></>}
        {tool.status === "running" && <span aria-hidden="true">...</span>}
      </span>
      <Status tool={tool} />
    </div>
  );
}

// A research reply's sub-questions, shown as the plan it works through.
function Plan({ tool }: { tool: Tool }) {
  const { t } = useI18n();
  const questions = (tool.input.questions ?? []).filter((q) => typeof q === "string" && q.trim());
  return (
    <div className="my-1 rounded-[10px] border border-line bg-elev px-3.5 py-2.5 text-sm">
      <div className="flex items-center gap-2.5 text-muted">
        <IconSearch width={15} height={15} className="shrink-0 text-faint" />
        <span>{t.researchPlan}</span>
        <Status tool={{ ...tool, summary: undefined }} />
      </div>
      {questions.length > 0 && (
        <ol className="mt-1.5 ml-6 list-decimal text-ink marker:text-faint">
          {questions.map((q) => (
            <li key={q}>{q}</li>
          ))}
        </ol>
      )}
    </div>
  );
}

function Status({ tool }: { tool: Tool }) {
  const { t } = useI18n();
  if (tool.status === "running") {
    return <span className="pulse ml-auto size-1.5 shrink-0 rounded-full bg-accent" aria-label="running" />;
  }
  const ok = tool.status === "ok";
  return (
    <span className={`label ml-auto flex shrink-0 items-center gap-1 ${ok ? "text-ok" : "text-warn"}`}>
      {ok ? <IconCheck width={13} height={13} /> : <IconCross width={13} height={13} />}
      <span className="hidden max-w-[16rem] truncate normal-case tracking-normal sm:inline">
        {tool.summary || (ok ? t.done : t.failed)}
      </span>
      <span className="sm:hidden">{ok ? t.done : t.failed}</span>
    </span>
  );
}

"use client";

import { DOCX_TYPE, docxFromMarkdown, filename, titleOf } from "@/lib/docx";
import { type Strings, useI18n } from "@/lib/i18n";
import { markdownFile } from "@/lib/markdown";
import { studyAsMarkdown } from "@/lib/study";
import type { Turn } from "@/lib/thread";
import { IconDownload } from "./Icons";
import { PRIMARY } from "./SaveAsPdf";

export function SaveAsWord({ turn, primary }: { turn: Turn; primary?: boolean }) {
  const { t } = useI18n();
  const save = () => {
    const markdown = markdownOf(turn, t);
    const bytes = docxFromMarkdown(markdown, turn.sources, t.sources);
    download(new Blob([bytes as BlobPart], { type: DOCX_TYPE }), filename(titleOf(markdown), "docx"));
  };
  return (
    <button
      type="button"
      onClick={save}
      title={t.saveAsWord}
      className={primary ? PRIMARY : "label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink"}
    >
      <IconDownload width={13} height={13} />
      {t.saveAsWord}
    </button>
  );
}

export function SaveAsMarkdown({ turn }: { turn: Turn }) {
  const { t } = useI18n();
  const save = () => {
    const markdown = markdownOf(turn, t);
    download(new Blob([markdownFile(markdown, turn.sources, t.sources)], { type: "text/markdown;charset=utf-8" }), filename(titleOf(markdown), "md"));
  };
  return (
    <button
      type="button"
      onClick={save}
      title={t.saveAsMarkdown}
      className="label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink"
    >
      <IconDownload width={13} height={13} />
      {t.saveAsMarkdown}
    </button>
  );
}

// A quiz or a set of cards is written out as text, not as the block the page draws.
export function markdownOf(turn: Turn, t: Strings): string {
  const text = turn.parts
    .flatMap((p) => (p.kind === "text" && p.text.trim() ? [p.text.trim()] : []))
    .join("\n\n");
  return studyAsMarkdown(text, { answers: t.quizAnswers, page: t.atPage, front: t.cardFront, back: t.cardBack, sources: turn.sources });
}

export function download(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

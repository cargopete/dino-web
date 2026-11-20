"use client";

import { DOCX_TYPE, docxFromMarkdown, filename, titleOf } from "@/lib/docx";
import type { Strings } from "@/lib/i18n";
import { markdownFile } from "@/lib/markdown";
import { studyAsMarkdown } from "@/lib/study";
import type { Turn } from "@/lib/thread";

export function saveWord(turn: Turn, t: Strings) {
  const markdown = markdownOf(turn, t);
  const bytes = docxFromMarkdown(markdown, turn.sources);
  download(new Blob([bytes as BlobPart], { type: DOCX_TYPE }), filename(titleOf(markdown), "docx"));
}

export function saveMarkdown(turn: Turn, t: Strings) {
  const markdown = markdownOf(turn, t);
  download(new Blob([markdownFile(markdown, turn.sources)], { type: "text/markdown;charset=utf-8" }), filename(titleOf(markdown), "md"));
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

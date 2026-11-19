"use client";

import { useState } from "react";
import { DOCX_TYPE, docxFromMarkdown, filename, titleOf } from "@/lib/docx";
import { useI18n } from "@/lib/i18n";
import type { Turn } from "@/lib/thread";
import { IconDownload } from "./Icons";
import { Badge } from "./Images";
import { savePdf } from "./SaveAsPdf";
import { download, markdownOf } from "./SaveAsWord";

// The report a student asked for as a file, handed over as one in the chat, like a made document.
export function ReportFile({ report, format }: { report: Turn; format: "pdf" | "docx" }) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const markdown = markdownOf(report, t);
  const name = filename(titleOf(markdown), format);
  const save = async () => {
    if (format === "docx") {
      download(new Blob([docxFromMarkdown(markdown, report.sources) as BlobPart], { type: DOCX_TYPE }), name);
      return;
    }
    setBusy(true);
    setFailed(false);
    setFailed(!(await savePdf(markdown, report.sources, titleOf(markdown))));
    setBusy(false);
  };
  return (
    <>
      <button
        type="button"
        onClick={() => void save()}
        disabled={busy}
        className="my-3 flex w-full max-w-sm items-center gap-3 rounded-[10px] border border-line bg-elev px-3.5 py-3 text-left transition-colors hover:border-line-hi disabled:opacity-60"
      >
        <Badge kind={format === "pdf" ? "PDF" : "DOCX"} />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-sm text-ink">{name}</span>
          <span className="label text-faint">{busy ? t.makingPdf : format === "pdf" ? t.pdfDocument : t.wordDocument}</span>
        </span>
        <IconDownload width={16} height={16} className="shrink-0 text-muted" />
      </button>
      {failed && <p role="status" className="text-sm text-rust">{t.pdfFailed}</p>}
    </>
  );
}

/* eslint-disable @next/next/no-img-element -- files are served by the API with the session cookie, which next/image would not send */
import { kindOf, type FileKind } from "@/lib/files";
import { useI18n } from "@/lib/i18n";
import type { FileRef, ImageRef } from "@/lib/types";
import { IconDownload } from "./Icons";

export function Photos({ images }: { images: ImageRef[] }) {
  const { t } = useI18n();
  return (
    <ul className="flex flex-wrap justify-end gap-2">
      {images.map((img, i) => (
        <li key={img.id}>
          <a href={img.url} target="_blank" rel="noopener noreferrer" className="block">
            <img
              src={img.url}
              alt={t.photo(i + 1)}
              className="size-24 rounded-[10px] border border-line bg-inset object-cover transition hover:border-line-hi"
            />
          </a>
        </li>
      ))}
    </ul>
  );
}

export function GeneratedImage({ url, prompt }: { url: string; prompt?: string }) {
  const { t } = useI18n();
  const label = prompt || t.generatedImage;
  return (
    <figure className="my-3">
      <a href={url} target="_blank" rel="noopener noreferrer" className="block">
        <img
          src={url}
          alt={label}
          title={label}
          width={1024}
          height={1024}
          className="h-auto w-full max-w-full rounded-[10px] border border-line bg-inset"
        />
      </a>
      <figcaption className="mt-1.5">
        <a href={`${url}${url.includes("?") ? "&" : "?"}download=1`} download className="label inline-flex items-center gap-1.5 text-faint hover:text-ink">
          <IconDownload width={13} height={13} />
          {t.download}
        </a>
      </figcaption>
    </figure>
  );
}

const TONE: Record<FileKind, string> = {
  PDF: "bg-wash-green text-ok",
  DOCX: "bg-wash-blue text-accent",
  PPTX: "bg-wash-rust text-rust",
  XLSX: "bg-wash-green text-ok",
  XLS: "bg-wash-green text-ok",
  ODS: "bg-wash-green text-ok",
  CSV: "bg-wash-green text-ok",
  ODT: "bg-wash-blue text-accent",
  ODP: "bg-wash-rust text-rust",
  EPUB: "bg-wash-blue text-accent",
  RTF: "bg-wash-blue text-accent",
  TXT: "bg-inset text-muted",
  MD: "bg-inset text-muted",
  HTML: "bg-inset text-muted",
  DOC: "bg-wash-blue text-accent",
  PPT: "bg-wash-rust text-rust",
};

// Any other kind, such as a file a sensitive chat read in the browser, is neutral.
export function Badge({ kind, small }: { kind: FileKind | string; small?: boolean }) {
  return (
    <span
      className={`grid shrink-0 place-items-center font-mono font-medium tracking-[0.04em] ${
        small ? "h-7 w-10 rounded-[6px] text-[0.75rem]" : "size-10 rounded-[8px] text-[0.75rem]"
      } ${TONE[kind as FileKind] ?? "bg-inset text-muted"}`}
      aria-hidden="true"
    >
      {kind}
    </span>
  );
}

// PDFs now open in the browser unless the link asks for the file itself.
const downloadUrl = (url: string) => `${url}${url.includes("?") ? "&" : "?"}download=1`;

// A document or deck a reply made: one tap downloads it under its title. With
// a PDF beside it, that comes first, since a phone may have nothing to open the original.
export function FileCard({ file }: { file: FileRef }) {
  const { t } = useI18n();
  const kind = kindOf(file.media_type, file.name) ?? "DOCX";
  if (file.pdf) {
    const button = "flex flex-1 items-center justify-center gap-2 rounded-[8px] border border-line px-3 py-2 text-sm transition-colors hover:border-line-hi";
    return (
      <div className="my-3 flex w-full max-w-sm flex-col gap-3 rounded-[10px] border border-line bg-elev px-3.5 py-3">
        <span className="flex min-w-0 items-center gap-3">
          <Badge kind={kind} />
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-sm text-ink">{file.name.replace(/\.[^.]+$/, "")}</span>
            <span className="label text-faint">{kind === "PPTX" ? t.presentation : t.wordDocument}</span>
          </span>
        </span>
        <span className="flex gap-2">
          <a href={downloadUrl(file.pdf)} download={file.name.replace(/\.[^.]+$/, ".pdf")} className={`${button} text-ink`}>
            <IconDownload width={14} height={14} className="shrink-0" />
            PDF
          </a>
          <a href={downloadUrl(file.url)} download={file.name} className={`${button} text-muted`}>
            <IconDownload width={14} height={14} className="shrink-0" />
            {kind} · {t.editable}
          </a>
        </span>
      </div>
    );
  }
  return (
    <a
      href={downloadUrl(file.url)}
      download={file.name}
      className="my-3 flex w-full max-w-sm items-center gap-3 rounded-[10px] border border-line bg-elev px-3.5 py-3 transition-colors hover:border-line-hi"
    >
      <Badge kind={kind} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm text-ink">{file.name}</span>
        <span className="label text-faint">{kind === "PPTX" || kind === "ODP" ? t.presentation : kind === "PDF" ? t.pdfDocument : ["XLSX", "XLS", "ODS", "CSV"].includes(kind) ? t.spreadsheet : t.wordDocument}</span>
      </span>
      <IconDownload width={16} height={16} className="shrink-0 text-muted" />
    </a>
  );
}

// The documents a person sent, compact and on their side of the thread.
export function FileChips({ files }: { files: FileRef[] }) {
  return (
    <ul className="flex max-w-[85%] flex-wrap justify-end gap-2">
      {files.map((f) => {
        const chip = "flex max-w-[16rem] items-center gap-2 rounded-[8px] border border-line bg-elev py-1.5 pr-3 pl-1.5 text-sm text-ink";
        const inner = (
          <>
            <Badge kind={kindOf(f.media_type, f.name) ?? label(f.name)} small />
            <span className="min-w-0 truncate">{f.name}</span>
          </>
        );
        return (
          <li key={f.id} className="min-w-0">
            {/* A file read in the browser was never uploaded, so there is nothing to fetch. */}
            {f.url ? (
              <a href={downloadUrl(f.url)} download={f.name} title={f.name} className={`${chip} transition-colors hover:border-line-hi`}>
                {inner}
              </a>
            ) : (
              <span title={f.name} className={chip}>
                {inner}
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

export const label = (name: string) => (name.split(".").pop() ?? "").slice(0, 4).toUpperCase() || "FILE";

/* eslint-disable @next/next/no-img-element -- files are served by the API with the session cookie, which next/image would not send */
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

const SLIDES = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

// A document or deck a reply made: one tap downloads it under its title.
export function FileCard({ file }: { file: FileRef }) {
  const { t } = useI18n();
  const slides = file.media_type === SLIDES;
  return (
    <a
      href={file.url}
      download={file.name}
      className="my-3 flex w-full max-w-sm items-center gap-3 rounded-[10px] border border-line bg-elev px-3.5 py-3 transition-colors hover:border-line-hi"
    >
      <span
        className={`grid size-10 shrink-0 place-items-center rounded-[8px] font-mono text-[0.68rem] font-medium tracking-[0.04em] ${
          slides ? "bg-wash-rust text-rust" : "bg-wash-blue text-accent"
        }`}
        aria-hidden="true"
      >
        {slides ? "PPTX" : "DOCX"}
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm text-ink">{file.name}</span>
        <span className="label text-faint">{slides ? t.presentation : t.wordDocument}</span>
      </span>
      <IconDownload width={16} height={16} className="shrink-0 text-muted" />
    </a>
  );
}

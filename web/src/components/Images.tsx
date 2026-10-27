/* eslint-disable @next/next/no-img-element -- files are served by the API with the session cookie, which next/image would not send */
import { useI18n } from "@/lib/i18n";
import type { ImageRef } from "@/lib/types";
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

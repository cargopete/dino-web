import { useI18n } from "@/lib/i18n";
import type { Source } from "@/lib/types";
import { hostOf, isProjectFile } from "@/lib/url";
import { IconChevron, IconPage } from "./Icons";

export function Sources({ sources }: { sources: Source[] }) {
  const { t } = useI18n();
  if (!sources.length) return null;
  const hosts = [...new Set(sources.filter((s) => !isProjectFile(s.url)).map((s) => hostOf(s.url)))].slice(0, 4);
  return (
    <details className="group mt-5" aria-label={t.sources}>
      <summary className="flex w-fit cursor-pointer list-none items-center gap-2 py-1 text-sm text-muted select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <IconChevron width={14} height={14} className="transition-transform duration-200 group-open:rotate-90" />
        <span>
          {t.sources} <span className="font-mono text-[0.75rem] text-faint">{sources.length}</span>
        </span>
        <span className="flex -space-x-1" aria-hidden="true">
          {hosts.map((host) => (
            <Favicon key={host} host={host} className="rounded-full ring-2 ring-bg" />
          ))}
        </span>
      </summary>
      <ol className="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {sources.map((s, i) => (
          <li key={s.url}>
            <SourceCard source={s} n={i + 1} />
          </li>
        ))}
      </ol>
    </details>
  );
}

function Favicon({ host, className = "rounded-sm" }: { host: string; className?: string }) {
  return (
    // eslint-disable-next-line @next/next/no-img-element -- tiny third-party favicon, nothing to optimise
    <img
      src={`https://www.google.com/s2/favicons?domain=${encodeURIComponent(host)}&sz=32`}
      alt=""
      width={14}
      height={14}
      loading="lazy"
      className={`shrink-0 ${className}`}
    />
  );
}

function SourceCard({ source, n }: { source: Source; n: number }) {
  const { t } = useI18n();
  const file = isProjectFile(source.url);
  // Passages of one file share a title, so their opening words tell them apart.
  const host = file ? source.snippet || t.projectFile : hostOf(source.url);
  return (
    <a
      href={source.url}
      target={file ? undefined : "_blank"}
      rel="noopener noreferrer"
      title={source.snippet || source.title}
      className="group flex h-full flex-col gap-1.5 rounded-[10px] border border-line bg-elev px-3 py-2.5 transition-colors duration-200 hover:border-line-hi"
    >
      <span className="line-clamp-2 text-sm leading-snug text-ink group-hover:text-accent">{source.title || host}</span>
      <span className="mt-auto flex min-w-0 items-center gap-1.5 text-xs text-muted">
        {file ? <IconPage width={14} height={14} className="shrink-0 text-faint" /> : <Favicon host={host} />}
        <span className="min-w-0 truncate">{host}</span>
        <span className="ml-auto font-mono text-[0.68rem] text-accent">{n}</span>
      </span>
    </a>
  );
}

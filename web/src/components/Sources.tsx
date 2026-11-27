import { useContext, useState } from "react";
import { byOrigin, type Numbered } from "@/lib/bgmamma";
import { useI18n } from "@/lib/i18n";
import type { Source } from "@/lib/types";
import { hostOf, isProjectFile } from "@/lib/url";
import { IconChevron, IconPage } from "./Icons";
import { SourceViewerContext, preload } from "./SourceViewer";

export function Sources({ sources }: { sources: Source[] }) {
  const { t } = useI18n();
  const view = useContext(SourceViewerContext);
  if (!sources.length) return null;
  const hosts = [...new Set(sources.filter((s) => !isProjectFile(s.url)).map((s) => hostOf(s.url)))].slice(0, 4);
  return (
    <details className="group mt-5" aria-label={t.sources} onToggle={(e) => view && e.currentTarget.open && sources.some((s) => preload(s.url))}>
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
      <Grouped sources={sources} />
    </details>
  );
}

function Grouped({ sources }: { sources: Source[] }) {
  const { t } = useI18n();
  const { forum, other } = byOrigin(sources);
  if (!forum.length) return <Cards items={other} />;
  return (
    <>
      <p className="mt-3 w-fit rounded-[6px] border border-pink-line bg-wash-pink px-2 py-0.5 font-mono text-[0.75rem] tracking-[0.06em] text-pink">{t.bgmammaSources}</p>
      <Cards items={forum} />
      {other.length > 0 && (
        <>
          <p className="mt-4 font-mono text-[0.75rem] tracking-[0.06em] text-muted">{t.otherSources}</p>
          <Cards items={other} />
        </>
      )}
    </>
  );
}

function Cards({ items }: { items: Numbered[] }) {
  return (
    <ol className="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
      {items.map(({ source, n }) => (
        <li key={source.url}>
          <SourceCard source={source} n={n} />
        </li>
      ))}
    </ol>
  );
}

const MAX_PICTURES = 6;

// The pictures of the pages a reply links to, so a shopping answer shows the
// things themselves. Only linked pages: a page merely read may be a rival's.
export function Pictures({ sources, text }: { sources: Source[]; text: string }) {
  const shown = sources.filter((s) => s.image && text.includes(s.url)).slice(0, MAX_PICTURES);
  if (!shown.length) return null;
  return (
    <ul className="mt-4 flex gap-2 overflow-x-auto pb-1">
      {shown.map((s) => (
        <Picture key={s.url} source={s} />
      ))}
    </ul>
  );
}

function Picture({ source }: { source: Source }) {
  const [failed, setFailed] = useState(false);
  if (failed) return null;
  return (
    <li className="w-36 shrink-0">
      <a
        href={source.url}
        target="_blank"
        rel="noopener noreferrer"
        title={source.title}
        className="group flex flex-col gap-1.5 rounded-[10px] border border-line bg-elev p-1.5 transition-colors duration-200 hover:border-line-hi"
      >
        {/* eslint-disable-next-line @next/next/no-img-element -- a shop's own picture, shown where it is */}
        <img
          src={source.image}
          alt={source.title}
          loading="lazy"
          referrerPolicy="no-referrer"
          onError={() => setFailed(true)}
          className="aspect-square w-full rounded-[6px] bg-inset object-cover"
        />
        <span className="line-clamp-2 px-0.5 text-xs leading-snug text-muted group-hover:text-accent">{source.title || hostOf(source.url)}</span>
      </a>
    </li>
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
  const view = useContext(SourceViewerContext);
  const file = isProjectFile(source.url);
  // Passages of one file share a title, so their opening words tell them apart.
  const host = file ? source.snippet || t.projectFile : hostOf(source.url);
  return (
    <a
      href={source.url}
      target="_blank"
      rel="noopener noreferrer"
      title={source.snippet || source.title}
      onPointerEnter={() => view && preload(source.url)}
      onFocus={() => view && preload(source.url)}
      onClick={(e) => {
        if (view && e.button === 0 && !e.metaKey && !e.ctrlKey && !e.shiftKey && view(source)) e.preventDefault();
      }}
      className={`group flex h-full flex-col gap-1.5 rounded-[10px] border bg-elev px-3 py-2.5 transition-colors duration-200 ${source.origin === "bgmamma" ? "border-pink-line" : "border-line hover:border-line-hi"}`}
    >
      <span className="line-clamp-2 text-sm leading-snug text-ink group-hover:text-accent">{source.title || host}</span>
      <span className="mt-auto flex min-w-0 items-center gap-1.5 text-xs text-muted">
        {file ? <IconPage width={14} height={14} className="shrink-0 text-faint" /> : <Favicon host={host} />}
        <span className="min-w-0 truncate">{host}</span>
        {source.read && !file && <span className="shrink-0 text-[0.75rem] text-faint">{t.sourceRead}</span>}
        <span className="ml-auto font-mono text-[0.75rem] text-accent">{n}</span>
      </span>
    </a>
  );
}

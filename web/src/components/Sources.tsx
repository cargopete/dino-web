import { useI18n } from "@/lib/i18n";
import type { Source } from "@/lib/types";
import { hostOf } from "@/lib/url";

export function Sources({ sources }: { sources: Source[] }) {
  const { t } = useI18n();
  if (!sources.length) return null;
  return (
    <section className="mt-5" aria-label={t.sources}>
      <p className="kicker mb-2.5">{t.sources}</p>
      <ol className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {sources.map((s, i) => (
          <li key={s.url}>
            <SourceCard source={s} n={i + 1} />
          </li>
        ))}
      </ol>
    </section>
  );
}

function SourceCard({ source, n }: { source: Source; n: number }) {
  const host = hostOf(source.url);
  return (
    <a
      href={source.url}
      target="_blank"
      rel="noopener noreferrer"
      title={source.snippet || source.title}
      className="group flex h-full flex-col gap-1.5 rounded-[10px] border border-line bg-elev px-3 py-2.5 transition-colors duration-200 hover:border-line-hi"
    >
      <span className="line-clamp-2 text-sm leading-snug text-ink group-hover:text-accent">{source.title || host}</span>
      <span className="mt-auto flex min-w-0 items-center gap-1.5 text-xs text-muted">
        {/* eslint-disable-next-line @next/next/no-img-element -- tiny third-party favicon, nothing to optimise */}
        <img
          src={`https://www.google.com/s2/favicons?domain=${encodeURIComponent(host)}&sz=32`}
          alt=""
          width={14}
          height={14}
          loading="lazy"
          className="shrink-0 rounded-sm"
        />
        <span className="min-w-0 truncate">{host}</span>
        <span className="ml-auto font-mono text-[0.68rem] text-accent">{n}</span>
      </span>
    </a>
  );
}

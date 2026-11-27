"use client";

import { useI18n, type Lang } from "@/lib/i18n";

const OPTIONS: { value: Lang; label: string; name: string }[] = [
  { value: "en", label: "EN", name: "English" },
  { value: "bg", label: "БГ", name: "Български" },
];

export function LangToggle() {
  const { lang, setLang, t } = useI18n();
  return (
    <div role="radiogroup" aria-label={t.language} className="flex shrink-0 rounded-[6px] border border-line-hi p-0.5">
      {OPTIONS.map((o) => {
        const on = o.value === lang;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            aria-label={o.name}
            title={o.name}
            onClick={() => setLang(o.value)}
            className={`rounded-[4px] px-2 py-1 font-mono text-[0.75rem] font-medium tracking-[0.06em] transition-colors ${
              on ? "bg-inset text-ink" : "text-muted hover:text-ink"
            }`}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

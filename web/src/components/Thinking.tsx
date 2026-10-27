import { useI18n } from "@/lib/i18n";
import { IconChevron } from "./Icons";

export function Thinking({ text, live }: { text: string; live: boolean }) {
  const { t } = useI18n();
  return (
    <details className="group my-1">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 py-1 text-sm text-muted select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <IconChevron width={14} height={14} className="transition-transform duration-200 group-open:rotate-90" />
        {live ? `${t.thinking}...` : t.thinking}
      </summary>
      <div className="mt-1 mb-2 border-l border-line-hi pl-3.5 text-sm leading-relaxed whitespace-pre-wrap text-muted">
        {text}
      </div>
    </details>
  );
}

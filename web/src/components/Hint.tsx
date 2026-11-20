import { useI18n } from "@/lib/i18n";
import { IconInfo } from "./Icons";

// A phone shows no title= tooltip, so the hint opens inline on a tap instead.
export function HintButton({ hint, open, onToggle }: { hint: string; open: boolean; onToggle: () => void }) {
  const { t } = useI18n();
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={open}
      aria-label={t.whatIsThis}
      title={hint}
      className={`grid size-6 shrink-0 place-items-center rounded-full transition-colors hover:text-ink ${open ? "text-accent" : "text-faint"}`}
    >
      <IconInfo width={14} height={14} />
    </button>
  );
}

export function HintText({ text, className = "" }: { text: string; className?: string }) {
  return <p className={`max-w-prose text-[0.8rem] leading-relaxed text-muted ${className}`}>{text}</p>;
}

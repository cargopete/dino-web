"use client";

import { useI18n } from "@/lib/i18n";
import type { Mode } from "@/lib/useChats";
import { IconGhost, IconLock } from "./Icons";

export function EmptyState({ onPick, mode }: { onPick: (prompt: string) => void; mode: Mode }) {
  const { t } = useI18n();
  const copy = {
    kept: { kicker: "dancho", title: t.heroTitle, body: t.heroBody },
    ghost: { kicker: t.ghostChat, title: t.ghostTitle, body: t.ghostBody },
    sensitive: { kicker: t.sensitiveChat, title: t.sensitiveTitle, body: t.sensitiveBody },
  }[mode];
  const Icon = mode === "sensitive" ? IconLock : IconGhost;
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="rise mx-auto flex min-h-full w-full max-w-3xl flex-col justify-center px-4 py-10 sm:px-6">
        <p className="kicker mb-3 flex items-center gap-2">
          {mode !== "kept" && <Icon width={14} height={14} />}
          {copy.kicker}
        </p>
        <h1 className="max-w-[16ch] text-[clamp(1.9rem,5vw,2.8rem)] leading-[1.1] font-semibold tracking-[-0.03em]">
          {copy.title}
        </h1>
        <p className="mt-4 max-w-[52ch] text-muted">
          {copy.body}
        </p>
        <ul className="mt-8 grid grid-cols-1 gap-3 sm:grid-cols-2">
          {t.examples.map((e) => (
            <li key={e.kicker}>
              <button
                type="button"
                onClick={() => onPick(e.prompt)}
                className="flex h-full w-full flex-col gap-2 rounded-[10px] border border-line bg-elev p-4 text-left transition duration-200 hover:-translate-y-[3px] hover:border-line-hi active:scale-[0.98]"
              >
                <span className="kicker">{e.kicker}</span>
                <span className="text-[0.95rem] leading-snug text-ink">{e.prompt}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

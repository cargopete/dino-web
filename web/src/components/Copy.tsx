"use client";

import { useEffect, useRef, useState } from "react";
import { copyText } from "@/lib/clipboard";
import { useI18n } from "@/lib/i18n";
import { IconCheck, IconCopy } from "./Icons";

function useCopy() {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = async (text: string) => {
    const done = await copyText(text);
    setState(done ? "copied" : "failed");
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setState("idle"), 2000);
  };
  return [state, copy] as const;
}

export function CopyReply({ text }: { text: string }) {
  const { t } = useI18n();
  const [state, copy] = useCopy();
  return (
    <button
      type="button"
      onClick={() => void copy(text)}
      title={t.copy}
      className={`label inline-flex items-center gap-1.5 transition-colors hover:text-ink ${state === "failed" ? "text-rust" : state === "copied" ? "text-accent" : "text-faint"}`}
    >
      {state === "copied" ? <IconCheck width={13} height={13} /> : <IconCopy width={13} height={13} />}
      <span aria-live="polite">{state === "copied" ? t.copied : state === "failed" ? t.copyFailed : t.copy}</span>
    </button>
  );
}

// Reads the block's text at the tap, so a block still streaming copies what is there.
export function CopyCode({ text }: { text: () => string }) {
  const { t } = useI18n();
  const [state, copy] = useCopy();
  const label = state === "copied" ? t.copied : state === "failed" ? t.copyFailed : t.copyCode;
  return (
    <button
      type="button"
      onClick={() => void copy(text())}
      aria-label={label}
      title={label}
      className={`absolute top-1.5 right-1.5 grid size-8 place-items-center rounded-[6px] border border-line bg-elev transition-colors hover:text-ink ${
        state === "failed" ? "text-rust" : state === "copied" ? "text-accent" : "text-muted"
      }`}
    >
      {state === "copied" ? <IconCheck width={15} height={15} /> : <IconCopy width={15} height={15} />}
      <span aria-live="polite" className="sr-only">
        {state === "idle" ? "" : label}
      </span>
    </button>
  );
}

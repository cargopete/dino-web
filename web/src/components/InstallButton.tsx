"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { useInstall } from "@/lib/install";
import { IconAddSquare, IconClose, IconShare } from "./Icons";

export function InstallButton({ className = "label text-faint hover:text-ink" }: { className?: string }) {
  const { t } = useI18n();
  const install = useInstall();
  const [sheet, setSheet] = useState(false);
  if (install.kind === "none") return null;
  return (
    <>
      <button
        type="button"
        onClick={() => (install.kind === "prompt" ? void install.install() : setSheet(true))}
        aria-haspopup={install.kind === "ios" ? "dialog" : undefined}
        className={className}
      >
        {t.install}
      </button>
      {sheet && install.kind === "ios" && <IosSheet safari={install.safari} onClose={() => setSheet(false)} />}
    </>
  );
}

// iOS has no install API, so the best on offer is telling people where Safari keeps it.
function IosSheet({ safari, onClose }: { safari: boolean; onClose: () => void }) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
  }, []);

  const steps = [
    {
      icon: <IconShare width={16} height={16} />,
      text: safari ? t.installShare : t.installShareOther,
      more: safari ? t.installShareMore : null,
    },
    { icon: <IconAddSquare width={16} height={16} />, text: t.installAdd, more: null },
    { icon: null, text: t.installConfirm, more: null },
  ];

  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="install-title"
      className="m-auto w-[calc(100%-2rem)] max-w-sm rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <div className="flex flex-col gap-3 p-4 sm:p-5">
        <div className="flex items-center justify-between gap-3">
          <h2 id="install-title" className="kicker">
            {t.install}
          </h2>
          <button
            type="button"
            onClick={() => dialog.current?.close()}
            aria-label={t.close}
            className="-mr-1.5 grid size-8 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink"
          >
            <IconClose width={16} height={16} />
          </button>
        </div>
        <p className="text-sm text-muted">{t.installLead}</p>
        <ol className="flex flex-col gap-2.5">
          {steps.map((s, i) => (
            <li key={i} className="flex items-start gap-3 text-sm text-ink">
              <span className="grid size-6 shrink-0 place-items-center rounded-full bg-inset font-mono text-[0.75rem]">{i + 1}</span>
              <span className="min-w-0 pt-0.5">
                <span className="inline-flex items-center gap-1.5">
                  {s.text}
                  {s.icon && <span className="text-accent">{s.icon}</span>}
                </span>
                {s.more && <span className="mt-0.5 block text-muted">{s.more}</span>}
              </span>
            </li>
          ))}
        </ol>
        {!safari && <p className="text-sm text-muted">{t.installSafari}</p>}
      </div>
    </dialog>
  );
}

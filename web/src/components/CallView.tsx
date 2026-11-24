"use client";

import { useCall, type CallState } from "@/lib/call";
import { useI18n } from "@/lib/i18n";
import type { Listener } from "@/lib/useChats";
import { CallWave } from "./CallWave";
import { IconClose, IconMic, IconMicOff, IconPhone } from "./Icons";

type Props = {
  ctx: AudioContext;
  send: (text: string, listen: Listener) => Promise<void>;
  stop: () => void;
  onClose: () => void;
};

const ORB: Record<CallState, string> = {
  starting: "border-line-hi bg-inset",
  listening: "border-accent bg-inset",
  hearing: "border-accent bg-wash-blue",
  thinking: "border-line-hi bg-inset",
  speaking: "border-accent bg-wash-blue",
  failed: "border-line bg-inset opacity-60",
};

const WAVE = 288;

export function CallView({ ctx, send, stop, onClose }: Props) {
  const { t, lang } = useI18n();
  const call = useCall({ lang, send, stop, ctx });
  const hangUp = () => {
    call.hangUp();
    onClose();
  };
  const problem = call.problem && (t.call.problems[call.problem] ?? t.call.problems.reply);

  return (
    <div role="dialog" aria-modal="true" aria-label={t.call.start} className="fixed inset-0 z-50 flex flex-col items-center bg-bg px-4 pb-[max(1.5rem,env(safe-area-inset-bottom))] pt-[max(1.5rem,env(safe-area-inset-top))] text-ink">
      <p className="kicker mt-4">dino web</p>
      <p aria-live="polite" className="mt-1 text-[0.9rem] text-muted">
        {call.muted ? t.call.mute : t.call[call.state]}
      </p>

      <div className="flex w-full max-w-md flex-1 flex-col items-center justify-center gap-4">
        <div className="relative grid place-items-center" style={{ width: WAVE, height: WAVE }}>
          <CallWave listen={call.listen} size={WAVE} />
          <button
            type="button"
            onClick={call.tap}
            aria-label={t.call[call.state]}
            className={`size-40 rounded-full border-2 transition-colors duration-300 ${ORB[call.state]}`}
          />
        </div>
        <div className="min-h-[7rem] w-full space-y-3 text-center">
          {call.heard && (
            <p className="text-[0.9rem] text-muted">
              {call.heard}
              {call.canMark && (
                <>
                  {" "}
                  <button type="button" onClick={call.misheard} className="whitespace-nowrap underline decoration-line-hi underline-offset-4">
                    {t.call.misheard}
                  </button>
                </>
              )}
            </p>
          )}
          {call.marked && <p className="text-[0.9rem] text-muted">{t.call.marked}</p>}
          {call.waiting && <p className="text-[0.9rem] text-muted">{t.call.waiting}</p>}
          {call.saying && <p className="text-[1.05rem] leading-relaxed">{call.saying}</p>}
          {problem && (
            <p role="status" className="text-[0.9rem] text-rust">
              {problem}
            </p>
          )}
        </div>
      </div>

      <div className="flex items-center gap-6">
        <button
          type="button"
          onClick={call.toggleMute}
          aria-pressed={call.muted}
          aria-label={call.muted ? t.call.unmute : t.call.mute}
          title={call.muted ? t.call.unmute : t.call.mute}
          className="grid size-14 place-items-center rounded-full border border-line-hi bg-inset text-ink transition active:scale-[0.97]"
        >
          {call.muted ? <IconMicOff width={22} height={22} /> : <IconMic width={22} height={22} />}
        </button>
        <button
          type="button"
          onClick={hangUp}
          aria-label={t.call.hangUp}
          title={t.call.hangUp}
          className="grid size-16 place-items-center rounded-full bg-person text-bg transition active:scale-[0.97]"
        >
          {call.state === "failed" ? <IconClose width={24} height={24} /> : <IconPhone width={24} height={24} className="rotate-[135deg]" />}
        </button>
      </div>
    </div>
  );
}

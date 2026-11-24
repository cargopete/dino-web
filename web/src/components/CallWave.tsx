"use client";

import { useEffect, useRef } from "react";
import type { Voice } from "@/lib/call";

type Props = { listen: (bins: Uint8Array<ArrayBuffer>) => Voice; size: number };

const BARS = 72;
// Speech lives in roughly the first 4.5 kHz: the lowest ~96 of 512 bins.
const FIRST_BIN = 2;
const LAST_BIN = 96;

// Bars around a ring, drawn from whichever voice is sounding: the
// microphone while you talk, Dancho's own audio while he answers.
export function CallWave({ listen, size }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const el = canvas.current;
    const g = el?.getContext("2d");
    if (!el || !g) return;
    const dpr = window.devicePixelRatio || 1;
    el.width = size * dpr;
    el.height = size * dpr;
    g.scale(dpr, dpr);
    const css = getComputedStyle(document.documentElement);
    const ink = (name: string) => css.getPropertyValue(name).trim();
    const colours: Record<Voice, string> = { you: ink("--text"), dancho: ink("--accent"), thinking: ink("--text-muted"), idle: ink("--text-faint") };
    const bins = new Uint8Array(512);
    const shown = new Float32Array(BARS);
    const centre = size / 2;
    const inner = size * 0.3;
    const reach = size * 0.19;
    let frame = 0;

    const draw = (now: number) => {
      const who = listen(bins);
      g.clearRect(0, 0, size, size);
      g.lineCap = "round";
      g.lineWidth = Math.max(2, size / 90);
      g.strokeStyle = colours[who];
      for (let i = 0; i < BARS; i++) {
        // Mirrored across both axes, low notes at the top and bottom, and the
        // higher ones lifted, since speech is loudest low down.
        const quarter = BARS / 4;
        const q = i % (BARS / 2) < quarter ? i % (BARS / 2) : BARS / 2 - 1 - (i % (BARS / 2));
        const t = q / quarter;
        const bin = FIRST_BIN + Math.floor(t * t * (LAST_BIN - FIRST_BIN));
        let level = Math.min(1, (bins[bin] / 255) * (1 + t * 0.9));
        if (who === "thinking") level = 0.18 + 0.12 * Math.sin(now / 260 - i * 0.35);
        // Rise at once, fall slowly, as a meter does.
        shown[i] = level > shown[i] ? level : shown[i] * 0.88 + level * 0.12;
        const length = 2 + shown[i] * reach;
        const angle = (i / BARS) * Math.PI * 2 - Math.PI / 2;
        const cos = Math.cos(angle);
        const sin = Math.sin(angle);
        g.globalAlpha = who === "idle" ? 0.5 : 0.55 + shown[i] * 0.45;
        g.beginPath();
        g.moveTo(centre + cos * inner, centre + sin * inner);
        g.lineTo(centre + cos * (inner + length), centre + sin * (inner + length));
        g.stroke();
      }
      frame = requestAnimationFrame(draw);
    };
    frame = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(frame);
  }, [listen, size]);

  return <canvas ref={canvas} aria-hidden="true" style={{ width: size, height: size }} className="pointer-events-none absolute inset-0" />;
}

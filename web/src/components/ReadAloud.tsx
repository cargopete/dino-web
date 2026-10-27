"use client";

import { useEffect, useState, useSyncExternalStore } from "react";
import { useI18n } from "@/lib/i18n";
import { IconStop } from "./Icons";

// The device's own voices: phones ship good Bulgarian and English ones, and
// nothing leaves the device. The button shows only where a voice for the
// chosen language exists.

const supported = () => typeof window !== "undefined" && "speechSynthesis" in window;
const EMPTY: SpeechSynthesisVoice[] = [];

function subscribeVoices(onChange: () => void) {
  if (!supported()) return () => {};
  window.speechSynthesis.addEventListener("voiceschanged", onChange);
  return () => window.speechSynthesis.removeEventListener("voiceschanged", onChange);
}

// getVoices() returns a new array each call; the store needs the same one back
// until the voices really change, or React re-renders without end.
let cached: SpeechSynthesisVoice[] = [];
function currentVoices(): SpeechSynthesisVoice[] {
  if (!supported()) return EMPTY;
  const fresh = window.speechSynthesis.getVoices();
  const same = fresh.length === cached.length && fresh.every((v, i) => v.voiceURI === cached[i]?.voiceURI);
  if (!same) cached = fresh;
  return cached;
}

function useVoice(lang: string): SpeechSynthesisVoice | null {
  const voices = useSyncExternalStore(subscribeVoices, currentVoices, () => EMPTY);
  const prefix = lang === "bg" ? "bg" : "en";
  return voices.find((v) => v.lang.toLowerCase().startsWith(prefix) && v.localService) ?? voices.find((v) => v.lang.toLowerCase().startsWith(prefix)) ?? null;
}

// Markdown read as speech: links keep their words, citations and table rules go.
export function speakable(markdown: string): string {
  return markdown
    .replace(/\[(\d{1,3})\]\([^)]*\)/g, "")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^\s*\|?[\s:-]+\|[\s|:-]*$/gm, "")
    .replace(/^[ \t]*\|[ \t]*|[ \t]*\|[ \t]*$/gm, "")
    .replace(/[ \t]*\|[ \t]*/g, ", ")
    .replace(/\.{2,}/g, ".")
    .replace(/[*_`#>~]/g, "")
    .replace(/[ \t]+/g, " ")
    .replace(/ +([.,!?;:])/g, "$1")
    .trim();
}

// Short pieces: some browsers stop a single long utterance part-way.
function pieces(text: string): string[] {
  const sentences = text.match(/[^.!?\n]+[.!?]*|\n+/g) ?? [text];
  const out: string[] = [];
  let current = "";
  for (const s of sentences) {
    if ((current + s).length > 200 && current) {
      out.push(current.trim());
      current = "";
    }
    current += s;
  }
  if (current.trim()) out.push(current.trim());
  return out.filter(Boolean);
}

export function ReadAloud({ text }: { text: string }) {
  const { t, lang } = useI18n();
  const voice = useVoice(lang);
  const [speaking, setSpeaking] = useState(false);

  useEffect(() => () => {
    if (speaking && supported()) window.speechSynthesis.cancel();
  }, [speaking]);

  if (!voice) return null;

  const start = () => {
    const synth = window.speechSynthesis;
    synth.cancel();
    const parts = pieces(speakable(text));
    parts.forEach((part, i) => {
      const u = new SpeechSynthesisUtterance(part);
      u.voice = voice;
      u.lang = voice.lang;
      if (i === parts.length - 1) u.onend = u.onerror = () => setSpeaking(false);
      synth.speak(u);
    });
    setSpeaking(parts.length > 0);
  };

  const stop = () => {
    window.speechSynthesis.cancel();
    setSpeaking(false);
  };

  return (
    <button
      type="button"
      onClick={speaking ? stop : start}
      aria-pressed={speaking}
      className="label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink"
    >
      {speaking ? <IconStop width={13} height={13} /> : <IconSpeaker />}
      {speaking ? t.stopReading : t.readAloud}
    </button>
  );
}

function IconSpeaker() {
  return (
    <svg width={13} height={13} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M4 10v4h4l5 4V6L8 10H4zM16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12" />
    </svg>
  );
}

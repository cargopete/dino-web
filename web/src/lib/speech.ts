"use client";

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Lang } from "./i18n";

// The Web Speech API is not in TypeScript's DOM library.
type Alternative = { transcript: string };
type Result = { readonly isFinal: boolean; readonly length: number; readonly [i: number]: Alternative };
type ResultList = { readonly length: number; readonly [i: number]: Result };
type ResultEvent = Event & { readonly results: ResultList };
type FailEvent = Event & { readonly error: string };

interface Recognition extends EventTarget {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: ResultEvent) => void) | null;
  onerror: ((e: FailEvent) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}

type RecognitionCtor = new () => Recognition;

function ctor(): RecognitionCtor | undefined {
  const w = window as Window & { SpeechRecognition?: RecognitionCtor; webkitSpeechRecognition?: RecognitionCtor };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition;
}

const never = () => () => {};

// Dictation writes `head` plus everything heard so far, so interim words show and then settle.
export function useDictation(lang: Lang, onText: (text: string) => void, onDenied: () => void) {
  const supported = useSyncExternalStore(never, () => !!ctor(), () => false);
  const rec = useRef<Recognition | null>(null);
  const [listening, setListening] = useState(false);

  useEffect(() => () => rec.current?.abort(), []);

  const stop = useCallback(() => rec.current?.stop(), []);

  const toggle = useCallback((head: string) => {
    if (rec.current) return rec.current.stop();
    const Ctor = ctor();
    if (!Ctor) return;
    const r = new Ctor();
    r.lang = lang === "bg" ? "bg-BG" : "en-US";
    r.continuous = true;
    r.interimResults = true;
    const lead = head && !/\s$/.test(head) ? `${head} ` : head;
    r.onresult = (e) => {
      let heard = "";
      for (let i = 0; i < e.results.length; i++) heard += e.results[i][0].transcript;
      onText(lead + heard.trimStart());
    };
    r.onerror = (e) => {
      if (e.error === "not-allowed" || e.error === "service-not-allowed") onDenied();
    };
    r.onend = () => {
      rec.current = null;
      setListening(false);
    };
    rec.current = r;
    setListening(true);
    r.start();
  }, [lang, onText, onDenied]);

  return { supported, listening, toggle, stop };
}

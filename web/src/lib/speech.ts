"use client";

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "./api";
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

let probe: Promise<{ available: boolean; call: boolean }> | null = null;
// Asked once per page: whether the server turns recordings into text, and can hold a call.
function voiceOffer() {
  probe ??= api.voice().catch(() => ({ available: false, call: false }));
  return probe;
}

function serverVoice(): Promise<boolean> {
  return voiceOffer().then((r) => r.available);
}

export function useCallOffered(allowed: boolean): boolean {
  const [offered, setOffered] = useState(false);
  useEffect(() => {
    let live = true;
    if (allowed && canRecord()) void voiceOffer().then((r) => live && setOffered(r.call));
    return () => {
      live = false;
    };
  }, [allowed]);
  return allowed && offered;
}

function canRecord(): boolean {
  return typeof MediaRecorder !== "undefined" && !!navigator.mediaDevices?.getUserMedia;
}

// Opus where the browser records it, else Safari's AAC in MP4.
export function recordingType(): string {
  for (const type of ["audio/webm;codecs=opus", "audio/webm", "audio/mp4"]) {
    if (MediaRecorder.isTypeSupported(type)) return type;
  }
  return "";
}

type Callbacks = { onText: (text: string) => void; onDenied: () => void; onFailed: () => void };

// With `allowServer` and a server that has voice, dictation is recorded and sent
// there when it stops; otherwise the browser's own recognition writes as it hears.
// Either way the text goes after `head`.
export function useDictation(lang: Lang, allowServer: boolean, { onText, onDenied, onFailed }: Callbacks) {
  const browser = useSyncExternalStore(never, () => !!ctor(), () => false);
  const [server, setServer] = useState(false);
  const rec = useRef<Recognition | null>(null);
  const recorder = useRef<MediaRecorder | null>(null);
  const [listening, setListening] = useState(false);
  const [transcribing, setTranscribing] = useState(false);

  useEffect(() => {
    let live = true;
    if (allowServer && canRecord()) void serverVoice().then((ok) => live && setServer(ok));
    return () => {
      live = false;
    };
  }, [allowServer]);

  useEffect(
    () => () => {
      rec.current?.abort();
      recorder.current?.stop();
    },
    [],
  );

  const useServer = allowServer && server;

  const stop = useCallback(() => {
    rec.current?.stop();
    recorder.current?.stop();
  }, []);

  const record = useCallback(
    async (lead: string) => {
      let stream: MediaStream;
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      } catch {
        onDenied();
        return;
      }
      const type = recordingType();
      const r = type ? new MediaRecorder(stream, { mimeType: type }) : new MediaRecorder(stream);
      const chunks: Blob[] = [];
      r.ondataavailable = (e) => e.data.size && chunks.push(e.data);
      r.onstop = async () => {
        stream.getTracks().forEach((track) => track.stop());
        recorder.current = null;
        setListening(false);
        const audio = new Blob(chunks, { type: r.mimeType || type || "audio/webm" });
        if (!audio.size) return;
        setTranscribing(true);
        try {
          const { text } = await api.transcribe(audio);
          if (text) onText(lead + text);
        } catch {
          onFailed();
        } finally {
          setTranscribing(false);
        }
      };
      recorder.current = r;
      setListening(true);
      r.start();
    },
    [onText, onDenied, onFailed],
  );

  const toggle = useCallback(
    (head: string) => {
      if (rec.current) return rec.current.stop();
      if (recorder.current) return recorder.current.stop();
      const lead = head && !/\s$/.test(head) ? `${head} ` : head;
      if (useServer) return void record(lead);
      const Ctor = ctor();
      if (!Ctor) return;
      const r = new Ctor();
      r.lang = lang === "bg" ? "bg-BG" : "en-US";
      r.continuous = true;
      r.interimResults = true;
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
    },
    [lang, onText, onDenied, useServer, record],
  );

  return { supported: useServer || browser, listening, transcribing, toggle, stop };
}

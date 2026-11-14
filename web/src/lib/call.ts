"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import type { Lang } from "./i18n";
import { Sentences } from "./sentences";
import { recordingType } from "./speech";
import type { Listener } from "./useChats";
import type { StreamEvent } from "./types";

// iOS lets a page make sound only from a context made, or resumed, inside a tap.
export function unlockAudio(): AudioContext {
  const Ctx = window.AudioContext ?? (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  const ctx = new Ctx();
  void ctx.resume();
  return ctx;
}

export type Voice = "you" | "dancho" | "thinking" | "idle";

export type CallState = "starting" | "listening" | "hearing" | "thinking" | "speaking" | "failed";

const FILLER: Record<Lang, string> = { bg: "Момент, проверявам.", en: "One moment, let me check." };
// Every tool but this one is slow enough to leave a silence.
const QUIET_TOOL = "update_memory";

// Voice activity, from loudness against the room's own noise.
const TICK_MS = 50;
const ONSET_MS = 150;
const BARGE_MS = 300;
const SILENCE_MS = 800;
const IDLE_SEGMENT_MS = 60_000;

// iOS's echo cancellation turns playback down whenever you speak. On iPhone the
// call opens the microphone without it and keeps Dancho from interrupting
// himself with `echo` below instead.
function isIos(): boolean {
  return /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
}

function rms(samples: Float32Array<ArrayBuffer>): number {
  let sum = 0;
  for (const v of samples) sum += v * v;
  return Math.sqrt(sum / samples.length);
}

// How loud Dancho's own voice comes back through the microphone, as a share of
// what he plays. Guessed high and learnt down while he talks uninterrupted.
const ECHO_START = 1.5;
// Talking over him must beat his echo by this much.
const ECHO_MARGIN = 2.5;

type Send = (text: string, listen: Listener) => Promise<void>;
type Options = { lang: Lang; send: Send; stop: () => void; ctx: AudioContext };

export function useCall({ lang, send, stop, ctx }: Options) {
  const [state, setState] = useState<CallState>("starting");
  const [heard, setHeard] = useState("");
  const [saying, setSaying] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [muted, setMuted] = useState(false);

  // Everything the audio loop touches lives in refs; React state is only for drawing.
  const live = useRef({
    state: "starting" as CallState,
    ctx: null as AudioContext | null,
    stream: null as MediaStream | null,
    recorder: null as MediaRecorder | null,
    chunks: [] as Blob[],
    segmentStart: 0,
    spoke: false,
    loudFor: 0,
    quietFor: 0,
    floor: 0.01,
    calibrating: 10,
    turn: 0,
    source: null as AudioBufferSourceNode | null,
    chain: Promise.resolve(),
    fetches: new AbortController(),
    filler: null as Promise<AudioBuffer | null> | null,
    muted: false,
    closed: false,
    run: 0,
    timer: 0 as ReturnType<typeof setInterval> | 0,
    wake: null as WakeLockSentinel | null,
    mic: null as AnalyserNode | null,
    out: null as AudioNode | null,
    meter: null as AnalyserNode | null,
    // What this reply has said so far, so each sentence sounds like the one before.
    said: "",
    // Milliseconds from the end of the utterance, for the reply's trace.
    timing: { ended: 0, firstSound: 0 },
    ios: false,
    echo: ECHO_START,
    played: new Float32Array(1024),
  });
  const sendRef = useRef(send);
  const stopRef = useRef(stop);
  useEffect(() => {
    sendRef.current = send;
    stopRef.current = stop;
  }, [send, stop]);

  const move = useCallback((next: CallState) => {
    live.current.state = next;
    setState(next);
  }, []);

  const decode = useCallback(async (audio: ArrayBuffer) => {
    const ctx = live.current.ctx;
    return ctx ? await ctx.decodeAudioData(audio) : null;
  }, []);

  // Starts a fresh recording, throwing away what the old one held.
  const segment = useCallback(() => {
    const l = live.current;
    if (!l.stream || l.closed) return;
    const old = l.recorder;
    if (old) {
      old.ondataavailable = null;
      old.onstop = null;
      if (old.state !== "inactive") old.stop();
    }
    const type = recordingType();
    const r = type ? new MediaRecorder(l.stream, { mimeType: type }) : new MediaRecorder(l.stream);
    l.chunks = [];
    r.ondataavailable = (e) => e.data.size && l.chunks.push(e.data);
    r.start();
    l.recorder = r;
    l.segmentStart = Date.now();
    l.spoke = false;
    l.loudFor = 0;
    l.quietFor = 0;
  }, []);

  // Silences Dancho at once and drops anything still to be said.
  const hush = useCallback(() => {
    const l = live.current;
    l.turn++;
    l.fetches.abort();
    l.fetches = new AbortController();
    try {
      l.source?.stop();
    } catch {}
    l.source = null;
    l.chain = Promise.resolve();
    setSaying("");
  }, []);

  const play = useCallback((buffer: AudioBuffer, text: string, turn: number) => {
    const l = live.current;
    return new Promise<void>((resolve) => {
      if (!l.ctx || turn !== l.turn || l.closed) return resolve();
      const source = l.ctx.createBufferSource();
      source.buffer = buffer;
      source.connect(l.out ?? l.ctx.destination);
      if (!l.timing.firstSound && l.timing.ended) l.timing.firstSound = performance.now() - l.timing.ended;
      source.onended = () => resolve();
      l.source = source;
      if (l.state === "thinking") move("speaking");
      setSaying(text);
      source.start();
    });
  }, [move]);

  // Fetched as soon as it is known, played in order.
  const say = useCallback((text: string, turn: number) => {
    const l = live.current;
    const signal = l.fetches.signal;
    const audio = api.speak(text, lang, signal, l.said).then(decode, () => null);
    l.said = l.said ? `${l.said} ${text}` : text;
    l.chain = l.chain.then(async () => {
      const buffer = await audio;
      if (buffer) return play(buffer, text, turn);
      // Unspoken, the answer is at least shown.
      if (signal.aborted || turn !== l.turn) return;
      setProblem("speak");
      setSaying((shown) => (shown ? `${shown} ${text}` : text));
    });
  }, [lang, decode, play]);

  const sayFiller = useCallback((turn: number) => {
    const l = live.current;
    const filler = l.filler;
    if (!filler) return;
    l.chain = l.chain.then(async () => {
      const buffer = await filler;
      if (buffer) await play(buffer, FILLER[lang], turn);
    });
  }, [lang, play]);

  const backToListening = useCallback(() => {
    if (live.current.closed) return;
    setSaying("");
    segment();
    move("listening");
  }, [segment, move]);

  const answer = useCallback(async (audio: Blob) => {
    const l = live.current;
    const turn = ++l.turn;
    move("thinking");
    let text = "";
    try {
      text = (await api.transcribe(audio, lang)).text.trim();
    } catch {
      setProblem("transcribe");
    }
    if (turn !== l.turn || l.closed) return;
    if (!text) return backToListening();
    const transcribed = performance.now() - l.timing.ended;
    setProblem(null);
    setSaying("");
    setHeard(text);
    const sentences = new Sentences();
    l.said = "";
    let filled = false;
    let failed = false;
    let firstText = 0;
    let reply = "";
    const listen: Listener = {
      restart: () => sentences.restart(),
      event: (ev: StreamEvent) => {
        if (turn !== l.turn) return;
        switch (ev.event) {
          case "text":
            firstText ||= performance.now() - l.timing.ended;
            sentences.feed(ev.data.text).forEach((s) => say(s, turn));
            break;
          case "tool":
            if (!filled && ev.data.name !== QUIET_TOOL) {
              filled = true;
              sayFiller(turn);
            }
            break;
          case "done":
            reply = ev.data.id;
            sentences.flush().forEach((s) => say(s, turn));
            break;
          case "error":
            failed = true;
            setProblem(ev.data.code ?? "reply");
        }
      },
    };
    await sendRef.current(text, listen);
    if (turn !== l.turn) return;
    if (!failed) sentences.flush().forEach((s) => say(s, turn));
    await l.chain;
    if (reply) {
      const ms = (v: number) => (v ? Math.round(v) : undefined);
      void api.callTiming(reply, { transcribed: Math.round(transcribed), first_text: ms(firstText), first_sound: ms(l.timing.firstSound) }).catch(() => {});
    }
    if (turn === l.turn) backToListening();
  }, [lang, move, say, sayFiller, backToListening]);

  const endUtterance = useCallback(() => {
    const l = live.current;
    const r = l.recorder;
    if (!r) return;
    const chunks = l.chunks;
    // Speech ended when the quiet began, not when it was judged long enough.
    l.timing = { ended: performance.now() - SILENCE_MS, firstSound: 0 };
    const type = r.mimeType || recordingType() || "audio/webm";
    r.ondataavailable = (e) => e.data.size && chunks.push(e.data);
    r.onstop = () => void answer(new Blob(chunks, { type }));
    l.recorder = null;
    r.stop();
  }, [answer]);

  // Talking over Dancho starts the next utterance at once; a tap only silences him.
  const interrupt = useCallback((byVoice: boolean) => {
    const l = live.current;
    const answering = l.state === "thinking" || l.state === "speaking";
    hush();
    if (answering) stopRef.current();
    segment();
    l.spoke = byVoice;
    move(byVoice ? "hearing" : "listening");
  }, [hush, segment, move]);

  const tick = useCallback((analyser: AnalyserNode, samples: Float32Array<ArrayBuffer>) => {
    const l = live.current;
    if (l.closed) return;
    analyser.getFloatTimeDomainData(samples);
    const heard = rms(samples);
    let playing = 0;
    if (l.ios && l.state === "speaking" && l.meter) {
      l.meter.getFloatTimeDomainData(l.played);
      playing = rms(l.played);
    }
    if (l.calibrating > 0) {
      l.calibrating--;
      l.floor = Math.max(l.floor, heard);
      return;
    }
    if (l.muted) return;
    const answering = l.state === "thinking" || l.state === "speaking";
    // Without the system's gain control an iPhone's microphone reads quieter.
    let threshold = Math.max(l.ios ? 0.008 : 0.015, l.floor * 3);
    if (l.state === "speaking") {
      if (!l.ios) threshold *= 2.5;
      else if (playing > 0.005) {
        const share = heard / playing;
        // Quieter than a barge-in: that is his echo, so learn from it.
        if (share < l.echo * ECHO_MARGIN) l.echo = Math.max(0.05, l.echo * 0.97 + share * 0.03);
        threshold = Math.max(threshold, playing * l.echo * ECHO_MARGIN);
      }
    }
    if (heard > threshold) {
      l.loudFor += TICK_MS;
      l.quietFor = 0;
    } else {
      l.quietFor += TICK_MS;
      if (l.quietFor > ONSET_MS) l.loudFor = 0;
      // The room's noise drifts; follow it slowly while nobody speaks.
      if (!answering && !l.spoke) l.floor = l.floor * 0.98 + heard * 0.02;
    }
    if (answering) {
      if (l.loudFor >= BARGE_MS) interrupt(true);
      return;
    }
    if (!l.spoke && l.loudFor >= ONSET_MS) {
      l.spoke = true;
      move("hearing");
    }
    if (l.spoke && l.quietFor >= SILENCE_MS) {
      endUtterance();
    } else if (!l.spoke && Date.now() - l.segmentStart > IDLE_SEGMENT_MS) {
      segment();
    }
  }, [interrupt, endUtterance, segment, move]);

  const hangUp = useCallback(() => {
    const l = live.current;
    if (l.closed) return;
    const answering = l.state === "thinking" || l.state === "speaking";
    l.closed = true;
    l.run++;
    hush();
    if (answering) stopRef.current();
    if (l.timer) clearInterval(l.timer);
    l.timer = 0;
    if (l.recorder) {
      l.recorder.ondataavailable = null;
      l.recorder.onstop = null;
      if (l.recorder.state !== "inactive") l.recorder.stop();
    }
    l.recorder = null;
    l.stream?.getTracks().forEach((t) => t.stop());
    l.stream = null;
    void l.ctx?.close();
    void l.wake?.release().catch(() => {});
    l.wake = null;
  }, [hush]);

  // `ctx` is made by `unlockAudio` in the tap that opened the call. A closed one
  // means React ran this twice in development, after the tap had passed.
  const begin = useCallback(async (ctx: AudioContext) => {
    const l = live.current;
    const run = ++l.run;
    l.closed = false;
    l.calibrating = 10;
    l.floor = 0.01;
    l.ctx = ctx.state === "closed" ? unlockAudio() : ctx;
    l.ios = isIos();
    l.echo = ECHO_START;
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: !l.ios, noiseSuppression: !l.ios, autoGainControl: !l.ios },
      });
    } catch {
      if (run !== l.run) return;
      setProblem("mic");
      move("failed");
      return;
    }
    if (run !== l.run) return stream.getTracks().forEach((t) => t.stop());
    l.stream = stream;
    const audio = l.ctx;
    l.filler = api.speak(FILLER[lang], lang, new AbortController().signal).then(decode, () => null);
    const analyser = audio.createAnalyser();
    analyser.fftSize = 1024;
    analyser.smoothingTimeConstant = 0.75;
    audio.createMediaStreamSource(stream).connect(analyser);
    l.mic = analyser;
    // Sentences come back from separate requests at slightly different
    // loudness; a gentle compressor evens them out before they are heard.
    const level = audio.createDynamicsCompressor();
    level.threshold.value = -24;
    level.knee.value = 24;
    level.ratio.value = 4;
    level.attack.value = 0.005;
    level.release.value = 0.3;
    const makeUp = audio.createGain();
    makeUp.gain.value = 1.4;
    const meter = audio.createAnalyser();
    meter.fftSize = 1024;
    meter.smoothingTimeConstant = 0.75;
    level.connect(makeUp).connect(meter).connect(audio.destination);
    l.out = level;
    l.meter = meter;
    const samples = new Float32Array(analyser.fftSize);
    l.timer = setInterval(() => tick(analyser, samples), TICK_MS);
    segment();
    move("listening");
    try {
      const wake = (await navigator.wakeLock?.request("screen")) ?? null;
      if (run === l.run) l.wake = wake;
      else void wake?.release();
    } catch {}
  }, [lang, decode, tick, segment, move]);

  useEffect(() => {
    void begin(ctx);
    return hangUp;
  }, [ctx, begin, hangUp]);

  const toggleMute = useCallback(() => {
    const l = live.current;
    l.muted = !l.muted;
    l.stream?.getAudioTracks().forEach((t) => (t.enabled = !l.muted));
    setMuted(l.muted);
  }, []);

  // A tap on the orb while Dancho talks is the same as talking over him.
  const tap = useCallback(() => {
    const s = live.current.state;
    if (s === "thinking" || s === "speaking") interrupt(false);
    else if (s === "hearing") endUtterance();
  }, [interrupt, endUtterance]);

  // For drawing: whose voice is sounding, and its spectrum written into `bins`.
  const listen = useCallback((bins: Uint8Array<ArrayBuffer>): Voice => {
    const l = live.current;
    const who: Voice =
      l.state === "speaking" ? "dancho" : l.state === "thinking" ? "thinking" : (l.state === "listening" || l.state === "hearing") && !l.muted ? "you" : "idle";
    const from = who === "dancho" ? l.meter : who === "you" ? l.mic : null;
    if (from) from.getByteFrequencyData(bins);
    else bins.fill(0);
    return who;
  }, []);

  return { state, heard, saying, problem, muted, hangUp, toggleMute, tap, listen };
}

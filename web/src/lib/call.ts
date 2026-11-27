"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { Addressed } from "./addressed";
import { api } from "./api";
import type { Lang } from "./i18n";
import { scriptLanguage, Sentences } from "./sentences";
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

const FILLER: Record<Lang, string> = { bg: "Да проверя.", en: "Let me check." };
// Said when the model is still thinking this long after the person stopped,
// though never sooner than this after the question went. At 3 s it fired on 12 of
// 50 turns (12-19 Nov), 11 of them under 0.6 s before the answer, which it only delayed.
const WAIT_FILLER: Record<Lang, string> = { bg: "Да видим.", en: "Let's see." };
const WAIT_FILLER_MS = 6000;
const WAIT_FILLER_AFTER_SENT_MS = 1000;
// Said in the language the person spoke, which is not the call's.
const WRONG_LANGUAGE: Record<Lang, string> = {
  bg: "Разговорът е на английски. Затвори и избери български, за да говорим на български.",
  en: "This call is in Bulgarian. Hang up and choose English to talk in English.",
};
// Tools that answer quickly, before which "let me check" is only noise.
const QUIET_TOOLS = new Set([
  "update_memory",
  "update_project_memory",
  "weather",
  "sofia_transport",
  "food_diary",
  "read_project_file",
  "project_outline",
  "list_project_files",
  "read_document",
  "read_sheet",
]);

// Voice activity, from loudness against the room's own noise.
const TICK_MS = 50;
const ONSET_MS = 150;
const SILENCE_MS = 800;
const IDLE_SEGMENT_MS = 60_000;
// A long utterance is cut at a short pause and its pieces transcribed while the
// rest is still being said, so the wait after it ends is for the last piece only.
const PIECE_PAUSE_MS = 300;
const PIECE_MIN_MS = 3_000;

// Ignored after the microphone opens, while it clicks and settles.
const SETTLE_TICKS = 4;

// iOS sometimes hands a reopened microphone over as pure digital silence,
// which no real room makes; it is reopened, a few times at most per turn.
const DEAD_LEVEL = 1e-6;
const DEAD_MS = 1_000;
const MAX_REVIVALS = 3;

// While a microphone is open, iOS plays everything at call volume and ducks it
// further under speech. A call is turn-based, so the microphone is closed for
// each answer and Dancho is heard at media volume.
type SessionType = "auto" | "playback" | "play-and-record";
function audioSession(type: SessionType) {
  const session = (navigator as Navigator & { audioSession?: { type: SessionType } }).audioSession;
  if (session) session.type = type;
}

function rms(samples: Float32Array<ArrayBuffer>): number {
  let sum = 0;
  for (const v of samples) sum += v * v;
  return Math.sqrt(sum / samples.length);
}

// A stopped reply's trace is written as the server winds it down, which can
// be just after the browser has let go of the stream.
function markMisheard(question: string) {
  api.misheard(question).catch(() => setTimeout(() => void api.misheard(question).catch(() => {}), 2000));
}

type Send = (text: string, listen: Listener) => Promise<void>;
type Options = { lang: Lang; send: Send; stop: () => void; ctx: AudioContext };

export function useCall({ lang, send, stop, ctx }: Options) {
  const [state, setState] = useState<CallState>("starting");
  const [heard, setHeard] = useState("");
  const [saying, setSaying] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [muted, setMuted] = useState(false);
  // The question last heard, once the server has stored it, and whether it was marked misheard.
  const [question, setQuestion] = useState<string | null>(null);
  const [marked, setMarked] = useState(false);
  // Waiting to hear its name after replies to speech that was not meant for it.
  const [waiting, setWaiting] = useState(false);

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
    waitFiller: null as Promise<AudioBuffer | null> | null,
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
    // The question marked misheard before its trace was written, and the last
    // question whose answer has finished streaming, so whose trace exists.
    misheard: "",
    answered: "",
    // Milliseconds from the end of the utterance, for the reply's trace.
    timing: { ended: 0, firstSound: 0, answerSound: 0, unspoken: 0, silent: 0 },
    micSource: null as MediaStreamAudioSourceNode | null,
    settle: 0,
    deadFor: 0,
    reviving: false,
    // Reopenings this turn, which are capped; then reopenings and empty
    // transcripts since the last reply's timing was sent.
    revivals: 0,
    revived: 0,
    unheard: 0,
    // This utterance's pieces already sent to be transcribed, the speech in the
    // piece being recorded, and whether it has any.
    pieces: [] as Promise<string | null>[],
    pieceSpeech: 0,
    pieceLoud: false,
    addressed: new Addressed(),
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

  const record = useCallback((stream: MediaStream) => {
    const l = live.current;
    const type = recordingType();
    const r = type ? new MediaRecorder(stream, { mimeType: type }) : new MediaRecorder(stream);
    l.chunks = [];
    r.ondataavailable = (e) => e.data.size && l.chunks.push(e.data);
    r.start();
    l.recorder = r;
    l.pieceSpeech = 0;
    l.pieceLoud = false;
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
    record(l.stream);
    l.pieces = [];
    l.segmentStart = Date.now();
    l.spoke = false;
    l.loudFor = 0;
    l.quietFor = 0;
  }, [record]);

  // A failed piece is null, so the turn can say the transcript is incomplete.
  const transcribe = useCallback(
    (audio: Blob) => api.transcribe(audio, lang).then((heard) => heard.text.trim(), () => null),
    [lang],
  );

  // Ends the recording at a pause mid-utterance and goes on in a new one.
  const cutPiece = useCallback(() => {
    const l = live.current;
    const r = l.recorder;
    if (!r || !l.stream) return;
    const chunks = l.chunks;
    const type = r.mimeType || recordingType() || "audio/webm";
    l.pieces.push(
      new Promise((resolve) => {
        r.ondataavailable = (e) => e.data.size && chunks.push(e.data);
        r.onstop = () => resolve(transcribe(new Blob(chunks, { type })));
      }),
    );
    r.stop();
    record(l.stream);
  }, [record, transcribe]);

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

  const play = useCallback((buffer: AudioBuffer, text: string, turn: number, filler = false) => {
    const l = live.current;
    return new Promise<void>((resolve) => {
      if (!l.ctx || turn !== l.turn || l.closed) return resolve();
      const source = l.ctx.createBufferSource();
      source.buffer = buffer;
      source.connect(l.out ?? l.ctx.destination);
      if (!l.timing.firstSound && l.timing.ended) l.timing.firstSound = performance.now() - l.timing.ended;
      if (!filler && !l.timing.answerSound && l.timing.ended) l.timing.answerSound = performance.now() - l.timing.ended;
      // A suspended context plays nothing, and the person hears silence (#316).
      if (l.ctx.state !== "running") {
        l.timing.silent++;
        void l.ctx.resume().catch(() => {});
      }
      source.onended = () => resolve();
      l.source = source;
      if (l.state === "thinking") move("speaking");
      setSaying(text);
      source.start();
    });
  }, [move]);

  // Fetched as soon as it is known, played in order.
  const say = useCallback((text: string, turn: number, voice: Lang = lang) => {
    const l = live.current;
    const signal = l.fetches.signal;
    const audio = api.speak(text, voice, signal, l.said).then(decode, () => null);
    l.said = l.said ? `${l.said} ${text}` : text;
    l.chain = l.chain.then(async () => {
      const buffer = await audio;
      if (buffer) return play(buffer, text, turn);
      // Unspoken, the answer is at least shown.
      if (signal.aborted || turn !== l.turn) return;
      l.timing.unspoken++;
      setProblem("speak");
      setSaying((shown) => (shown ? `${shown} ${text}` : text));
    });
  }, [lang, decode, play]);

  const sayFiller = useCallback((turn: number, kind: "tool" | "wait") => {
    const l = live.current;
    const filler = kind === "tool" ? l.filler : l.waitFiller;
    if (!filler) return;
    l.chain = l.chain.then(async () => {
      const buffer = await filler;
      if (buffer) await play(buffer, (kind === "tool" ? FILLER : WAIT_FILLER)[lang], turn, true);
    });
  }, [lang, play]);

  const openMic = useCallback(async () => {
    const l = live.current;
    if (l.stream) return true;
    const run = l.run;
    audioSession("play-and-record");
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    if (run !== l.run || l.closed || !l.ctx) {
      stream.getTracks().forEach((t) => t.stop());
      return false;
    }
    stream.getAudioTracks().forEach((t) => (t.enabled = !l.muted));
    l.stream = stream;
    l.micSource = l.ctx.createMediaStreamSource(stream);
    if (l.mic) l.micSource.connect(l.mic);
    // Switching the audio session back to recording can leave the context interrupted.
    if (l.ctx.state !== "running") void l.ctx.resume().catch(() => {});
    l.settle = SETTLE_TICKS;
    l.deadFor = 0;
    return true;
  }, []);

  const closeMic = useCallback((session: SessionType = "playback") => {
    const l = live.current;
    l.micSource?.disconnect();
    l.micSource = null;
    l.stream?.getTracks().forEach((t) => t.stop());
    l.stream = null;
    audioSession(session);
  }, []);

  const backToListening = useCallback(async () => {
    if (live.current.closed) return;
    setSaying("");
    live.current.revivals = 0;
    try {
      if (!(await openMic())) return;
    } catch {
      setProblem("mic");
      move("failed");
      return;
    }
    segment();
    move("listening");
  }, [openMic, segment, move]);

  const answer = useCallback(async (pieces: Promise<string | null>[]) => {
    const l = live.current;
    const turn = ++l.turn;
    move("thinking");
    const parts = await Promise.all(pieces);
    const text = parts.filter(Boolean).join(" ");
    if (parts.includes(null)) setProblem("transcribe");
    if (turn !== l.turn || l.closed) return;
    if (!text) {
      l.unheard++;
      setProblem("transcribe");
      return backToListening();
    }
    if (!l.addressed.heard(text)) {
      setHeard(text);
      return backToListening();
    }
    setWaiting(false);
    const spokenIn = scriptLanguage(text);
    if (spokenIn && spokenIn !== lang) {
      setHeard(text);
      setQuestion(null);
      setMarked(false);
      setSaying("");
      setProblem(`wrong_${spokenIn}`);
      l.said = "";
      say(WRONG_LANGUAGE[spokenIn], turn, spokenIn);
      await l.chain;
      if (turn === l.turn) backToListening();
      return;
    }
    const transcribed = performance.now() - l.timing.ended;
    setProblem(null);
    setSaying("");
    setHeard(text);
    setQuestion(null);
    setMarked(false);
    let asked = "";
    const sentences = new Sentences();
    l.said = "";
    let filled: "tool" | "wait" | undefined;
    let spoken = false;
    let failed = false;
    let firstText = 0;
    let accepted = 0;
    let reply = "";
    const speak = (s: string) => {
      spoken = true;
      say(s, turn);
    };
    const waiting = setTimeout(
      () => {
        if (filled || spoken || turn !== l.turn) return;
        filled = "wait";
        sayFiller(turn, "wait");
      },
      Math.max(WAIT_FILLER_MS - transcribed, WAIT_FILLER_AFTER_SENT_MS),
    );
    const listen: Listener = {
      restart: () => sentences.restart(),
      event: (ev: StreamEvent) => {
        if (ev.event === "user" && !asked) {
          asked = ev.data.id;
          accepted = performance.now() - l.timing.ended;
          setQuestion(asked);
        }
        if (turn !== l.turn) return;
        switch (ev.event) {
          case "text":
            firstText ||= performance.now() - l.timing.ended;
            sentences.feed(ev.data.text).forEach(speak);
            break;
          case "tool":
            if (!filled && !spoken && !QUIET_TOOLS.has(ev.data.name)) {
              filled = "tool";
              sayFiller(turn, "tool");
            }
            break;
          case "done":
            reply = ev.data.id;
            sentences.flush().forEach(speak);
            break;
          case "error":
            failed = true;
            setProblem(ev.data.code ?? "reply");
        }
      },
    };
    await sendRef.current(text, listen);
    clearTimeout(waiting);
    l.answered = asked;
    if (asked && l.misheard === asked) markMisheard(asked);
    if (turn !== l.turn) return;
    if (!failed) sentences.flush().forEach((s) => say(s, turn));
    if (reply) {
      l.addressed.answered(sentences.notForMe);
      setWaiting(l.addressed.waiting);
    }
    await l.chain;
    if (reply) {
      const ms = (v: number) => (v ? Math.round(v) : undefined);
      const { revived, unheard } = l;
      const ignored = l.addressed.ignored;
      l.revived = 0;
      l.unheard = 0;
      l.addressed.ignored = 0;
      void api
        .callTiming(reply, {
          transcribed: Math.round(transcribed),
          accepted: ms(accepted),
          first_text: ms(firstText),
          first_sound: ms(l.timing.firstSound),
          answer_sound: ms(l.timing.answerSound),
          unspoken: l.timing.unspoken,
          silent: l.timing.silent,
          filler: filled,
          revived,
          unheard,
          pieces: pieces.length,
          ignored,
        })
        .catch(() => {});
    }
    if (turn === l.turn) backToListening();
  }, [lang, move, say, sayFiller, backToListening]);

  const endUtterance = useCallback(() => {
    const l = live.current;
    const r = l.recorder;
    if (!r) return;
    const chunks = l.chunks;
    // Speech ended when the quiet began, not when it was judged long enough.
    l.timing = { ended: performance.now() - SILENCE_MS, firstSound: 0, answerSound: 0, unspoken: 0, silent: 0 };
    const type = r.mimeType || recordingType() || "audio/webm";
    const pieces = l.pieces;
    // A last piece of nothing but the closing quiet is not worth a request.
    const last = l.pieceLoud || !pieces.length;
    l.pieces = [];
    r.ondataavailable = (e) => e.data.size && chunks.push(e.data);
    r.onstop = () => {
      closeMic();
      void answer(last ? [...pieces, transcribe(new Blob(chunks, { type }))] : pieces);
    };
    l.recorder = null;
    r.stop();
  }, [answer, closeMic, transcribe]);

  // A tap silences Dancho and hands the turn back.
  const interrupt = useCallback(() => {
    const l = live.current;
    const answering = l.state === "thinking" || l.state === "speaking";
    hush();
    if (answering) stopRef.current();
    void backToListening();
  }, [hush, backToListening]);

  const revive = useCallback(() => {
    const l = live.current;
    l.deadFor = 0;
    if (l.reviving) return;
    if (l.revivals >= MAX_REVIVALS) {
      setProblem("mic_silent");
      return;
    }
    l.reviving = true;
    l.revivals++;
    l.revived++;
    if (l.recorder) {
      l.recorder.ondataavailable = null;
      l.recorder.onstop = null;
      if (l.recorder.state !== "inactive") l.recorder.stop();
      l.recorder = null;
    }
    closeMic("play-and-record");
    void openMic()
      .then((opened) => opened && segment())
      .catch(() => setProblem("mic_silent"))
      .finally(() => (l.reviving = false));
  }, [closeMic, openMic, segment]);

  const tick = useCallback((analyser: AnalyserNode, samples: Float32Array<ArrayBuffer>) => {
    const l = live.current;
    if (l.closed || !l.stream) return;
    if (l.settle > 0) {
      l.settle--;
      return;
    }
    analyser.getFloatTimeDomainData(samples);
    const heard = rms(samples);
    if (l.calibrating > 0) {
      l.calibrating--;
      l.floor = Math.max(l.floor, heard);
      return;
    }
    // Turn-based: while Dancho thinks or talks, nothing said is heard.
    if (l.muted || l.state === "thinking" || l.state === "speaking") return;
    if (heard < DEAD_LEVEL && !l.spoke) {
      l.deadFor += TICK_MS;
      if (l.deadFor >= DEAD_MS) revive();
      return;
    }
    l.deadFor = 0;
    const threshold = Math.max(0.015, l.floor * 3);
    if (heard > threshold) {
      l.loudFor += TICK_MS;
      l.quietFor = 0;
      if (l.spoke) {
        l.pieceSpeech += TICK_MS;
        l.pieceLoud = true;
      }
    } else {
      l.quietFor += TICK_MS;
      if (l.quietFor > ONSET_MS) l.loudFor = 0;
      // The room's noise drifts; follow it slowly while nobody speaks.
      if (!l.spoke) l.floor = l.floor * 0.98 + heard * 0.02;
    }
    if (!l.spoke && l.loudFor >= ONSET_MS) {
      l.spoke = true;
      move("hearing");
    }
    if (l.spoke && l.quietFor >= SILENCE_MS) {
      endUtterance();
    } else if (l.spoke && l.quietFor >= PIECE_PAUSE_MS && l.pieceSpeech >= PIECE_MIN_MS) {
      cutPiece();
    } else if (!l.spoke && Date.now() - l.segmentStart > IDLE_SEGMENT_MS) {
      segment();
    }
  }, [endUtterance, cutPiece, segment, move, revive]);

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
    closeMic("auto");
    void l.ctx?.close();
    void l.wake?.release().catch(() => {});
    l.wake = null;
  }, [hush, closeMic]);

  // `ctx` is made by `unlockAudio` in the tap that opened the call. A closed one
  // means React ran this twice in development, after the tap had passed.
  const begin = useCallback(async (ctx: AudioContext) => {
    const l = live.current;
    const run = ++l.run;
    l.closed = false;
    l.calibrating = 10;
    l.floor = 0.01;
    l.ctx = ctx.state === "closed" ? unlockAudio() : ctx;
    const audio = l.ctx;
    const analyser = audio.createAnalyser();
    analyser.fftSize = 1024;
    analyser.smoothingTimeConstant = 0.75;
    l.mic = analyser;
    const opened = await openMic().catch(() => null);
    if (run !== l.run || opened === false) return;
    if (opened === null) {
      setProblem("mic");
      move("failed");
      return;
    }
    l.filler = api.speak(FILLER[lang], lang, new AbortController().signal).then(decode, () => null);
    l.waitFiller = api.speak(WAIT_FILLER[lang], lang, new AbortController().signal).then(decode, () => null);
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
  }, [lang, decode, openMic, tick, segment, move]);

  useEffect(() => {
    // Every state change in `begin` comes after it awaits the microphone.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    void begin(ctx);
    return hangUp;
  }, [ctx, begin, hangUp]);

  const toggleMute = useCallback(() => {
    const l = live.current;
    l.muted = !l.muted;
    l.revivals = 0;
    l.deadFor = 0;
    l.stream?.getAudioTracks().forEach((t) => (t.enabled = !l.muted));
    setMuted(l.muted);
  }, []);

  // A tap on the orb stops Dancho, or ends what you are saying.
  const tap = useCallback(() => {
    const s = live.current.state;
    if (s === "thinking" || s === "speaking") interrupt();
    else if (s === "hearing") endUtterance();
  }, [interrupt, endUtterance]);

  // Stops a reply to words never said and listens again; the mark lets a
  // review find what speech recognition got wrong.
  const misheard = useCallback(() => {
    const l = live.current;
    if (!question || marked) return;
    setMarked(true);
    if (l.answered === question) markMisheard(question);
    else l.misheard = question;
    if (l.state === "thinking" || l.state === "speaking") interrupt();
  }, [question, marked, interrupt]);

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

  return { state, heard, saying, problem, muted, marked, waiting, canMark: !!question && !marked, hangUp, toggleMute, tap, misheard, listen };
}

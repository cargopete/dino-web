"use client";

import { useSyncExternalStore } from "react";

// Chromium's install prompt is not in TypeScript's DOM library.
interface InstallPromptEvent extends Event {
  prompt(): Promise<void>;
  readonly userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}

export type Install =
  | { kind: "none" }
  | { kind: "prompt"; install: () => Promise<void> }
  | { kind: "ios"; safari: boolean };

let deferred: InstallPromptEvent | null = null;
let installed = false;
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((l) => l());

// Listen from module load, not on mount: the event fires once per page and
// often before the signed-in view (and its sidebar) exists.
if (typeof window !== "undefined") {
  window.addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    deferred = e as InstallPromptEvent;
    notify();
  });
  window.addEventListener("appinstalled", () => {
    deferred = null;
    installed = true;
    notify();
  });
}

async function install() {
  const e = deferred;
  if (!e) return;
  await e.prompt();
  const { outcome } = await e.userChoice;
  // A used prompt cannot be shown again; Chrome fires a fresh one if dismissed.
  deferred = null;
  if (outcome === "accepted") installed = true;
  notify();
}

function standalone(): boolean {
  return matchMedia("(display-mode: standalone)").matches || (navigator as Navigator & { standalone?: boolean }).standalone === true;
}

function ios(): { safari: boolean } | null {
  const ua = navigator.userAgent;
  // iPadOS asks for desktop sites by default and reports itself as a Mac.
  const apple = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  if (!apple) return null;
  return { safari: !/CriOS|FxiOS|EdgiOS|OPiOS|GSA\/|DuckDuckGo|YaBrowser/.test(ua) };
}

const NONE: Install = { kind: "none" };
const PROMPT: Install = { kind: "prompt", install };
const IOS_SAFARI: Install = { kind: "ios", safari: true };
const IOS_OTHER: Install = { kind: "ios", safari: false };

function snapshot(): Install {
  if (installed || standalone()) return NONE;
  if (deferred) return PROMPT;
  const apple = ios();
  if (apple) return apple.safari ? IOS_SAFARI : IOS_OTHER;
  return NONE;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useInstall(): Install {
  return useSyncExternalStore(subscribe, snapshot, () => NONE);
}

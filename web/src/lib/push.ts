import { api } from "./api";

// The server's key as the browser's push manager takes it.
export function keyBytes(key: string): Uint8Array<ArrayBuffer> {
  const raw = atob(key.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(key.length / 4) * 4, "="));
  const out = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

export const canNotify = () => typeof window !== "undefined" && "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;

// Asks once to send a notice when a research reply finishes, so it arrives
// with the app closed. Called from the tap that starts the research, as
// browsers allow the question only then. Quietly does nothing where it cannot.
export async function notifyWhenDone(): Promise<void> {
  if (!canNotify() || Notification.permission === "denied") return;
  const asked = Notification.permission === "granted" ? Promise.resolve("granted") : Notification.requestPermission();
  try {
    if ((await asked) !== "granted") return;
    const registration = await navigator.serviceWorker.register("/sw.js");
    await navigator.serviceWorker.ready;
    const existing = await registration.pushManager.getSubscription();
    const subscription =
      existing ?? (await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes((await api.push.key()).key) }));
    await api.push.subscribe(subscription.toJSON());
  } catch {}
}

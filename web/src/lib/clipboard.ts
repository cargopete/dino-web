type Clipboard = { writeText: (text: string) => Promise<void> };

// A page without focus can leave the write pending indefinitely, with nothing on screen.
const GIVE_UP_MS = 1500;

/** True when `text` reached the clipboard; false where there is none, as on plain http, or it refused or never answered. */
export async function copyText(text: string, clipboard: Clipboard | undefined = globalThis.navigator?.clipboard, wait = GIVE_UP_MS): Promise<boolean> {
  if (!clipboard?.writeText) return false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const late = new Promise<boolean>((resolve) => (timer = setTimeout(() => resolve(false), wait)));
    return await Promise.race([clipboard.writeText(text).then(() => true), late]);
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

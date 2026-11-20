type Clipboard = { writeText: (text: string) => Promise<void> };

/** True when `text` reached the clipboard; false where there is none, as on plain http, or it refused. */
export async function copyText(text: string, clipboard: Clipboard | undefined = globalThis.navigator?.clipboard): Promise<boolean> {
  if (!clipboard?.writeText) return false;
  try {
    await clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

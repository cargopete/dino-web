export type Lang = "en" | "bg";

export function amount(n: number, lang: Lang = "en"): string {
  if (n >= 1_000_000) {
    const millions = n / 1_000_000;
    const text = millions >= 10 || Number.isInteger(millions) ? String(Math.round(millions)) : millions.toFixed(1);
    return lang === "bg" ? `${text.replace(".", ",")} млн.` : `${text}M`;
  }
  return n.toLocaleString(lang);
}

// Before a choice is stored: Bulgarian when the browser lists it anywhere, as one
// set to English often does second, or when the clock is on Sofia time.
export function pickLang(stored: string | null, languages: readonly string[], timeZone: string): Lang {
  if (stored === "en" || stored === "bg") return stored;
  if (languages.some((l) => l.toLowerCase().startsWith("bg"))) return "bg";
  return timeZone === "Europe/Sofia" ? "bg" : "en";
}

// The suggestions and topic tags stream in as text at the end; nothing from the first "<" is said.
function visible(text: string): string {
  const at = text.indexOf("<");
  return at < 0 ? text : text.slice(0, at);
}

// What a sentence sounds like: no Markdown, no citation numbers, no links.
export function spoken(text: string): string {
  return text
    .replace(/\[\d+\]\([^)]*\)/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/https?:\/\/\S+/g, "")
    .replace(/[*_`#>|]+/g, "")
    .replace(/^\s*[-•]\s+/gm, "")
    .replace(/\s+/g, " ")
    .trim();
}

// How the server's call rule has a reply to speech not meant for Dancho begin.
export const NOT_FOR_ME = "[not for me]";

const MIN_SENTENCE = 24;
const MAX_SENTENCE = 400;

// Cuts a streamed reply into sentences worth a request each. It reads the whole
// text so far, so a reply followed again from the start is not said twice.
export class Sentences {
  private text = "";
  private taken = 0;
  private opened = false;
  // The reply began with NOT_FOR_ME: it answered speech that was not meant for Dancho.
  notForMe = false;

  restart() {
    this.text = "";
  }

  feed(delta: string): string[] {
    this.text += delta;
    return this.cut(false);
  }

  flush(): string[] {
    return this.cut(true);
  }

  // Nothing is said until the reply's start shows whether it is the mark.
  private open(seen: string, all: boolean): boolean {
    if (this.opened) return true;
    const lead = seen.trimStart();
    if (lead.startsWith(NOT_FOR_ME)) {
      this.notForMe = true;
      this.taken = seen.length - lead.length + NOT_FOR_ME.length;
    } else if (!all && NOT_FOR_ME.startsWith(lead)) {
      return false;
    }
    this.opened = true;
    return true;
  }

  private cut(all: boolean): string[] {
    const seen = visible(this.text);
    if (!this.open(seen, all)) return [];
    if (seen.length <= this.taken) return [];
    const rest = seen.slice(this.taken);
    let end = 0;
    if (all) {
      end = rest.length;
    } else {
      // A stop followed by a space or a new line, far enough in that "т.е." and "2.5" are not ends.
      const boundary = /[.!?…]+["“”»)]*\s+|\n+/g;
      for (let m = boundary.exec(rest); m; m = boundary.exec(rest)) {
        const at = m.index + m[0].length;
        if (at - end >= MIN_SENTENCE || /\n/.test(m[0])) end = at;
        if (end > MAX_SENTENCE) break;
      }
      if (!end && rest.length > MAX_SENTENCE) {
        const comma = rest.lastIndexOf(", ", MAX_SENTENCE);
        end = comma > MIN_SENTENCE ? comma + 2 : MAX_SENTENCE;
      }
    }
    if (!end) return [];
    this.taken += end;
    const said = spoken(rest.slice(0, end));
    return said ? [said] : [];
  }
}

// The language a transcript is in, from its letters. Scribe writes what was
// said in its own script even when told to expect the other language, so a
// Bulgarian sentence in an English call still comes back in Cyrillic.
export function scriptLanguage(text: string): "bg" | "en" | null {
  const cyrillic = (text.match(/[Ѐ-ӿ]/g) ?? []).length;
  const latin = (text.match(/[A-Za-z]/g) ?? []).length;
  // A brand or a name in the other script is not a change of language.
  const words = text.match(/\p{L}[\p{L}\p{M}'’-]*/gu);
  if (cyrillic + latin < 6 || !words || words.length < 2) return null;
  if (cyrillic > latin * 2) return "bg";
  if (latin > cyrillic * 2) return "en";
  return null;
}

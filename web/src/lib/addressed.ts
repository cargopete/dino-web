// Whether a call turn is sent to Dancho at all. After two replies in a row to
// speech that was not meant for it, nothing is sent until someone says its name.
const WAIT_AFTER = 2;

export function namesDancho(text: string): boolean {
  return /данч|дънч|dancho/i.test(text);
}

export class Addressed {
  private strangers = 0;
  // Utterances not sent since the last reply, for its trace.
  ignored = 0;

  get waiting(): boolean {
    return this.strangers >= WAIT_AFTER;
  }

  // Whether to send what was heard.
  heard(text: string): boolean {
    if (!this.waiting) return true;
    if (namesDancho(text)) {
      this.strangers = 0;
      return true;
    }
    this.ignored++;
    return false;
  }

  answered(notForMe: boolean) {
    this.strangers = notForMe ? this.strangers + 1 : 0;
  }
}

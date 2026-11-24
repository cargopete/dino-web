// Sources the БГ-мама switch read are shown apart from the rest, which would
// have been there with the switch off.

import type { Source } from "./types.ts";

export type Numbered = { source: Source; n: number };

// Each keeps its number in the reply, so [3] in the text is still card 3.
export function byOrigin(sources: Source[]): { forum: Numbered[]; other: Numbered[] } {
  const numbered = sources.map((source, i) => ({ source, n: i + 1 }));
  return {
    forum: numbered.filter(({ source }) => source.origin === "bgmamma"),
    other: numbered.filter(({ source }) => source.origin !== "bgmamma"),
  };
}

export function fromForum(href: string | undefined, sources: Source[]): boolean {
  return !!href && sources.some((s) => s.url === href && s.origin === "bgmamma");
}

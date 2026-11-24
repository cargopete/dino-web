import type { Model } from "./types.ts";

/** The model a new chat starts on: the last cheap pick, never an expensive one (#383). */
export function startingModel(list: Model[], stored: string | null): Model | undefined {
  const kept = list.find((m) => m.key === stored && !m.expensive);
  return kept ?? list.find((m) => m.default) ?? list[0];
}

/** Whether a pick is remembered for the chats after this one. */
export function remembered(model: Model | undefined): boolean {
  return !!model && !model.expensive;
}

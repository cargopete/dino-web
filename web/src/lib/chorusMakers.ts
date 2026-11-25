// Who receives a Chorus question, read from the lineup the server sends, so the copy cannot outlive a model.
const MAKERS: [string, string][] = [
  ["Claude", "Anthropic"],
  ["GPT", "OpenAI"],
  ["Grok", "xAI"],
  ["Kimi", "Moonshot AI"],
  ["Gemini", "Google"],
];

export function chorusMakers(names: string[]): string[] {
  const out: string[] = [];
  for (const name of names) {
    const maker = MAKERS.find(([prefix]) => name.startsWith(prefix))?.[1] ?? name;
    if (!out.includes(maker)) out.push(maker);
  }
  return out;
}

export function listed(items: string[], and: string): string {
  return items.length < 2 ? items.join("") : `${items.slice(0, -1).join(", ")} ${and} ${items[items.length - 1]}`;
}

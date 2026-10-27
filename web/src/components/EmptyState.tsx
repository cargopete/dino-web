const EXAMPLES = [
  { kicker: "News", prompt: "What happened in the news today? Give me the five biggest stories." },
  { kicker: "Travel", prompt: "Plan three relaxed days in Lisbon in November, with food stops." },
  { kicker: "Recipes", prompt: "A weeknight shakshuka for two, with what to swap if I have no peppers." },
  { kicker: "Explain", prompt: "How do noise-cancelling headphones actually work?" },
];

export function EmptyState({ onPick }: { onPick: (prompt: string) => void }) {
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="rise mx-auto flex min-h-full w-full max-w-3xl flex-col justify-center px-4 py-10 sm:px-6">
        <p className="kicker mb-3">dancho</p>
        <h1 className="max-w-[16ch] text-[clamp(1.9rem,5vw,2.8rem)] leading-[1.1] font-semibold tracking-[-0.03em]">
          Ask anything. It reads the web first.
        </h1>
        <p className="mt-4 max-w-[52ch] text-muted">
          Answers come with the pages they were drawn from, numbered, so you can check them.
        </p>
        <ul className="mt-8 grid grid-cols-1 gap-3 sm:grid-cols-2">
          {EXAMPLES.map((e) => (
            <li key={e.kicker}>
              <button
                type="button"
                onClick={() => onPick(e.prompt)}
                className="flex h-full w-full flex-col gap-2 rounded-[10px] border border-line bg-elev p-4 text-left transition duration-200 hover:-translate-y-[3px] hover:border-line-hi active:scale-[0.98]"
              >
                <span className="kicker">{e.kicker}</span>
                <span className="text-[0.95rem] leading-snug text-ink">{e.prompt}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

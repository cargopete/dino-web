// The dinosaur the dino CLI opens with (crates/dino-cli/src/greeting.rs), inked the same way:
// p the hide, s the plates, o a spot carrying its own ground, e the eye, g the stone.
const ART: readonly (readonly [string, string])[] = [
  ["              /\\    /\\    /\\", "              ss    ss    ss"],
  ["            _/  \\__/  \\__/  \\_           .--.", "            ss  ssss  ssss  ss           pppp"],
  ["         .-'                  '-.       / o  \\", "         ppp                  ppp       p e  p"],
  ["     _.-'   o       o       o    '-----'   .-'", "     pppp   o       o       o    ppppppp   ppp"],
  ["  <-'__        o        o             ._.-'", "  ppppp        o        o             ppppp"],
  ["       '--.__   ___________   ___.--''", "       pppppp   ppppppppppp   pppppppp"],
  ["             | |           | |", "             p p           p p"],
  ["            _| |_         _| |_", "            pp pp         pp pp"],
  [" ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~", " gggggggggggggggggggggggggggggggggggggggggggggggg"],
];

const INK: Record<string, string> = {
  p: "text-accent",
  s: "text-muted",
  o: "bg-hide text-spot",
  e: "font-bold text-person",
  g: "text-faint",
};

function runs(line: string, inks: string): { text: string; ink: string }[] {
  const out: { text: string; ink: string }[] = [];
  for (let i = 0; i < line.length; ) {
    const ink = inks[i] ?? " ";
    let end = i + 1;
    while (end < line.length && (inks[end] ?? " ") === ink) end++;
    out.push({ text: line.slice(i, end), ink });
    i = end;
  }
  return out;
}

// Decorative, so hidden from screen readers; left out on a phone too narrow for its 49 columns.
export function DinoArt({ className = "" }: { className?: string }) {
  return (
    <pre aria-hidden="true" className={`font-mono text-[10px] leading-[1.2] whitespace-pre select-none max-[379px]:hidden ${className}`}>
      {ART.map(([line, inks], row) => (
        <span key={row} className="block">
          {runs(line, inks).map((r, i) =>
            INK[r.ink] ? (
              <span key={i} className={INK[r.ink]}>
                {r.text}
              </span>
            ) : (
              r.text
            ),
          )}
        </span>
      ))}
    </pre>
  );
}

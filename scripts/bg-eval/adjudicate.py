#!/usr/bin/env python3
"""Rebuilds the eval set: every mark any pass made (opus.json and runs/*.json), ruled on by Opus.

Writes gold.json, the same shape as opus.json, holding only the marks Opus upholds.
"""

import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from check import ask, place

HERE = Path(__file__).resolve().parent
JUDGE = "claude-opus-5-5"
RULE = (
    "You are an educated native Bulgarian editor. Below is a reply written in Bulgarian, then numbered "
    "suggested corrections. For each, decide whether an editor would certainly correct it: a real error "
    "in spelling, grammar, the definite article, commas, word choice, a calque or Russianism, English "
    "where Bulgarian is expected, ти/Вие, or plainly unnatural phrasing. Taste and acceptable variants "
    "are not errors. Quotation marks and в/във, с/със are not judged here: answer no for those. "
    "Answer with a JSON array only, one object per suggestion in order: "
    '[{"n": 1, "error": true, "category": "spelling|grammar|article|punctuation|word|calque|english|register|style", "fix": "..."}].'
)


def main():
    replies = {r["id"]: r["content"] for r in map(json.loads, (HERE / "replies.jsonl").read_text().splitlines())}
    first = json.loads((HERE / "opus.json").read_text())
    runs = [json.loads(p.read_text()) for p in sorted((HERE / "runs").glob("*.json"))]
    candidates = {}
    for id_, content in replies.items():
        spans = [(m["start"], m["end"], m["text"], m["fix"]) for m in first.get(id_, {}).get("marks", [])]
        for run in runs:
            for mark in run.get(id_, []):
                at = place(content, mark)
                if at and not any(at[0] < s[1] and s[0] < at[1] for s in spans):
                    spans.append((at[0], at[1], mark["text"], mark.get("fix", "")))
        candidates[id_] = sorted(spans)

    def rule(id_):
        spans = candidates[id_]
        if not spans:
            return id_, []
        listed = "\n".join(f"{n}. „{t}“ → „{f}“ (at: …{replies[id_][max(0, s - 40):e + 40]}…)" for n, (s, e, t, f) in enumerate(spans, 1))
        answer = ask(JUDGE, f"{RULE}\n\nReply:\n{replies[id_]}\n\nSuggestions:\n{listed}")
        text = "".join(p.get("text", "") for p in answer.get("content", []))
        try:
            verdicts = json.loads(text[text.find("["):text.rfind("]") + 1])
        except json.JSONDecodeError:
            return id_, None
        kept = []
        for verdict in verdicts:
            n = verdict.get("n", 0)
            if verdict.get("error") and 1 <= n <= len(spans):
                s, e, t, f = spans[n - 1]
                kept.append({"start": s, "end": e, "text": t, "category": verdict.get("category", "style"), "fix": verdict.get("fix", f)})
        return id_, kept

    with ThreadPoolExecutor(8) as pool:
        ruled = dict(pool.map(rule, candidates))
    failed = [i for i, v in ruled.items() if v is None]
    gold = {i: {"marks": v or []} for i, v in ruled.items()}
    (HERE / "gold.json").write_text(json.dumps(gold, ensure_ascii=False, indent=1))
    total = sum(len(c) for c in candidates.values())
    upheld = sum(len(v["marks"]) for v in gold.values())
    print(f"{total} candidate marks, {upheld} upheld, {len(failed)} replies not ruled on")


if __name__ == "__main__":
    main()

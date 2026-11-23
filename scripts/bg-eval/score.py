#!/usr/bin/env python3
"""Scores the stored checker runs (runs/*.json) against gold.json, without calling any model."""

import json
from pathlib import Path

from check import place

HERE = Path(__file__).resolve().parent
replies = {r["id"]: r for r in map(json.loads, (HERE / "replies.jsonl").read_text().splitlines())}
gold = json.loads((HERE / "gold.json").read_text())
for path in sorted((HERE / "runs").glob("*.json")):
    run = json.loads(path.read_text())
    found = hit = total = caught = clean = flagged = 0
    for id_, marks in run.items():
        spans = [s for s in (place(replies[id_]["content"], m) for m in marks) if s]
        truth = [(m["start"], m["end"]) for m in gold[id_]["marks"]]
        over = lambda a, b: a[0] < b[1] and b[0] < a[1]
        found += len(spans); hit += sum(any(over(s, t) for t in truth) for s in spans)
        total += len(truth); caught += sum(any(over(t, s) for s in spans) for t in truth)
        if not truth:
            clean += 1; flagged += bool(spans)
    print(f"{path.stem:20} {len(run):3} replies  precision {hit / max(found, 1):.0%}  recall {caught / max(total, 1):.0%}  clean flagged {flagged}/{clean}")

per = {}
for id_, g in gold.items():
    r = replies[id_]; m = per.setdefault(r["model"], [0, 0, 0, 0])
    m[0] += 1; m[1] += bool(g["marks"]); m[2] += len(g["marks"]); m[3] += len(r["content"].split())
print("\nerrors in production replies, by model")
for model, (n, bad, marks, words) in sorted(per.items(), key=lambda x: -x[1][0]):
    print(f"{model:20} {n:3} replies, {bad / n:4.0%} with an error, {1000 * marks / words:4.1f} per 1000 words")

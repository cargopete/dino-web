#!/usr/bin/env python3
"""Turns the Opus readers' batches/out-*.json into opus.json, marks placed by character offset."""

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
CATEGORIES = {"spelling", "grammar", "article", "punctuation", "word", "calque", "english", "register", "style"}

replies = {r["id"]: r["content"] for r in map(json.loads, (HERE / "replies.jsonl").read_text().splitlines())}
out, lost, seen = {}, [], set()
for path in sorted((HERE / "batches").glob("out-*.json")):
    for result in json.loads(path.read_text())["results"]:
        content = replies.get(result["id"])
        if content is None:
            continue
        seen.add(result["id"])
        marks = []
        for mark in result["marks"]:
            text, context = mark.get("text", ""), mark.get("context", "")
            at = content.find(context) if context and text in context else -1
            at = at + context.find(text) if at >= 0 else content.find(text)
            if not text or at < 0 or mark.get("category") not in CATEGORIES:
                lost.append((result["id"], mark))
                continue
            # Offsets in code points, as the page counts them.
            start = len(content[:at])
            marks.append({"start": start, "end": start + len(text), "text": text, "category": mark["category"],
                          "fix": mark.get("fix", ""), "why": mark.get("why", "")})
        out[result["id"]] = {"marks": sorted(marks, key=lambda m: m["start"])}
(HERE / "opus.json").write_text(json.dumps(out, ensure_ascii=False, indent=1))
print(f"{len(seen)} of {len(replies)} replies, {sum(len(v['marks']) for v in out.values())} marks placed, {len(lost)} not found")
for id_, mark in lost[:10]:
    print("  lost", id_[:8], mark)

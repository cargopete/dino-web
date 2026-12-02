#!/usr/bin/env python3
"""Scores a proofreading model against Opus's labels (opus.json), the eval set for #356.

ANTHROPIC_API_KEY=... python3 check.py claude-haiku-5-5 [limit]
Another provider's Anthropic-format endpoint with ANTHROPIC_BASE_URL, such as
https://api.deepseek.com/anthropic or https://api.moonshot.ai/anthropic; NO_THINKING=1 turns thinking off.
Prints precision (its marks Opus also made), recall (Opus's marks it found), how many replies
Opus called clean that it flagged, and its cost; keeps its marks in runs/<model>.json.
"""

import json
import os
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROMPT = (HERE / "prompt.txt").read_text()
# USD per million tokens, input and output, list prices.
PRICES = {"claude-haiku-5-5": (1.0, 5.0), "claude-sonnet-5-5": (3.0, 15.0), "claude-opus-5-5": (5.0, 25.0),
          "deepseek-flash": (0.30, 1.20), "deepseek-v4-pro": (1.32, 3.96), "kimi-k3.1-pro": (2.0, 10.0)}
BASE = os.environ.get("ANTHROPIC_BASE_URL", "https://api.anthropic.com").rstrip("/")


def ask(model, content):
    body = json.dumps({
        "model": model, "max_tokens": 16000, "system": PROMPT,
        "messages": [{"role": "user", "content": content}],
        **({"thinking": {"type": "disabled"}} if os.environ.get("NO_THINKING") else {}),
    }).encode()
    request = urllib.request.Request(f"{BASE}/v1/messages", body, {
        "x-api-key": os.environ["ANTHROPIC_API_KEY"], "anthropic-version": "2023-06-01",
        "content-type": "application/json",
    })
    for attempt in range(4):
        try:
            began = time.monotonic()
            with urllib.request.urlopen(request, timeout=300) as response:
                return {**json.loads(response.read()), "secs": time.monotonic() - began}
        except Exception as error:  # A 429 or 529 is retried; the last failure is reported.
            if attempt == 3:
                return {"error": str(error)}
            time.sleep(5 * (attempt + 1))


def marks_of(answer):
    text = "".join(part.get("text", "") for part in answer.get("content", []))
    start, end = text.find("["), text.rfind("]")
    try:
        return json.loads(text[start:end + 1]) if start >= 0 else []
    except json.JSONDecodeError:
        return None


def place(content, mark):
    text, context = mark.get("text", ""), mark.get("context", "")
    at = content.find(context) if context and text in context else -1
    at = at + context.find(text) if at >= 0 else content.find(text)
    return (at, at + len(text)) if text and at >= 0 else None


def main():
    model = sys.argv[1]
    limit = int(sys.argv[2]) if len(sys.argv) > 2 else None
    replies = [json.loads(line) for line in (HERE / "replies.jsonl").read_text().splitlines()]
    gold = json.loads((HERE / ("gold.json" if (HERE / "gold.json").exists() else "opus.json")).read_text())
    replies = [r for r in replies if r["id"] in gold][:limit]
    with ThreadPoolExecutor(8) as pool:
        answers = list(pool.map(lambda r: ask(model, r["content"]), replies))
    found = hit = gold_total = gold_hit = clean = clean_flagged = broken = 0
    tokens_in = tokens_out = 0
    kept = {}
    for reply, answer in zip(replies, answers):
        usage = answer.get("usage", {})
        tokens_in += usage.get("input_tokens", 0)
        tokens_out += usage.get("output_tokens", 0)
        marks = marks_of(answer)
        if marks is None or "error" in answer:
            broken += 1
            continue
        spans = [s for s in (place(reply["content"], m) for m in marks) if s]
        truth = [(m["start"], m["end"]) for m in gold[reply["id"]]["marks"]]
        overlaps = lambda a, b: a[0] < b[1] and b[0] < a[1]
        found += len(spans)
        hit += sum(any(overlaps(s, t) for t in truth) for s in spans)
        gold_total += len(truth)
        gold_hit += sum(any(overlaps(t, s) for s in spans) for t in truth)
        if not truth:
            clean += 1
            clean_flagged += bool(spans)
        kept[reply["id"]] = marks
    (HERE / "runs").mkdir(exist_ok=True)
    (HERE / "runs" / f"{model}.json").write_text(json.dumps(kept, ensure_ascii=False, indent=1))
    secs = sorted(a["secs"] for a in answers if "secs" in a)
    if secs:
        print(f"  seconds per reply: median {secs[len(secs) // 2]:.1f}, slowest tenth from {secs[len(secs) * 9 // 10]:.1f}")
    price_in, price_out = PRICES.get(model, (0, 0))
    cost = (tokens_in * price_in + tokens_out * price_out) / 1e6
    print(f"{model}: {len(replies)} replies, {broken} unreadable answers")
    print(f"  precision {hit}/{found} = {hit / max(found, 1):.0%}, recall {gold_hit}/{gold_total} = {gold_hit / max(gold_total, 1):.0%}")
    print(f"  clean replies flagged {clean_flagged}/{clean} = {clean_flagged / max(clean, 1):.0%}")
    print(f"  ${cost:.2f} for the run, ${cost / max(len(replies), 1) * 1000:.2f} per thousand replies")


if __name__ == "__main__":
    main()

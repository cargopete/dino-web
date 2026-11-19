#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["anthropic", "pymupdf"]
# ///
"""The Claude baseline: asks every question of Claude Opus 5.5 through the
Anthropic API with the whole corpus in context, as the nearest automatable
stand-in for a Claude Project. The calculus book is 873 pages and 41 MB, over
the API's 600-page and 32 MB PDF limits, so it goes in as its extracted text
with a marker per PDF page; the four-page Bulgarian article goes in as the PDF
itself. The corpus prefix is cached, so only the first question pays for it.

    python3 scripts/projects-eval/run_claude.py --out scripts/projects-eval/results/claude.jsonl

Needs ANTHROPIC_API_KEY (or an `ant auth login` profile).
"""

import argparse
import base64
import json
import os
import re
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

import anthropic
import fitz

from common import corpus, corpus_path, questions, read_jsonl

MODEL = "claude-opus-5-5"

SYSTEM = """You are working inside a project. Its knowledge is the two documents below: \
CalculusVolume1-OP.pdf (given as extracted text, one <page number="N"> element per PDF page) \
and proizvodna-bg-wikipedia.pdf (given as the PDF). Answer the person's question from these \
documents. Whenever you use them, cite the PDF page right after the claim, in the form \
[CalculusVolume1-OP.pdf p. N] or [proizvodna-bg-wikipedia.pdf p. N]. Answer in the language \
of the question."""

CITE = re.compile(r"\[([^\[\]]*?)\bpp?\.\s*([0-9][0-9,\s–\-]*)\]")


def cited_pages(answer):
    cited = []
    for name, spec in CITE.findall(answer or ""):
        doc = "bg" if "proizvodna" in name else "calc1" if "Calculus" in name or not name.strip() else None
        for part in re.split(r",\s*", spec.strip()):
            bounds = [int(x) for x in re.split(r"\s*[–-]\s*", part) if x.strip().isdigit()]
            if not bounds:
                continue
            lo, hi = bounds[0], bounds[-1]
            for page in range(lo, min(hi, lo + 9) + 1):
                entry = {"doc": doc, "page": page}
                if entry not in cited:
                    cited.append(entry)
    return cited


def corpus_blocks():
    with fitz.open(corpus_path("calc1")) as doc:
        book = "\n".join(
            f'<page number="{i}">\n{page.get_text().strip()}\n</page>' for i, page in enumerate(doc, 1)
        )
    with open(corpus_path("bg"), "rb") as f:
        article = base64.standard_b64encode(f.read()).decode()
    return [
        {
            "type": "document",
            "source": {"type": "base64", "media_type": "application/pdf", "data": article},
            "title": "proizvodna-bg-wikipedia.pdf",
        },
        {
            "type": "text",
            "text": f'<document name="CalculusVolume1-OP.pdf">\n{book}\n</document>',
            "cache_control": {"type": "ephemeral", "ttl": "1h"},
        },
    ]


def ask(client, blocks, question):
    start = time.monotonic()
    first_text = None
    with client.beta.messages.stream(
        model=MODEL,
        max_tokens=64000,
        system=SYSTEM,
        messages=[{"role": "user", "content": blocks + [{"type": "text", "text": question}]}],
        betas=["server-side-fallback-2026-07-01"],
        fallbacks="default",
    ) as stream:
        for event in stream:
            if first_text is None and event.type == "content_block_delta" and event.delta.type == "text_delta":
                first_text = time.monotonic() - start
        message = stream.get_final_message()
    answer = "".join(b.text for b in message.content if b.type == "text")
    return message, answer, time.monotonic() - start, first_text


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", required=True)
    parser.add_argument("--only", help="comma-separated question ids")
    parser.add_argument("--workers", type=int, default=4, help="parallel questions after the first")
    args = parser.parse_args()

    client = anthropic.Anthropic(max_retries=4)
    blocks = corpus_blocks()
    done = {r["id"] for r in read_jsonl(args.out)} if os.path.exists(args.out) else set()
    only = set(args.only.split(",")) if args.only else None
    todo = [q for q in questions() if q["id"] not in done and (only is None or q["id"] in only)]
    lock = threading.Lock()
    out = open(args.out, "a", encoding="utf-8")

    def run(q):
        try:
            message, answer, seconds, first_text = ask(client, blocks, q["question"])
            error = "refusal" if message.stop_reason == "refusal" else None
            usage = message.usage
            tokens = {
                "input": usage.input_tokens,
                "cache_read": usage.cache_read_input_tokens,
                "cache_write": usage.cache_creation_input_tokens,
                "output": usage.output_tokens,
            }
            model, stop = message.model, message.stop_reason
        except anthropic.APIError as e:
            answer, seconds, first_text, error, tokens, model, stop = "", 0, None, str(e)[:500], {}, None, None
        record = {
            "id": q["id"],
            "system": "claude",
            "question": q["question"],
            "answer": answer,
            "cited": cited_pages(answer),
            "model": model,
            "stop_reason": stop,
            "seconds": round(seconds, 2),
            "first_text_seconds": round(first_text, 2) if first_text is not None else None,
            "tokens": tokens,
            "error": error,
        }
        with lock:
            out.write(json.dumps(record, ensure_ascii=False) + "\n")
            out.flush()
            print(f"{q['id']}: {len(answer)} chars, {record['seconds']}s, {tokens}"
                  f"{', ERROR ' + error if error else ''}", file=sys.stderr, flush=True)

    if todo:
        run(todo[0])  # writes the cache the rest read
        with ThreadPoolExecutor(args.workers) as pool:
            list(pool.map(run, todo[1:]))
    out.close()


if __name__ == "__main__":
    main()

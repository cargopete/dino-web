#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["anthropic", "pymupdf"]
# ///
"""The Claude baseline: asks every question of Claude Opus 5.5 through the
Anthropic API with the whole corpus in context, as the nearest automatable
stand-in for a Claude Project. The calculus books are over the API's 600-page
and 32 MB PDF limits together, so they go in as their extracted text with a
marker per PDF page; the four-page Bulgarian article goes in as the PDF itself.
The corpus prefix is cached, so only the first question pays for it.

    python3 scripts/projects-eval/run_claude.py --questions questions-v2.json \
        --out scripts/projects-eval/results/claude.jsonl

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

from common import corpus, corpus_path, questions, read_jsonl, set_documents, use_questions

MODEL = "claude-opus-5-5"
# Small enough to read as the PDF itself, figures included.
PDF_PAGES = 20

SYSTEM = """You are working inside a project. Its knowledge is the documents below: \
{described}. Answer the person's question from these documents. Whenever you use them, cite \
the PDF page right after the claim, in the form {forms}. Answer in the language of the question."""

CITE = re.compile(r"\[([^\[\]]*?)\bpp?\.\s*([0-9][0-9,\s–\-]*)\]")


def as_pdf(key):
    return corpus()[key]["pages"] <= PDF_PAGES


def system_prompt():
    docs = corpus()
    described, forms = [], []
    for key in set_documents():
        name = docs[key]["file"]
        how = "given as the PDF" if as_pdf(key) else 'given as extracted text, one <page number="N"> element per PDF page'
        described.append(f"{name} ({how})")
        forms.append(f"[{name} p. N]")
    return SYSTEM.format(described=", ".join(described), forms=" or ".join(forms))


def doc_for(name):
    name = name.strip()
    for key in set_documents():
        stem = os.path.splitext(corpus()[key]["file"])[0]
        if stem.casefold() in name.casefold():
            return key
    # An unnamed citation in the v1 set meant the book.
    return "calc1" if not name and "calc1" in set_documents() else None


def cited_pages(answer):
    cited = []
    for name, spec in CITE.findall(answer or ""):
        doc = doc_for(name)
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
    pdfs, texts = [], []
    for key in set_documents():
        name = corpus()[key]["file"]
        if as_pdf(key):
            with open(corpus_path(key), "rb") as f:
                data = base64.standard_b64encode(f.read()).decode()
            pdfs.append({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": data},
                         "title": name})
            continue
        with fitz.open(corpus_path(key)) as doc:
            pages = "\n".join(f'<page number="{i}">\n{page.get_text().strip()}\n</page>' for i, page in enumerate(doc, 1))
        texts.append({"type": "text", "text": f'<document name="{name}">\n{pages}\n</document>'})
    blocks = pdfs + texts
    blocks[-1]["cache_control"] = {"type": "ephemeral", "ttl": "1h"}
    return blocks


def ask(client, system, blocks, question):
    start = time.monotonic()
    first_text = None
    with client.beta.messages.stream(
        model=MODEL,
        max_tokens=64000,
        system=system,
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
    parser.add_argument("--questions", help="question set file (default questions.json, v1)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--only", help="comma-separated question ids")
    parser.add_argument("--workers", type=int, default=4, help="parallel questions after the first")
    args = parser.parse_args()
    use_questions(args.questions)

    client = anthropic.Anthropic(max_retries=4)
    system, blocks = system_prompt(), corpus_blocks()
    done = {r["id"] for r in read_jsonl(args.out)} if os.path.exists(args.out) else set()
    only = set(args.only.split(",")) if args.only else None
    todo = [q for q in questions() if q["id"] not in done and (only is None or q["id"] in only)]
    lock = threading.Lock()
    out = open(args.out, "a", encoding="utf-8")

    def run(q):
        try:
            message, answer, seconds, first_text = ask(client, system, blocks, q["question"])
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
            "truncated": stop == "max_tokens",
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

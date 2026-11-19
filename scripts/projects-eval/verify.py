#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["pymupdf"]
# ///
"""Checks the question set against the corpus text with PyMuPDF: every evidence
snippet must be on its gold page, every gold page must exist, and every
`absent` term must appear nowhere in the document the question is about.

    python3 scripts/projects-eval/verify.py
"""

import sys
from collections import Counter

import fitz

from common import corpus, corpus_path, flat, questions


def main():
    texts = {}
    for key in corpus():
        with fitz.open(corpus_path(key)) as doc:
            texts[key] = [flat(page.get_text()) for page in doc]
    whole = {key: " ".join(pages).casefold() for key, pages in texts.items()}

    problems, seen = [], set()
    for q in questions():
        if q["id"] in seen:
            problems.append(f"{q['id']}: duplicate id")
        seen.add(q["id"])
        pages = texts[q["doc"]]
        for p in q.get("pages", []):
            if not 1 <= p <= len(pages):
                problems.append(f"{q['id']}: page {p} is outside {q['doc']}")
        for ev in q.get("evidence", []):
            if ev["page"] not in q["pages"]:
                problems.append(f"{q['id']}: evidence page {ev['page']} is not a gold page")
            if ev.get("type") == "image":
                continue
            if flat(ev["text"]) not in pages[ev["page"] - 1]:
                problems.append(f"{q['id']}: not on p. {ev['page']}: {ev['text'][:70]}")
        for term in q.get("absent", []):
            if term.casefold() in whole[q["doc"]]:
                problems.append(f"{q['id']}: '{term}' does occur in {q['doc']}")
        if q["category"] == "unanswerable" and (q.get("pages") or not q.get("absent")):
            problems.append(f"{q['id']}: an unanswerable needs absent terms and no gold pages")
        if q["category"] != "unanswerable" and not q.get("evidence"):
            problems.append(f"{q['id']}: no evidence")

    qs = questions()
    print(f"{len(qs)} questions:", dict(Counter(q["category"] for q in qs)))
    print("languages:", dict(Counter(q["lang"] for q in qs)))
    for line in problems:
        print("FAIL", line)
    print("ok" if not problems else f"{len(problems)} problems")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()

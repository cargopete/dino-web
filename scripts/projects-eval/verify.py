#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["pymupdf"]
# ///
"""Checks a question set against the corpus text with PyMuPDF: every evidence
snippet must be on its gold page, every gold page must exist, and every
`absent` term must appear nowhere in the documents the set is about. Evidence
of type `drawn` is set as vector graphics: its anchor must be on the page's
text layer and each drawn value must be missing from it.

    python3 scripts/projects-eval/verify.py [--questions questions-v2.json]
"""

import argparse
import sys
from collections import Counter

import fitz

from common import corpus_path, flat, gold_pages, questions, set_documents, use_questions


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--questions", help="question set file (default questions.json, v1)")
    args = parser.parse_args()
    use_questions(args.questions)

    texts = {}
    for key in set_documents():
        with fitz.open(corpus_path(key)) as doc:
            texts[key] = [flat(page.get_text()) for page in doc]
    whole = {key: " ".join(pages).casefold() for key, pages in texts.items()}

    problems, seen = [], set()
    for q in questions():
        if q["id"] in seen:
            problems.append(f"{q['id']}: duplicate id")
        seen.add(q["id"])
        gold = gold_pages(q)
        for doc, p in gold:
            if doc not in texts or not 1 <= p <= len(texts[doc]):
                problems.append(f"{q['id']}: page {p} is outside {doc}")
        for ev in q.get("evidence", []):
            doc = ev.get("doc", q.get("doc"))
            if (doc, ev["page"]) not in gold:
                problems.append(f"{q['id']}: evidence {doc} p. {ev['page']} is not a gold page")
                continue
            page = texts[doc][ev["page"] - 1]
            if ev.get("type") == "image":
                continue
            if ev.get("type") == "drawn":
                if flat(ev["anchor"]) not in page:
                    problems.append(f"{q['id']}: anchor not on {doc} p. {ev['page']}: {ev['anchor'][:70]}")
                for value in ev["drawn"]:
                    if flat(value) in page:
                        problems.append(f"{q['id']}: '{value}' is in the text layer of {doc} p. {ev['page']}")
                continue
            if flat(ev["text"]) not in page:
                problems.append(f"{q['id']}: not on {doc} p. {ev['page']}: {ev['text'][:70]}")
        # A v1 unanswerable is about its one document; a v2 one about all of them.
        about = {q["doc"]: whole[q["doc"]]} if q.get("doc") else whole
        for term in q.get("absent", []):
            for doc, text in about.items():
                if term.casefold() in text:
                    problems.append(f"{q['id']}: '{term}' does occur in {doc}")
        if q["category"] == "unanswerable" and (gold or not q.get("absent")):
            problems.append(f"{q['id']}: an unanswerable needs absent terms and no gold pages")
        if q["category"] != "unanswerable" and not q.get("evidence"):
            problems.append(f"{q['id']}: no evidence")
        if q["category"] == "long" and "rubric" not in q and "sections" not in q:
            problems.append(f"{q['id']}: a long task needs a rubric")
        for query in q.get("queries", []):
            if len(query) > 100:
                problems.append(f"{q['id']}: search query over 100 characters: {query[:40]}")

    qs = questions()
    print(f"{len(qs)} questions:", dict(Counter(q["category"] for q in qs)))
    print("languages:", dict(Counter(q["lang"] for q in qs)))
    for line in problems:
        print("FAIL", line)
    print("ok" if not problems else f"{len(problems)} problems")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()

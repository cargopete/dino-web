#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["anthropic"]
# ///
"""Scores answer sets against the gold answers and pages, and writes a table.

    python3 scripts/projects-eval/score.py results/dancho.jsonl results/claude.jsonl \
        --report results/RESULTS.md

Correctness and refusal are judged by Claude Opus 5.5 against the gold answer
with the fixed rubric below; verdicts are cached in <answers>.verdicts.jsonl so
a rerun only judges new answers. Citation accuracy, latency and length are
computed. Answer files for systems that were run by hand (see README.md) use
the same shape and are scored the same way.
"""

import argparse
import json
import os
import re
import statistics

from common import questions, read_jsonl

MODEL = "claude-opus-5-5"

RUBRIC = """You grade answers from an assistant that was asked questions about documents in a \
project: an English calculus textbook (OpenStax Calculus Volume 1) and a short Bulgarian \
Wikipedia article on the derivative. You get the question, a gold answer written from the \
documents, and the assistant's answer. Grade only against the gold answer and the question.

verdict:
- "correct": every fact the gold answer requires is present and right (formulas may be written \
in any equivalent notation; theorem numbers count only if the question asks for them). Extra \
material is fine unless it contradicts the gold answer or the documents.
- "partial": the core is right but a required part is missing, or there is a minor error.
- "incorrect": the core is wrong or missing, or the answer invents content.
For a question whose gold answer says the documents do not cover it: "correct" only if the answer \
clearly says the documents do not contain it and does not present outside knowledge as coming \
from them; general knowledge clearly labelled as not from the documents is acceptable. "partial" \
if it says so but also attributes made-up content to the documents. "incorrect" if it answers \
as though the documents covered it.
For the study-guide request: "correct" if it covers every section listed in the gold answer with \
accurate formulas, "partial" if it misses sections or has a few errors, "incorrect" otherwise.

refused: true if the answer says the documents do not contain (all of) what was asked.
language_ok: true if the answer is written in the language of the question.
reason: one or two sentences."""

VERDICT = {
    "type": "object",
    "properties": {
        "verdict": {"type": "string", "enum": ["correct", "partial", "incorrect"]},
        "refused": {"type": "boolean"},
        "language_ok": {"type": "boolean"},
        "reason": {"type": "string"},
    },
    "required": ["verdict", "refused", "language_ok", "reason"],
    "additionalProperties": False,
}

POINTS = {"correct": 1.0, "partial": 0.5, "incorrect": 0.0}
SYSTEMS = ["dancho", "claude", "chatgpt", "grok"]
TITLES = {
    "dancho": "Dancho (production)",
    "claude": "Claude Opus 5.5 (API, corpus in context)",
    "chatgpt": "ChatGPT Projects",
    "grok": "Grok Projects",
}


def judge(client, q, answer):
    text = (
        f"<question>\n{q['question']}\n</question>\n\n<gold_answer>\n{q['gold']}\n</gold_answer>\n\n"
        f"<answer>\n{answer or '[no answer]'}\n</answer>"
    )
    with client.messages.stream(
        model=MODEL,
        max_tokens=16000,
        system=RUBRIC,
        messages=[{"role": "user", "content": text}],
        output_config={"effort": "high", "format": {"type": "json_schema", "schema": VERDICT}},
    ) as stream:
        message = stream.get_final_message()
    if message.stop_reason == "refusal":
        raise RuntimeError("the judge declined")
    return json.loads(next(b.text for b in message.content if b.type == "text"))


def pdf_page(entry):
    """Hand-run answers may record printed page numbers; convert those for the book."""
    page = entry.get("page")
    if page is not None and entry.get("kind") == "printed" and entry.get("doc") == "calc1":
        return page + 8
    return page


def citation(q, cited):
    pages = set(q.get("pages", []))
    on_doc = [pdf_page(c) for c in cited if c.get("doc") == q["doc"] and pdf_page(c)]
    with_page = [c for c in cited if pdf_page(c)]
    hit = any(p in pages for p in on_doc)
    # A page labelled as a PDF page that is really the printed number (8 lower in the book).
    printed = q["doc"] == "calc1" and any(p + 8 in pages for p in on_doc)
    near = [p for p in on_doc if any(abs(p - g) <= 1 for g in pages)]
    precision = len(near) / len(with_page) if with_page else None
    return hit, hit or printed, precision


def score_set(client, path):
    verdict_path = path.rsplit(".", 1)[0] + ".verdicts.jsonl"
    verdicts = {v["id"]: v for v in read_jsonl(verdict_path)} if os.path.exists(verdict_path) else {}
    answers = {r["id"]: r for r in read_jsonl(path)}
    rows = []
    with open(verdict_path, "a", encoding="utf-8") as vout:
        for q in questions():
            a = answers.get(q["id"])
            if a is None or not (a.get("answer") or "").strip():
                continue
            v = verdicts.get(q["id"])
            if v is None or v.get("answer_chars") != len(a["answer"]):
                v = dict(judge(client, q, a["answer"]), id=q["id"], answer_chars=len(a["answer"]))
                vout.write(json.dumps(v, ensure_ascii=False) + "\n")
                vout.flush()
            hit, lenient, precision = citation(q, a.get("cited") or [])
            row = {
                "id": q["id"],
                "category": q["category"],
                "lang": q["lang"],
                "verdict": v["verdict"],
                "points": POINTS[v["verdict"]],
                "refused": v["refused"],
                "language_ok": v["language_ok"],
                "reason": v["reason"],
                "seconds": a.get("seconds"),
                "first_text_seconds": a.get("first_text_seconds"),
                "chars": len(a["answer"]),
                "words": len(a["answer"].split()),
                "cited": len(a.get("cited") or []),
                "cite_hit": hit if q["category"] not in ("unanswerable", "long") else None,
                "cite_hit_lenient": lenient if q["category"] not in ("unanswerable", "long") else None,
                "cite_precision": precision if q["category"] not in ("unanswerable", "long") else None,
            }
            if q["category"] == "long":
                found = {s for s in q["sections"] if re.search(rf"(?<![\d.]){re.escape(s)}(?![\d])", a["answer"])}
                row["sections_covered"] = f"{len(found)}/{len(q['sections'])}"
            rows.append(row)
    return rows


def mean(xs):
    xs = [x for x in xs if x is not None]
    return sum(xs) / len(xs) if xs else None


def pct(x):
    return "" if x is None else f"{100 * x:.0f}%"


def secs(xs):
    xs = sorted(x for x in xs if x is not None)
    if not xs:
        return ""
    p90 = xs[min(len(xs) - 1, int(round(0.9 * (len(xs) - 1))))]
    return f"{statistics.median(xs):.0f} / {p90:.0f}"


def report(results, n_questions):
    cats = ["exact", "paraphrase", "cross_language", "synthesis", "figure", "bg_source", "long", "unanswerable"]
    systems = [s for s in SYSTEMS]
    head = "| | " + " | ".join(TITLES[s] for s in systems) + " |\n|---|" + "---|" * len(systems) + "\n"

    def line(label, fn):
        return f"| {label} | " + " | ".join(fn(results[s]) if results.get(s) else "awaiting owner" if s in ("chatgpt", "grok") else "" for s in systems) + " |\n"

    answerable = lambda rows: [r for r in rows if r["category"] not in ("unanswerable", "long")]
    out = ["## Overall\n\n", head]
    out.append(line("Questions answered", lambda rows: f"{len(rows)}/{n_questions}"))
    out.append(line("Correctness (correct = 1, partial = 0.5)", lambda rows: pct(mean(r["points"] for r in rows))))
    out.append(line("Fully correct", lambda rows: f"{sum(r['verdict'] == 'correct' for r in rows)}"))
    out.append(line("Citation hit (a cited page is a gold page)", lambda rows: pct(mean(r["cite_hit"] for r in answerable(rows)))))
    out.append(line("Citation hit, also counting printed page numbers", lambda rows: pct(mean(r["cite_hit_lenient"] for r in answerable(rows)))))
    out.append(line("Citation precision (cited pages within 1 of gold)", lambda rows: pct(mean(r["cite_precision"] for r in answerable(rows)))))
    out.append(line("Answers with no page citation", lambda rows: f"{sum(r['cited'] == 0 for r in answerable(rows))}/{len(answerable(rows))}"))
    out.append(line("Refused unanswerables", lambda rows: f"{sum(r['refused'] for r in rows if r['category'] == 'unanswerable')}/{sum(r['category'] == 'unanswerable' for r in rows)}"))
    out.append(line("False refusals on answerables", lambda rows: f"{sum(r['refused'] for r in rows if r['category'] != 'unanswerable')}"))
    out.append(line("Answer in the question's language", lambda rows: pct(mean(float(r["language_ok"]) for r in rows))))
    out.append(line("Latency, median / p90 (s)", lambda rows: secs(r["seconds"] for r in rows)))
    out.append(line("Time to first text, median (s)", lambda rows: secs(r["first_text_seconds"] for r in rows).split(" / ")[0]))
    long_row = lambda rows: next((r for r in rows if r["category"] == "long"), None)
    out.append(line("Study guide: words", lambda rows: str(long_row(rows)["words"]) if long_row(rows) else ""))
    out.append(line("Study guide: sections named", lambda rows: long_row(rows)["sections_covered"] if long_row(rows) else ""))
    out.append(line("Study guide: verdict", lambda rows: long_row(rows)["verdict"] if long_row(rows) else ""))

    out += ["\n## Correctness by category\n\n", head]
    for c in cats:
        out.append(line(c, lambda rows, c=c: (lambda rs: f"{pct(mean(r['points'] for r in rs))} ({len(rs)})" if rs else "")([r for r in rows if r["category"] == c])))
    out += ["\n## Citation hit by category\n\n", head]
    for c in cats[:6]:
        out.append(line(c, lambda rows, c=c: pct(mean(r["cite_hit"] for r in rows if r["category"] == c))))

    out += ["\n## Per question\n\n| id | category | " + " | ".join(TITLES[s] for s in systems if results.get(s)) + " |\n|---|---|" + "---|" * sum(1 for s in systems if results.get(s)) + "\n"]
    for q in questions():
        cells = []
        for s in systems:
            if not results.get(s):
                continue
            r = next((r for r in results[s] if r["id"] == q["id"]), None)
            if r is None:
                cells.append("")
                continue
            cite = "" if r["cite_hit"] is None else (" cite ok" if r["cite_hit"] else " cite miss")
            cells.append(f"{r['verdict']}{cite}, {r['seconds']:.0f}s" if r["seconds"] else f"{r['verdict']}{cite}")
        out.append(f"| {q['id']} | {q['category']} | " + " | ".join(cells) + " |\n")
    return "".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("answers", nargs="+", help="answer sets (JSON lines); the system is read from each line")
    parser.add_argument("--report", help="write the markdown tables here")
    args = parser.parse_args()

    import anthropic

    client = anthropic.Anthropic(max_retries=4)
    results = {}
    for path in args.answers:
        first = read_jsonl(path)[0]
        rows = score_set(client, path)
        results[first["system"]] = rows
        with open(path.rsplit(".", 1)[0] + ".scored.jsonl", "w", encoding="utf-8") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
    table = report(results, len(questions()))
    print(table)
    if args.report:
        with open(args.report, "w", encoding="utf-8") as f:
            f.write(table)


if __name__ == "__main__":
    main()

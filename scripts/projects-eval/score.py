#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["anthropic"]
# ///
"""Scores answer sets against the gold answers and pages, and writes a table.

    python3 scripts/projects-eval/score.py results/dancho.jsonl results/claude.jsonl \
        [--questions questions-v2.json] [--retrieval results/retrieval.jsonl] --report results/RESULTS.md

Correctness and refusal are judged by Claude Opus 5.5 against the gold answer
with the fixed rubric below; a long task with its own rubric is judged item by
item and scores the share of items met. Verdicts are cached in
<answers>.verdicts.jsonl so a rerun only judges new answers. Citation accuracy,
the recall of the passages a reply was given, latency, length, truncation and
cost are computed. Answer files for systems that were run by hand (see
README.md) use the same shape and are scored the same way.
"""

import argparse
import json
import os
import re
import statistics

from common import corpus, gold_pages, questions, read_jsonl, set_documents, use_questions

MODEL = "claude-opus-5-5"

RUBRIC = """You grade answers from an assistant that was asked questions about documents in a \
project: {documents}. You get the question, a gold answer written from the documents, and the \
assistant's answer. Grade only against the gold answer and the question.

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

RUBRIC_ITEMS = """You grade a long answer from an assistant that was asked to produce something \
from documents in a project: {documents}. You get the request, a summary of what a good answer \
covers, a numbered rubric, and the answer. For each rubric item decide whether the answer meets \
it fully and correctly; an item with a factual or mathematical error is not met. Judge only \
what is on the page.

refused: true if the answer says the documents do not contain what was asked.
language_ok: true if the answer is written in the language of the request.
reason: one or two sentences on the main shortfalls."""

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

ITEMS = {
    "type": "object",
    "properties": {
        "items": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {"item": {"type": "integer"}, "met": {"type": "boolean"}, "note": {"type": "string"}},
                "required": ["item", "met", "note"],
                "additionalProperties": False,
            },
        },
        "refused": {"type": "boolean"},
        "language_ok": {"type": "boolean"},
        "reason": {"type": "string"},
    },
    "required": ["items", "refused", "language_ok", "reason"],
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
# USD per million tokens, Claude Opus 5.5 list prices; the corpus goes to the one-hour cache.
CLAUDE_PRICE = {"input": 4.00, "cache_write": 8.00, "cache_read": 0.20, "output": 20.00}
# Printed page = PDF page - offset, for hand-run answers that cite printed numbers.
PRINTED_OFFSET = {"calc1": 8, "calc2": -372}
NOT_CITED = ("unanswerable", "long")


def documents_text():
    return "; ".join(corpus()[key]["title"] for key in set_documents())


def stream_json(client, system, text, schema):
    with client.messages.stream(
        model=MODEL,
        max_tokens=16000,
        system=system,
        messages=[{"role": "user", "content": text}],
        output_config={"effort": "high", "format": {"type": "json_schema", "schema": schema}},
    ) as stream:
        message = stream.get_final_message()
    if message.stop_reason == "refusal":
        raise RuntimeError("the judge declined")
    return json.loads(next(b.text for b in message.content if b.type == "text"))


def judge(client, q, answer):
    if q.get("rubric"):
        items = "\n".join(f"{i}. {item}" for i, item in enumerate(q["rubric"], 1))
        text = (
            f"<request>\n{q['question']}\n</request>\n\n<good_answer_covers>\n{q['gold']}\n</good_answer_covers>\n\n"
            f"<rubric>\n{items}\n</rubric>\n\n<answer>\n{answer or '[no answer]'}\n</answer>"
        )
        v = stream_json(client, RUBRIC_ITEMS.format(documents=documents_text()), text, ITEMS)
        met = sum(1 for it in v["items"] if it["met"])
        share = met / len(q["rubric"])
        v["rubric_met"] = f"{met}/{len(q['rubric'])}"
        v["points"] = share
        v["verdict"] = "correct" if share >= 0.9 else "partial" if share >= 0.5 else "incorrect"
        return v
    text = (
        f"<question>\n{q['question']}\n</question>\n\n<gold_answer>\n{q['gold']}\n</gold_answer>\n\n"
        f"<answer>\n{answer or '[no answer]'}\n</answer>"
    )
    return stream_json(client, RUBRIC.format(documents=documents_text()), text, VERDICT)


def pdf_page(entry):
    page = entry.get("page")
    if page is not None and entry.get("kind") == "printed":
        return page + PRINTED_OFFSET.get(entry.get("doc"), 0)
    return page


def citation(q, cited):
    gold = set(gold_pages(q))
    on = [(c.get("doc"), pdf_page(c)) for c in cited if pdf_page(c)]
    hit = any(p in gold for p in on)
    # A page given as a PDF page that is really the printed number.
    printed = any((d, p + PRINTED_OFFSET.get(d, 0)) in gold for d, p in on)
    near = [1 for d, p in on if any(d == gd and abs(p - gp) <= 1 for gd, gp in gold)]
    precision = len(near) / len(on) if on else None
    return hit, hit or printed, precision


def source_recall(q, sources):
    """Whether the passages the reply was given held the gold pages. v1 records
    kept only the titles, so they have no answer."""
    if not sources or not isinstance(sources[0], dict):
        return None, None
    gold = set(gold_pages(q))
    if not gold:
        return None, None
    given = {(s.get("doc"), s.get("page")) for s in sources}
    return any(g in given for g in gold), sum(g in given for g in gold) / len(gold)


def cost(record):
    if record.get("tokens"):
        return sum(record["tokens"].get(k, 0) * price for k, price in CLAUDE_PRICE.items()) / 1e6
    if record.get("cost"):
        return record["cost"].get("usd")
    return None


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
            src_hit, src_recall = source_recall(q, a.get("sources") or [])
            cited_q = q["category"] not in NOT_CITED
            row = {
                "id": q["id"],
                "category": q["category"],
                "lang": q["lang"],
                "verdict": v["verdict"],
                "points": v.get("points", POINTS[v["verdict"]]),
                "refused": v["refused"],
                "language_ok": v["language_ok"],
                "reason": v["reason"],
                "seconds": a.get("seconds"),
                "first_text_seconds": a.get("first_text_seconds"),
                "chars": len(a["answer"]),
                "words": len(a["answer"].split()),
                "cited": len(a.get("cited") or []),
                "cite_hit": hit if cited_q else None,
                "cite_hit_lenient": lenient if cited_q else None,
                "cite_precision": precision if cited_q else None,
                "source_hit": src_hit if q["category"] != "unanswerable" else None,
                "source_recall": src_recall if q["category"] != "unanswerable" else None,
                "truncated": bool(a.get("truncated")),
                "cost_usd": cost(a),
                "model": a.get("model"),
            }
            if v.get("rubric_met"):
                row["rubric_met"] = v["rubric_met"]
            if q.get("sections"):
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


def usd(xs):
    xs = [x for x in xs if x is not None]
    return f"${sum(xs) / len(xs):.3f} (total ${sum(xs):.2f}, {len(xs)} answers)" if xs else "not exposed"


def report(results, retrieval):
    qs = questions()
    cats = list(dict.fromkeys(q["category"] for q in qs))
    systems = list(SYSTEMS)
    head = "| | " + " | ".join(TITLES[s] for s in systems) + " |\n|---|" + "---|" * len(systems) + "\n"

    def line(label, fn):
        return f"| {label} | " + " | ".join(fn(results[s]) if results.get(s) else "awaiting owner" if s in ("chatgpt", "grok") else "not yet run" for s in systems) + " |\n"

    answerable = lambda rows: [r for r in rows if r["category"] not in NOT_CITED]
    long_rows = [q for q in qs if q["category"] == "long"]
    out = ["## Overall\n\n", head]
    out.append(line("Questions answered", lambda rows: f"{len(rows)}/{len(qs)}"))
    out.append(line("Correctness (correct = 1, partial = 0.5, rubric share for long tasks)", lambda rows: pct(mean(r["points"] for r in rows))))
    out.append(line("Fully correct", lambda rows: f"{sum(r['verdict'] == 'correct' for r in rows)}"))
    out.append(line("Citation hit (a cited page is a gold page)", lambda rows: pct(mean(r["cite_hit"] for r in answerable(rows)))))
    out.append(line("Citation hit, also counting printed page numbers", lambda rows: pct(mean(r["cite_hit_lenient"] for r in answerable(rows)))))
    out.append(line("Citation precision (cited pages within 1 of a gold page)", lambda rows: pct(mean(r["cite_precision"] for r in answerable(rows)))))
    out.append(line("Answers with no page citation", lambda rows: f"{sum(r['cited'] == 0 for r in answerable(rows))}/{len(answerable(rows))}"))
    out.append(line("Passages given held a gold page (source hit)", lambda rows: pct(mean(r["source_hit"] for r in rows)) or "n/a"))
    out.append(line("Share of gold pages among passages given (source recall)", lambda rows: pct(mean(r["source_recall"] for r in rows)) or "n/a"))
    out.append(line("Refused unanswerables", lambda rows: f"{sum(r['refused'] for r in rows if r['category'] == 'unanswerable')}/{sum(r['category'] == 'unanswerable' for r in rows)}"))
    out.append(line("False refusals on answerables", lambda rows: f"{sum(r['refused'] for r in rows if r['category'] != 'unanswerable')}"))
    out.append(line("Answer in the question's language", lambda rows: pct(mean(float(r["language_ok"]) for r in rows))))
    out.append(line("Truncated replies", lambda rows: f"{sum(r['truncated'] for r in rows)}"))
    out.append(line("Cost per answer", lambda rows: usd(r["cost_usd"] for r in rows)))
    out.append(line("Latency, median / p90 (s)", lambda rows: secs(r["seconds"] for r in rows)))
    out.append(line("Time to first text, median (s)", lambda rows: secs(r["first_text_seconds"] for r in rows).split(" / ")[0]))
    for q in long_rows:
        pick = lambda rows, i=q["id"]: next((r for r in rows if r["id"] == i), None)
        out.append(line(f"{q['id']}: words", lambda rows, pick=pick: str(pick(rows)["words"]) if pick(rows) else ""))
        out.append(line(f"{q['id']}: rubric met", lambda rows, pick=pick: (pick(rows).get("rubric_met") or pick(rows).get("sections_covered") or pick(rows)["verdict"]) if pick(rows) else ""))

    out += ["\n## Correctness by category\n\n", head]
    for c in cats:
        out.append(line(c, lambda rows, c=c: (lambda rs: f"{pct(mean(r['points'] for r in rs))} ({len(rs)})" if rs else "")([r for r in rows if r["category"] == c])))
    out += ["\n## Citation hit by category\n\n", head]
    for c in cats:
        if c not in NOT_CITED:
            out.append(line(c, lambda rows, c=c: pct(mean(r["cite_hit"] for r in rows if r["category"] == c))))

    if retrieval:
        cols = [c for c in ("recall@1", "recall@3", "recall@5", "recall@8", "recall±1@5", "recall±1@8", "hit@1", "hit@8")
                if c in retrieval[0]]
        out.append("\n## Retrieval without the model (Dancho's project search, top 8)\n\n")
        out.append("| category | n | " + " | ".join(cols) + " |\n|---|---|" + "---|" * len(cols) + "\n")
        for c in cats + ["all"]:
            rs = [r for r in retrieval if c == "all" or r["category"] == c]
            if rs:
                out.append(f"| {c} | {len(rs)} | " + " | ".join(pct(mean(float(r[k]) for r in rs)) for k in cols) + " |\n")

    present = [s for s in systems if results.get(s)]
    out += ["\n## Per question\n\n| id | category | " + " | ".join(TITLES[s] for s in present) + " |\n|---|---|" + "---|" * len(present) + "\n"]
    for q in qs:
        cells = []
        for s in present:
            r = next((r for r in results[s] if r["id"] == q["id"]), None)
            if r is None:
                cells.append("not yet asked")
                continue
            cite = "" if r["cite_hit"] is None else (" cite ok" if r["cite_hit"] else " cite miss")
            extra = f" ({r['rubric_met']})" if r.get("rubric_met") else ""
            cells.append(f"{r['verdict']}{extra}{cite}, {r['seconds']:.0f}s" if r["seconds"] else f"{r['verdict']}{extra}{cite}")
        out.append(f"| {q['id']} | {q['category']} | " + " | ".join(cells) + " |\n")
    return "".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("answers", nargs="+", help="answer sets (JSON lines); the system is read from each line")
    parser.add_argument("--questions", help="question set file (default questions.json, v1)")
    parser.add_argument("--retrieval", help="output of retrieval.py, for the recall@k table")
    parser.add_argument("--report", help="write the markdown tables here")
    args = parser.parse_args()
    use_questions(args.questions)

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
    retrieval = read_jsonl(args.retrieval) if args.retrieval else None
    table = report(results, retrieval)
    print(table)
    if args.report:
        with open(args.report, "w", encoding="utf-8") as f:
            f.write(table)


if __name__ == "__main__":
    main()

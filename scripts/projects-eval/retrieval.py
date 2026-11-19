#!/usr/bin/env python3
"""Measures Dancho's retrieval on its own, without the model: each question's
`queries` go to the project's search (the endpoint behind the search box, which
runs the same hybrid search and rerank as the model's search tool and returns
its top 8 passages), and recall@k is computed against the gold pages. It spends
no messages, so it can run any time and on every change.

    python3 scripts/projects-eval/retrieval.py --project <id> --credentials qa-account.txt \
        --questions questions-v2.json --out scripts/projects-eval/results/<date>-retrieval.jsonl

A question with several queries (one per hop) pools their top k. `hit@k` is
whether any gold page is among them, `recall@k` the share of the question's
gold pages that are, matching PDF pages of the right document exactly.
`recall±1@k` also counts a passage that starts on the page before, since a
passage is labelled with its first page and may run onto the next.
"""

import argparse
import json
import sys
import time
from collections import defaultdict

from common import Dancho, corpus, credentials, gold_pages, questions, set_documents, use_questions

KS = (1, 3, 5, 8)


def measure(hits_per_query, gold):
    row = {}
    for k in KS:
        found = {(h["doc"], h["page"]) for hits in hits_per_query for h in hits[:k]}
        row[f"hit@{k}"] = any(g in found for g in gold)
        row[f"recall@{k}"] = sum(g in found for g in gold) / len(gold)
        # A passage is labelled with the page it starts on and may run onto the next.
        near = lambda g: any(d == g[0] and p is not None and 0 <= g[1] - p <= 1 for d, p in found)
        row[f"recall±1@{k}"] = sum(near(g) for g in gold) / len(gold)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--api", default="https://api.dancho.online")
    parser.add_argument("--origin", default="https://dancho.online")
    parser.add_argument("--credentials", help='file holding "username password"')
    parser.add_argument("--dev", action="store_true", help="the server runs with DANCHO_WEB_DEV_AUTH=1: no sign-in")
    parser.add_argument("--project", required=True)
    parser.add_argument("--questions", help="question set file (default questions.json, v1)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--show", type=int, default=0, metavar="K",
                        help="print each query's top K passages, gold ones starred, to compare rankings")
    args = parser.parse_args()
    use_questions(args.questions)

    client = Dancho(args.api, args.origin)
    if not args.dev:
        client.login(*credentials(args.credentials))
    _, project = client.call("GET", f"/api/projects/{args.project}")
    docs = corpus()
    by_name = {docs[key]["file"]: key for key in set_documents()}
    docs_by_file = {f["id"]: by_name.get(f["name"]) for f in project.get("files", [])}

    rows = []
    for q in questions():
        gold = sorted(set(gold_pages(q)))
        if not gold or not q.get("queries"):
            continue
        hits_per_query = []
        for query in q["queries"]:
            started = time.monotonic()
            found = client.search(args.project, query)
            took = time.monotonic() - started
            hits = [{"doc": docs_by_file.get(f["file_id"]), "page": f.get("page")} for f in found]
            hits_per_query.append(hits)
            if args.show:
                print(f"{q['id']} [{took:.1f} s] {query}", file=sys.stderr)
                for n, (h, f) in enumerate(zip(hits, found[: args.show]), 1):
                    star = "*" if (h["doc"], h["page"]) in gold else " "
                    print(f"  {star}{n} {h['doc']}:{h['page']}  {f.get('snippet', '')[:90]}", file=sys.stderr)
        row = {"id": q["id"], "category": q["category"], "gold": [list(g) for g in gold],
               "queries": q["queries"], "hits": hits_per_query, **measure(hits_per_query, gold)}
        rows.append(row)
        print(f"{q['id']}: hit@8 {row['hit@8']}, recall@8 {row['recall@8']:.2f}", file=sys.stderr, flush=True)

    with open(args.out, "w", encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")
    for k in KS:
        print(f"recall@{k} {sum(r[f'recall@{k}'] for r in rows) / len(rows):.0%}  "
              f"recall±1@{k} {sum(r[f'recall±1@{k}'] for r in rows) / len(rows):.0%}  "
              f"hit@{k} {sum(r[f'hit@{k}'] for r in rows) / len(rows):.0%}")
    by_category = defaultdict(list)
    for r in rows:
        by_category[r["category"]].append(r)
    for category, group in sorted(by_category.items()):
        mean = lambda key: sum(r[key] for r in group) / len(group)
        print(f"  {category:14} n={len(group):2}  recall@1 {mean('recall@1'):.0%}  recall@8 {mean('recall@8'):.0%}")


if __name__ == "__main__":
    main()

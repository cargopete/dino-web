#!/usr/bin/env python3
"""Asks every benchmark question in a fresh chat of a project that holds the
corpus (see setup_project.py) and records the replies, their cited pages and
their latency. A rerun skips questions already in the output file.

    python3 scripts/projects-eval/run_dancho.py --project <id> --credentials qa-account.txt \
        --out scripts/projects-eval/results/dancho.jsonl

Each question costs the account one message of its daily allowance.
"""

import argparse
import json
import os
import re
import sys

from common import Dancho, corpus, credentials, questions, read_jsonl

LINK = re.compile(r"/api/(?:projects/[0-9a-f-]{36}/)?files/([0-9a-f-]{36})[^\s)\]]*?(?:#page=(\d+))?(?=[\s)\]]|$)")


def cited_pages(content, docs_by_file):
    cited = []
    for file_id, page in LINK.findall(content or ""):
        entry = {"doc": docs_by_file.get(file_id), "page": int(page) if page else None}
        if entry not in cited:
            cited.append(entry)
    return cited


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--api", default="https://api.dancho.online")
    parser.add_argument("--origin", default="https://dancho.online")
    parser.add_argument("--credentials", help='file holding "username password"')
    parser.add_argument("--project", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--only", help="comma-separated question ids")
    args = parser.parse_args()

    client = Dancho(args.api, args.origin)
    client.login(*credentials(args.credentials))
    status, project = client.call("GET", f"/api/projects/{args.project}")
    if status != 200:
        raise SystemExit(f"reading the project failed: HTTP {status}")
    by_name = {doc["file"]: key for key, doc in corpus().items()}
    docs_by_file = {f["id"]: by_name.get(f["name"]) for f in project.get("files", [])}
    missing = set(by_name.values()) - set(docs_by_file.values())
    if missing:
        raise SystemExit(f"the project lacks corpus documents: {sorted(missing)}")
    settings = {k: project.get(k) for k in ("mode", "web_search", "strict_grounding", "default_model")}

    done = {r["id"] for r in read_jsonl(args.out)} if os.path.exists(args.out) else set()
    only = set(args.only.split(",")) if args.only else None
    usage = (client.me() or {}).get("usage") or {}
    todo = [q for q in questions() if q["id"] not in done and (only is None or q["id"] in only)]
    left = usage.get("limit", 0) - usage.get("used", 0)
    if left < len(todo):
        print(f"warning: {len(todo)} questions to ask, {left} messages left today", file=sys.stderr)

    with open(args.out, "a", encoding="utf-8") as out:
        for q in todo:
            result = client.ask(args.project, q["question"])
            reply = result["reply"]
            content = reply.get("content") or ""
            record = {
                "id": q["id"],
                "system": "dancho",
                "question": q["question"],
                "answer": content,
                "cited": cited_pages(content, docs_by_file),
                "sources": [s.get("title") for s in reply.get("sources") or []],
                "files": [f.get("name") for f in reply.get("files") or []],
                "model": reply.get("model"),
                "seconds": result["seconds"],
                "first_text_seconds": result["first_text_seconds"],
                "events": result["events"],
                "error": result["error"],
                "chat": result["chat"],
                "project_settings": settings,
            }
            out.write(json.dumps(record, ensure_ascii=False) + "\n")
            out.flush()
            print(f"{q['id']}: {len(content)} chars, {result['seconds']}s, "
                  f"{len(record['cited'])} citations{', ERROR ' + result['error'] if result['error'] else ''}", flush=True)


if __name__ == "__main__":
    main()

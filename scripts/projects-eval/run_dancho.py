#!/usr/bin/env python3
"""Asks every benchmark question in a fresh chat of a project that holds the
corpus (see setup_project.py) and records the replies, their cited pages, the
passages they were given, the searches the model ran, and their latency. A
rerun skips questions already in the output file.

    python3 scripts/projects-eval/run_dancho.py --project <id> --credentials qa-account.txt \
        --questions questions-v2.json --out scripts/projects-eval/results/dancho.jsonl

Each question costs the account one message of its daily allowance. The run
stops before a question when none are left, so the same command resumes it the
next day; --max limits a batch further.
"""

import argparse
import json
import os
import re
import sys

from common import Dancho, corpus, credentials, questions, read_jsonl, set_documents, use_questions

LINK = re.compile(r"/api/(?:projects/[0-9a-f-]{36}/)?files/([0-9a-f-]{36})[^\s)\]]*?(?:#page=(\d+))?(?=[\s)\]]|$)")
SOURCE = re.compile(r"/files/([0-9a-f-]{36})(?:#page=(\d+)|/text\?page=(\d+))?")


def cited_pages(content, docs_by_file):
    cited = []
    for file_id, page in LINK.findall(content or ""):
        entry = {"doc": docs_by_file.get(file_id), "page": int(page) if page else None}
        if entry not in cited:
            cited.append(entry)
    return cited


def source_pages(sources, docs_by_file):
    """The passages the reply was given, as (doc, PDF page) in the order shown."""
    out = []
    for s in sources:
        m = SOURCE.search(s.get("url") or "")
        if not m:
            continue
        page = m.group(2) or m.group(3)
        out.append({"doc": docs_by_file.get(m.group(1)), "page": int(page) if page else None,
                    "title": s.get("title"), "read": bool(s.get("read"))})
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--api", default="https://api.dancho.online")
    parser.add_argument("--origin", default="https://dancho.online")
    parser.add_argument("--credentials", help='file holding "username password"')
    parser.add_argument("--project", required=True)
    parser.add_argument("--questions", help="question set file (default questions.json, v1)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--only", help="comma-separated question ids")
    parser.add_argument("--max", type=int, help="ask at most this many questions now")
    parser.add_argument("--keep", type=int, default=0, help="leave this many messages of today's allowance unspent")
    args = parser.parse_args()
    use_questions(args.questions)

    client = Dancho(args.api, args.origin)
    client.login(*credentials(args.credentials))
    status, project = client.call("GET", f"/api/projects/{args.project}")
    if status != 200:
        raise SystemExit(f"reading the project failed: HTTP {status}")
    docs = corpus()
    by_name = {docs[key]["file"]: key for key in set_documents()}
    docs_by_file = {f["id"]: by_name.get(f["name"]) for f in project.get("files", [])}
    missing = set(by_name.values()) - set(docs_by_file.values())
    if missing:
        raise SystemExit(f"the project lacks corpus documents: {sorted(missing)}")
    settings = {k: project.get(k) for k in ("mode", "web_search", "strict_grounding", "default_model")}

    done = {r["id"] for r in read_jsonl(args.out)} if os.path.exists(args.out) else set()
    only = set(args.only.split(",")) if args.only else None
    todo = [q for q in questions() if q["id"] not in done and (only is None or q["id"] in only)]
    if args.max is not None:
        todo = todo[: args.max]
    print(f"{len(done)} answered, {len(todo)} to ask", file=sys.stderr)

    with open(args.out, "a", encoding="utf-8") as out:
        for q in todo:
            usage = (client.me() or {}).get("usage") or {}
            left = usage.get("limit", 0) - usage.get("used", 0)
            if left <= args.keep:
                print(f"stopping: {left} messages left today; rerun the same command to resume", file=sys.stderr)
                break
            result = client.ask(args.project, q["question"])
            reply = result["reply"]
            content = reply.get("content") or ""
            if result["error"] and ("daily_limit" in result["error"] or "allowance" in result["error"]) and not content:
                print(f"{q['id']}: allowance spent, not recorded: {result['error']}", file=sys.stderr)
                break
            record = {
                "id": q["id"],
                "system": "dancho",
                "question": q["question"],
                "answer": content,
                "cited": cited_pages(content, docs_by_file),
                "sources": source_pages(reply.get("sources") or [], docs_by_file),
                "tools": result["tools"],
                "files": [f.get("name") for f in reply.get("files") or []],
                "model": reply.get("model"),
                "truncated": bool(reply.get("truncated")),
                "cost": reply.get("cost"),
                "seconds": result["seconds"],
                "first_text_seconds": result["first_text_seconds"],
                "events": result["events"],
                "error": result["error"],
                "chat": result["chat"],
                "project_settings": settings,
            }
            out.write(json.dumps(record, ensure_ascii=False) + "\n")
            out.flush()
            print(f"{q['id']}: {len(content)} chars, {result['seconds']}s, {len(record['cited'])} citations, "
                  f"{len(record['sources'])} sources{', ERROR ' + result['error'] if result['error'] else ''}", flush=True)


if __name__ == "__main__":
    main()

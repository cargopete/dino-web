#!/usr/bin/env python3
"""The Bulgarian labeller (#356): serves index.html and keeps labels.json beside it.

python3 scripts/bg-eval/serve.py, then http://127.0.0.1:8797
"""

import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPLIES = HERE / "replies.jsonl"
LABELS = HERE / "labels.json"
OPUS = HERE / "opus.json"
SAMPLE = int(os.environ.get("SAMPLE", "20"))
PORT = int(os.environ.get("PORT", "8797"))


# Weighted to the models that answer people now; a marked and a clean reply in turn,
# so the check sees both what Opus flagged and what it let through.
QUOTAS = {"kimi-k3.1-pro": 12, "claude-sonnet-5.5": 5, "qwen3.7-plus": 3}


def pick(replies, opus):
    chosen = []
    for model, quota in QUOTAS.items():
        mine = [r["id"] for r in replies if r["model"] == model and r["id"] in opus]
        marked = [i for i in mine if opus[i]["marks"]]
        clean = [i for i in mine if not opus[i]["marks"]]
        while len([c for c in chosen if c in mine]) < quota and (marked or clean):
            for queue in (marked, clean):
                if queue and len([c for c in chosen if c in mine]) < quota:
                    chosen.append(queue.pop(0))
    return chosen


def labels():
    return json.loads(LABELS.read_text()) if LABELS.exists() else {}


class Handler(BaseHTTPRequestHandler):
    def send(self, status, body, kind="application/json"):
        data = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("content-type", f"{kind}; charset=utf-8")
        self.send_header("cache-control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/":
            return self.send(200, (HERE / "index.html").read_bytes(), "text/html")
        if self.path == "/data":
            replies = [json.loads(line) for line in REPLIES.read_text().splitlines() if line.strip()]
            opus = json.loads(OPUS.read_text()) if OPUS.exists() else None
            sample = pick(replies, opus) if opus else []
            return self.send(200, {"replies": replies, "labels": labels(), "opus": opus, "sample": sample})
        self.send(404, {"error": "not found"})

    def do_POST(self):
        if self.path != "/label":
            return self.send(404, {"error": "not found"})
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        all_ = labels()
        all_[body["id"]] = {"status": body["status"], "marks": body["marks"], "note": body.get("note", "")}
        # Written aside and renamed, so a crash mid-write cannot lose the earlier labels.
        tmp = LABELS.with_suffix(".tmp")
        tmp.write_text(json.dumps(all_, ensure_ascii=False, indent=1))
        tmp.replace(LABELS)
        self.send(200, {"saved": len(all_)})

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    if not REPLIES.exists():
        sys.exit(f"no {REPLIES.name}; run dump.py first")
    print(f"http://127.0.0.1:{PORT}")
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

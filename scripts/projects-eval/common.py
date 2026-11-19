"""Shared helpers for the Projects benchmark: paths, the question set, the corpus
cache, and a small client for the public API (login, upload, ask)."""

import hashlib
import http.cookiejar
import json
import os
import re
import time
import urllib.error
import urllib.parse
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
RESULTS = os.path.join(HERE, "results")
CACHE = os.environ.get("PROJECTS_EVAL_CACHE", os.path.join(HERE, ".corpus"))


def load_json(name):
    with open(os.path.join(HERE, name), encoding="utf-8") as f:
        return json.load(f)


QUESTIONS = os.environ.get("PROJECTS_EVAL_QUESTIONS", "questions.json")


def use_questions(name):
    """Selects the question set the other helpers read (questions.json is v1)."""
    global QUESTIONS
    QUESTIONS = name or QUESTIONS


def question_set():
    return load_json(QUESTIONS)


def questions():
    return question_set()["questions"]


def set_documents():
    """The corpus documents a question set is about; v1 predates the field."""
    return question_set().get("documents", ["calc1", "bg"])


def gold_pages(q):
    """(doc, page) pairs. v1 questions name one `doc` and list bare page numbers."""
    return [(p["doc"], p["page"]) if isinstance(p, dict) else (q["doc"], p) for p in q.get("pages", [])]


def question_docs(q):
    docs = {d for d, _ in gold_pages(q)}
    if q.get("doc"):
        docs.add(q["doc"])
    return docs or set(set_documents())


def corpus():
    return {doc["key"]: doc for doc in load_json("corpus.json")["documents"]}


def corpus_path(key):
    doc = corpus()[key]
    if doc.get("path"):
        return os.path.join(HERE, doc["path"])
    return os.path.join(CACHE, doc["file"])


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def read_jsonl(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def flat(text):
    return re.sub(r"\s+", " ", text).strip()


def credentials(path=None):
    """The account comes from DANCHO_EVAL_USER/DANCHO_EVAL_PASSWORD or a file
    holding "username password". It is never printed or written anywhere."""
    if os.environ.get("DANCHO_EVAL_USER"):
        return os.environ["DANCHO_EVAL_USER"], os.environ["DANCHO_EVAL_PASSWORD"]
    if not path:
        raise SystemExit("set DANCHO_EVAL_USER and DANCHO_EVAL_PASSWORD, or pass --credentials FILE")
    with open(path, encoding="utf-8") as f:
        user, password = f.read().split()[:2]
    return user, password


class Dancho:
    def __init__(self, api, origin):
        self.api = api.rstrip("/")
        self.headers = {"origin": origin}
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def call(self, method, path, body=None, headers=None, raw=None, timeout=300):
        data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
        h = dict(self.headers, **(headers or {}))
        if body is not None:
            h["content-type"] = "application/json"
        req = urllib.request.Request(self.api + path, data=data, method=method, headers=h)
        try:
            with self.opener.open(req, timeout=timeout) as r:
                return r.status, json.loads(r.read() or b"null")
        except urllib.error.HTTPError as e:
            b = e.read()
            return e.code, (json.loads(b) if b[:1] in (b"{", b"[") else {"raw": b.decode(errors="replace")[:300]})

    def login(self, user, password):
        status, body = self.call("POST", "/api/auth/login", {"username": user, "password": password})
        if not 200 <= status < 300:
            raise SystemExit(f"login failed: HTTP {status}")
        return body

    def me(self):
        return self.call("GET", "/api/me")[1]

    def upload_to_project(self, project, path):
        """Chunked upload as web/src/lib/upload.ts does it, then adds the file."""
        size, offset, uid, chunk, ref = os.path.getsize(path), 0, None, 8 * 1024 * 1024, None
        with open(path, "rb") as f:
            while offset < size:
                f.seek(offset)
                piece = f.read(chunk)
                h = {
                    "content-type": "application/octet-stream",
                    "x-filename": urllib.parse.quote(os.path.basename(path)),
                    "x-for": "project",
                    "x-upload-total": str(size),
                    "x-upload-offset": str(offset),
                }
                if uid:
                    h["x-upload-id"] = uid
                status, res = self.call("POST", "/api/uploads", headers=h, raw=piece)
                if status == 409 and res.get("code") == "offset":
                    offset = res["offset"]
                    continue
                if not 200 <= status < 300:
                    raise RuntimeError(f"upload failed: HTTP {status} {res}")
                uid, offset = res["id"], res.get("offset", offset + len(piece))
                if res.get("complete") is not False and res.get("url"):
                    ref = res["id"]
                    break
        status, added = self.call("POST", f"/api/projects/{project}/files", {"file": ref})
        if not 200 <= status < 300:
            raise RuntimeError(f"adding the file failed: HTTP {status} {added}")
        return added

    def search(self, project, query):
        """The project's own search over its files, as the search box runs it:
        the same retrieval the model's search tool uses, top 8, no model and
        no message allowance spent."""
        status, found = self.call("GET", f"/api/projects/{project}/search?q={urllib.parse.quote(query)}")
        if status != 200:
            raise RuntimeError(f"search failed: HTTP {status} {found}")
        return found.get("files") or []

    def ask(self, project, question):
        """Asks in a fresh chat of the project. Returns the stored reply, the
        event counts, and the seconds to the first text and to the end."""
        status, chat = self.call("POST", f"/api/chats?project={project}", {})
        if not 200 <= status < 300:
            raise RuntimeError(f"creating a chat failed: HTTP {status} {chat}")
        req = urllib.request.Request(
            f"{self.api}/api/chats/{chat['id']}/messages",
            method="POST",
            data=json.dumps({"content": question}).encode(),
            headers=dict(self.headers, **{"content-type": "application/json", "accept": "text/event-stream"}),
        )
        events, first_text, error, tools = {}, None, None, []
        start = time.monotonic()
        try:
            with self.opener.open(req, timeout=1800) as r:
                name = None
                for raw in r:
                    line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
                    if line.startswith("event:"):
                        name = line[6:].strip()
                        events[name] = events.get(name, 0) + 1
                        if name == "text" and first_text is None:
                            first_text = time.monotonic() - start
                    elif line.startswith("data:") and name == "error":
                        error = line[5:].strip()[:500]
                    elif line.startswith("data:") and name == "tool":
                        try:
                            call = json.loads(line[5:])
                            tools.append({"name": call.get("name"), "input": call.get("input")})
                        except ValueError:
                            pass
        except urllib.error.HTTPError as e:
            error = f"HTTP {e.code}: {e.read().decode(errors='replace')[:300]}"
        total = time.monotonic() - start
        _, stored = self.call("GET", f"/api/chats/{chat['id']}")
        messages = (stored or {}).get("messages") or []
        reply = messages[-1] if messages and messages[-1].get("role") == "assistant" else {}
        return {
            "chat": chat["id"],
            "reply": reply,
            "events": events,
            "tools": tools,
            "seconds": round(total, 2),
            "first_text_seconds": round(first_text, 2) if first_text is not None else None,
            "error": error,
        }

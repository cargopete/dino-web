#!/usr/bin/env python3
"""Replays the questions of exported chats against a locally running dancho
server and records each reply, how long it took and which tools it used.

    python3 scripts/replay/replay.py chats.jsonl --out kimi.jsonl --model kimi-k3.1-pro
    python3 scripts/replay/replay.py chats.jsonl --stored --out stored.jsonl

`--stored` sends nothing: it writes the replies already in the export in the
same shape, so they can be judged against a replay. See README.md.
"""

import argparse
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

LOCAL_HOSTS = {"127.0.0.1", "localhost", "::1"}


def read_chats(path):
    with open(path, encoding="utf-8") as f:
        text = f.read().strip()
    if text.startswith("["):
        return json.loads(text)
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def is_bulgarian(text):
    return any("Ѐ" <= c <= "ӿ" for c in text)


def tool_from_trace(tool):
    return {
        "name": tool.get("name"),
        "input": tool.get("input"),
        "ok": tool.get("ok"),
        "summary": tool.get("summary"),
    }


def stored_turns(chat):
    """The export's own question and reply pairs, in order. A photo or file sent
    with no words is left out, since a replay cannot send the attachment."""
    turns = []
    messages = chat.get("messages", [])
    for i, message in enumerate(messages):
        if message.get("role") != "user" or not message.get("content", "").strip():
            continue
        reply = messages[i + 1] if i + 1 < len(messages) else None
        if reply is not None and reply.get("role") != "assistant":
            reply = None
        trace = (reply or {}).get("trace") or message.get("trace") or {}
        turns.append(
            {
                "question": message.get("content", ""),
                "attachments": bool(message.get("images") or message.get("files")),
                "answer": (reply or {}).get("content", ""),
                "model": (reply or {}).get("model") or trace.get("model"),
                "sources": (reply or {}).get("sources", []),
                "seconds": trace["duration_ms"] / 1000 if trace.get("duration_ms") else None,
                "tools": [tool_from_trace(t) for t in trace.get("tools", [])],
                "error": trace.get("error"),
            }
        )
    return turns


def request(server, method, path, body=None, timeout=60):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(
        server + path,
        data=data,
        method=method,
        headers={"content-type": "application/json"},
    )
    return urllib.request.urlopen(req, timeout=timeout)


def events(response):
    """Server-sent events as (name, data) pairs."""
    name, data = None, []
    for raw in response:
        line = raw.decode("utf-8").rstrip("\r\n")
        if not line:
            if name and data:
                yield name, json.loads("\n".join(data))
            name, data = None, []
        elif line.startswith("event:"):
            name = line[6:].strip()
        elif line.startswith("data:"):
            data.append(line[5:].strip())
    if name and data:
        yield name, json.loads("\n".join(data))


def ask(server, chat_id, content, lang, model, timeout):
    body = {"content": content, "lang": lang}
    if model:
        body["model"] = model
    started = time.monotonic()
    tools, order, answer, sources, used, error = {}, [], "", [], None, None
    try:
        with request(server, "POST", f"/api/chats/{chat_id}/messages", body, timeout) as response:
            for name, data in events(response):
                if name == "tool":
                    tools[data["id"]] = {"name": data["name"], "input": data["input"]}
                    order.append(data["id"])
                elif name == "tool_done" and data["id"] in tools:
                    tools[data["id"]].update(ok=data["ok"], summary=data["summary"])
                elif name == "sources":
                    sources.extend(data["sources"])
                elif name == "error":
                    error = data.get("message")
                elif name == "done":
                    answer = data.get("content", "")
                    used = data.get("model")
                    sources = data.get("sources") or sources
    except (urllib.error.URLError, TimeoutError, OSError) as e:
        error = f"request failed: {e}"
    return {
        "question": content,
        "answer": answer,
        "model": used,
        "sources": sources,
        "seconds": round(time.monotonic() - started, 1),
        "tools": [tools[i] for i in order],
        "error": error,
    }


def replay_chat(server, chat, args):
    with request(server, "POST", "/api/chats", {}) as response:
        chat_id = json.load(response)["id"]
    turns = []
    for turn in stored_turns(chat):
        question = turn["question"]
        lang = args.lang or ("bg" if is_bulgarian(question) else "en")
        replayed = ask(server, chat_id, question, lang, args.model, args.timeout)
        replayed["attachments"] = turn["attachments"]
        turns.append(replayed)
        print(
            f"  {replayed['seconds']:>6.1f} s  {len(replayed['tools']):>2} tools  "
            f"{(replayed['error'] or '')[:60]}",
            file=sys.stderr,
        )
    return chat_id, turns


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("chats", help="exported chats: JSON lines, or one JSON array")
    parser.add_argument("--out", required=True, help="where to write the answer set (JSON lines)")
    parser.add_argument("--server", default="http://127.0.0.1:8787", help="a local dancho server")
    parser.add_argument("--model", help="model key to ask, e.g. kimi-k3.1-pro; the server's default if unset")
    parser.add_argument("--lang", choices=["en", "bg"], help="interface language; guessed per question if unset")
    parser.add_argument("--timeout", type=float, default=600, help="seconds to wait for one reply")
    parser.add_argument("--stored", action="store_true", help="write the export's own replies; send nothing")
    args = parser.parse_args()

    host = urllib.parse.urlparse(args.server).hostname
    if not args.stored and host not in LOCAL_HOSTS:
        sys.exit(f"{args.server} is not this machine; the replay only talks to a local server")

    chats = read_chats(args.chats)
    with open(args.out, "w", encoding="utf-8") as out:
        for n, chat in enumerate(chats, 1):
            print(f"[{n}/{len(chats)}] {chat.get('title', '')[:60]}", file=sys.stderr)
            record = {"chat": chat["id"], "title": chat.get("title", "")}
            if chat.get("check"):
                record["check"] = chat["check"]
            if args.stored:
                record["turns"] = stored_turns(chat)
            else:
                record["replayed_as"], record["turns"] = replay_chat(args.server, chat, args)
            out.write(json.dumps(record, ensure_ascii=False) + "\n")
            out.flush()


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Prints stored chats for reading, each question with what its reply did:
model, seconds, ending, trace notes and every tool call.

Run it where the database is. It opens the file read-only, and it is written
to be piped over ssh, since the server's machine has no sqlite3 command:

    ssh thinkpad python3 - --since 2026-11-12 < scripts/review/dump.py > chats.txt
    ssh thinkpad python3 - --flagged < scripts/review/dump.py

`--flagged` keeps only the chats holding a reply the daily report would count:
stopped, failed, over a minute, asked twice, with unchecked figures, slow to
start, or marked misheard.
Ghost chats are never stored, so they are never here. See README.md.
"""

import argparse
import json
import os
import sqlite3
import sys

SLOW_MS = 60_000
SLOW_START_MS = 10_000
REPEAT_CHARS = 20
UNCHECKED = "figures in the file that nothing read holds"
MISHEARD = "call: misheard"


def flags(trace, question, earlier):
    found = []
    if trace.get("ending") in ("stopped", "failed"):
        found.append(trace["ending"])
    elif (trace.get("duration_ms") or 0) > SLOW_MS:
        found.append("slow")
    if len(question) >= REPEAT_CHARS and question in earlier:
        found.append("asked twice")
    if any(str(note).startswith(UNCHECKED) for note in trace.get("notes") or []):
        found.append("unchecked figures")
    if MISHEARD in (trace.get("notes") or []):
        found.append("misheard")
    if any(("mic revived" in str(n) or "heard nothing" in str(n)) for n in trace.get("notes") or []):
        found.append("deaf mic")
    if any(ms > SLOW_START_MS for ms in trace.get("starts_ms") or []):
        found.append("slow to start")
    return found


def shorten(text, limit):
    if limit <= 0 or len(text) <= limit:
        return text
    return f"{text[: limit * 3 // 4]} ...[{len(text)} characters]... {text[-limit // 4 :]}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--db", default="~/dancho-web/data/dancho-web.sqlite")
    parser.add_argument("--since", default="", help="only messages from this UTC date or time on")
    parser.add_argument("--user", help="only this username's chats")
    parser.add_argument("--flagged", action="store_true", help="only chats with a reply worth a look")
    parser.add_argument("--reply-chars", type=int, default=1400, help="cut replies to this length; 0 keeps them whole")
    args = parser.parse_args()

    path = os.path.expanduser(args.db)
    if not os.path.exists(path):
        sys.exit(f"no database at {path}")
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row

    traces = {row["user_message_id"]: json.loads(row["trace"]) for row in db.execute("SELECT user_message_id, trace FROM traces")}
    attached = {}
    for row in db.execute(
        "SELECT mi.message_id, f.kind, f.media_type FROM message_images mi JOIN files f ON f.id = mi.file_id ORDER BY mi.position"
    ):
        attached.setdefault(row["message_id"], []).append(f"{row['kind']} {row['media_type']}")
    thumbs = {row["message_id"]: (row["rating"], row["comment"]) for row in db.execute("SELECT * FROM feedback")}

    out = sys.stdout
    chats = db.execute(
        "SELECT c.id, c.title, c.created_at, c.project_id, coalesce(u.username, u.name) AS user "
        "FROM chats c JOIN users u ON u.id = c.user_id "
        "WHERE (? = '' OR EXISTS(SELECT 1 FROM messages m WHERE m.chat_id = c.id AND m.created_at >= ?)) "
        "AND (? IS NULL OR u.username = ?) ORDER BY c.created_at",
        (args.since, args.since, args.user, args.user),
    ).fetchall()
    for chat in chats:
        lines, earlier, flagged = [], set(), False
        for m in db.execute("SELECT * FROM messages WHERE chat_id = ? ORDER BY seq", (chat["id"],)):
            if m["created_at"] < args.since:
                # Unprinted, but a later question may be this one sent again.
                if m["role"] == "user":
                    earlier.add(m["content"])
                continue
            files = f"  <{', '.join(attached[m['id']])}>" if m["id"] in attached else ""
            if m["role"] == "user":
                lines.append(f"\n[asked {m['created_at'][:16]}] {m['content']}{files}")
                trace = traces.get(m["id"])
                if trace:
                    found = flags(trace, m["content"], earlier)
                    flagged = flagged or bool(found)
                    usage = trace.get("usage") or {}
                    cost = (trace.get("cost") or {}).get("usd")
                    lines.append(
                        f"  ~ {trace.get('model')} {(trace.get('duration_ms') or 0) / 1000:.0f}s {trace.get('ending')}"
                        f" in={usage.get('input_tokens')} out={usage.get('output_tokens')}"
                        + (f" ${cost:.3f}" if cost is not None else "")
                        + (f" {trace.get('version')}" if trace.get("version") else "")
                        + (f"  FLAGGED: {', '.join(found)}" if found else "")
                    )
                    if trace.get("error"):
                        lines.append(f"    error: {trace['error']}")
                    for note in trace.get("notes") or []:
                        lines.append(f"    note: {shorten(str(note), 300)}")
                    for tool in trace.get("tools") or []:
                        asked = json.dumps(tool.get("input"), ensure_ascii=False)
                        lines.append(
                            f"    {tool.get('name')}({shorten(asked, 160)}){'' if tool.get('ok') else ' FAILED'}"
                            f" -> {shorten(str(tool.get('summary')), 80)} {tool.get('duration_ms')}ms"
                        )
                earlier.add(m["content"])
            else:
                sources = len(json.loads(m["sources"] or "[]"))
                thumb = f" thumb={thumbs[m['id']]}" if m["id"] in thumbs else ""
                lines.append(
                    f"[{m['model']} sources={sources} chips={m['suggestions']}{thumb}] "
                    f"{shorten(m['content'], args.reply_chars)}{files}"
                )
        if args.flagged and not flagged:
            continue
        project = f" project={chat['project_id']}" if chat["project_id"] else ""
        out.write(f"\n##### {chat['user']}: {chat['title']!r} from {chat['created_at'][:16]}{project}")
        out.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Prints production's Bulgarian replies as JSON lines, for the labeller (#356).

Run on the ThinkPad: ssh thinkpad python3 - < scripts/bg-eval/dump.py > scripts/bg-eval/replies.jsonl
"""

import json
import random
import re
import sqlite3
from collections import defaultdict

DB = "/home/pepe/dancho-web/data/dancho-web.sqlite"
# Benchmark accounts, whose replies are project-search answers rather than real use.
SKIP_USERS = ("qa-projects", "dancho-projects-test")
CYRILLIC = re.compile("[Ѐ-ӿ]")
LATIN = re.compile("[A-Za-z]")

db = sqlite3.connect(DB)
by_model = defaultdict(list)
rows = db.execute(
    "SELECT m.id, m.model, m.content, m.created_at, u.username FROM messages m "
    "JOIN chats c ON c.id = m.chat_id JOIN users u ON u.id = c.user_id "
    "WHERE m.role = 'assistant' AND coalesce(m.model, '') != 'chorus' ORDER BY m.seq"
)
for id_, model, content, at, user in rows:
    if user and user.startswith(SKIP_USERS):
        continue
    cyrillic, latin = len(CYRILLIC.findall(content)), len(LATIN.findall(content))
    if cyrillic > 200 and cyrillic > 2 * latin:
        by_model[model or "unknown"].append({"id": id_, "model": model or "unknown", "at": at, "content": content})

# Shuffled within each model, then taken in turn, so any first stretch covers every model.
rng = random.Random(356)
for replies in by_model.values():
    rng.shuffle(replies)
queues = sorted(by_model.values(), key=len)
while any(queues):
    for queue in queues:
        if queue:
            print(json.dumps(queue.pop(), ensure_ascii=False))

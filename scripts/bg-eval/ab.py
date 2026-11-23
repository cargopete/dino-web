#!/usr/bin/env python3
"""Puts the same real questions to Kimi under two Bulgarian reply rules and has Opus count
the errors in each answer (#356). Questions come from replies whose errors gave the new rule
its examples only when --all is passed; by default those are held out.

python3 ab.py runs/lang-old.rs runs/lang-new.rs [count]
"""

import json
import os
import re
import sqlite3
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from check import ask as ask_claude, place

HERE = Path(__file__).resolve().parent
DB = "/home/pepe/dancho-web/data/dancho-web.sqlite"
PROMPT = (HERE / "prompt.txt").read_text()
# Words from the replies whose errors became the new rule's examples.
EXAMPLES = ["връв", " вар", "мебел", "издава ги", "ги отцеди", "средно ран", "тъмно син", "плет", "веер",
            "саденц", "пълномощия", "прясън"]


def rule(path):
    source = Path(path).read_text()
    body = source[source.index("Self::Bg => {"):]
    body = body[body.index('"') + 1:]
    body = body[:re.search(r'(?<!\\)"\s*\n\s*}', body).start()]
    return re.sub(r"\\\n\s*", "", body).replace('\\"', '"')


def kimi(system, question):
    body = json.dumps({"model": "kimi-k3.1-pro", "max_tokens": 6000, "messages": [
        {"role": "system", "content": system}, {"role": "user", "content": question}]}).encode()
    request = urllib.request.Request("https://api.moonshot.ai/v1/chat/completions", body, {
        "authorization": f"Bearer {os.environ['MOONSHOT_API_KEY']}", "content-type": "application/json"})
    for attempt in range(4):
        try:
            with urllib.request.urlopen(request, timeout=600) as response:
                return json.loads(response.read())["choices"][0]["message"]["content"]
        except Exception as error:
            if attempt == 3:
                return f"ERROR {error}"
            time.sleep(10 * (attempt + 1))


def main():
    old, new = rule(sys.argv[1]), rule(sys.argv[2])
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 40
    gold = json.loads((HERE / "gold.json").read_text())
    replies = {r["id"]: r for r in map(json.loads, (HERE / "replies.jsonl").read_text().splitlines())}
    db = sqlite3.connect(DB)
    questions = []
    for id_, reply in replies.items():
        if reply["model"] != "kimi-k3.1-pro" or any(word in reply["content"] for word in EXAMPLES):
            continue
        row = db.execute(
            "SELECT q.content FROM messages a JOIN messages q ON q.chat_id = a.chat_id AND q.seq < a.seq "
            "AND q.role = 'user' WHERE a.id = ? ORDER BY q.seq DESC LIMIT 1", (id_,)).fetchone()
        if row and 4 <= len(row[0].split()) <= 300:
            questions.append(row[0])
    questions = questions[:count]
    system = "You are Данчо, a helpful assistant for people in Bulgaria. You cannot search the web in this conversation.\n\n"
    with ThreadPoolExecutor(8) as pool:
        answers = {name: list(pool.map(lambda q: kimi(system + text, q), questions)) for name, text in (("old", old), ("new", new))}
        def judged(answer):
            if answer.startswith("ERROR"):
                return None
            out = ask_claude("claude-opus-5-5", answer)
            text = "".join(p.get("text", "") for p in out.get("content", []))
            try:
                marks = json.loads(text[text.find("["):text.rfind("]") + 1])
            except json.JSONDecodeError:
                return None
            return [m for m in marks if place(answer, m)]
        scores = {name: list(pool.map(judged, a)) for name, a in answers.items()}
    (HERE / "runs" / "ab.json").write_text(json.dumps({"questions": questions, "answers": answers, "marks": scores}, ensure_ascii=False, indent=1))
    for name in ("old", "new"):
        pairs = [(a, m) for a, m in zip(answers[name], scores[name]) if m is not None]
        words = sum(len(a.split()) for a, _ in pairs)
        marks = sum(len(m) for _, m in pairs)
        print(f"{name}: {len(pairs)} answers, {sum(bool(m) for _, m in pairs)} with an error, "
              f"{marks} errors, {1000 * marks / max(words, 1):.1f} per 1000 words")


if __name__ == "__main__":
    main()

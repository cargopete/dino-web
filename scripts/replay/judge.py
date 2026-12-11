#!/usr/bin/env python3
# /// script
# requires-python = ">=3.9"
# dependencies = ["anthropic"]
# ///
"""Compares two answer sets from replay.py blind, question by question, with
Claude Opus 5.5 as the judge. Which set is shown as A is random per question,
from a fixed seed, so a rerun shows the same order.

    python3 scripts/replay/judge.py stored.jsonl kimi.jsonl --out verdicts.jsonl

Needs ANTHROPIC_API_KEY (or an `ant auth login` profile). See README.md.
"""

import argparse
import hashlib
import json
import random
import sys
from collections import Counter, defaultdict

import anthropic

MODEL = "claude-opus-5-5"

SYSTEM = """You judge two replies from Dancho, a family assistant used by ordinary people in \
Bulgaria and abroad, mostly on phones, in Bulgarian or English. Each reply may have searched \
the web; its numbered sources are listed in full, and citations like [3](url) point into them.

Judge as the person who asked would: is it correct, does it answer what was asked with the \
figures they would want, is the language natural and correct (for Bulgarian: no Russian or \
English words where Bulgarian has its own, no garbled phrases; seen in production: Russian \
word order such as "е ли безопасен" for "безопасен ли е", Russian forms such as "прясън" for \
"пресен" or "мрачни петна" for "тъмни петна", clipped words such as "изразител" for \
"изразителен", and words mixing Latin and Cyrillic such as "Данail"), are claims backed by the \
listed sources where they should be, and is it a sensible length for a phone. A reply that \
asks for details instead of trying a reasonable default is worse than one that tries and asks \
after. Do not reward length for its own sake. You do not know which model wrote which reply, \
and the order is random."""

SCORE = {
    "type": "object",
    "properties": {
        "correctness": {"type": "integer"},
        "completeness": {"type": "integer"},
        "language": {"type": "integer"},
        "sourcing": {"type": "integer"},
        "overall": {"type": "integer"},
    },
    "required": ["correctness", "completeness", "language", "sourcing", "overall"],
    "additionalProperties": False,
}

VERDICT = {
    "type": "object",
    "properties": {
        "a": SCORE,
        "b": SCORE,
        "winner": {"type": "string", "enum": ["A", "B", "tie"]},
        "reason": {"type": "string"},
    },
    "required": ["a", "b", "winner", "reason"],
    "additionalProperties": False,
}


def read_set(path):
    with open(path, encoding="utf-8") as f:
        return {r["chat"]: r for r in (json.loads(line) for line in f if line.strip())}


def render_reply(label, turn):
    lines = [f"<reply {label}>"]
    if turn.get("error"):
        lines.append(f"[The reply ended with an error: {turn['error']}]")
    lines.append(turn.get("answer") or "[no text]")
    tools = turn.get("tools") or []
    if tools:
        lines.append("\nTools used:")
        for t in tools:
            lines.append(f"- {t.get('name')} {json.dumps(t.get('input'), ensure_ascii=False)}: {t.get('summary', '')}")
    sources = turn.get("sources") or []
    if sources:
        lines.append("\nSources, numbered as the reply cites them:")
        for n, s in enumerate(sources, 1):
            lines.append(f"[{n}] {s.get('title', '')} {s.get('url', '')}\n    {s.get('snippet', '')}")
    lines.append(f"</reply {label}>")
    return "\n".join(lines)


def prompt(earlier, question, a, b, check=None):
    parts = []
    if earlier:
        parts.append("Earlier questions in this chat, for context:")
        parts.extend(f"- {q}" for q in earlier)
        parts.append("")
    if check:
        parts.append(f"A check this chat must pass; a reply that fails it is wrong, whatever else it does well:\n{check}\n")
    parts.append(f"The question:\n{question}\n")
    parts.append(render_reply("A", a))
    parts.append("")
    parts.append(render_reply("B", b))
    parts.append(
        "\nScore each reply from 1 to 10 on correctness, completeness, language, sourcing "
        "and overall, pick the winner or a tie, and give the reason in two or three sentences."
    )
    return "\n".join(parts)


def judge(client, text):
    with client.messages.stream(
        model=MODEL,
        max_tokens=16000,
        system=SYSTEM,
        messages=[{"role": "user", "content": text}],
        output_config={"effort": "high", "format": {"type": "json_schema", "schema": VERDICT}},
    ) as stream:
        message = stream.get_final_message()
    if message.stop_reason == "refusal":
        raise RuntimeError("the judge declined")
    body = next(b.text for b in message.content if b.type == "text")
    return json.loads(body), message.usage


def a_first(seed, chat, index):
    key = hashlib.sha256(f"{seed}:{chat}:{index}".encode()).digest()
    return random.Random(key).random() < 0.5


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("first", help="answer set (JSON lines from replay.py)")
    parser.add_argument("second", help="answer set to compare with it")
    parser.add_argument("--out", required=True, help="where to write one verdict per question")
    parser.add_argument("--seed", default="dancho", help="fixes which set is shown as A")
    parser.add_argument("--limit", type=int, help="judge at most this many questions")
    args = parser.parse_args()

    names = (args.first, args.second)
    first, second = read_set(args.first), read_set(args.second)
    client = anthropic.Anthropic()
    tally, scores, by_model = Counter(), defaultdict(list), defaultdict(Counter)
    tokens = Counter()
    judged = 0
    with open(args.out, "w", encoding="utf-8") as out:
        for chat, left in first.items():
            right = second.get(chat)
            if right is None:
                continue
            earlier = []
            for index, (x, y) in enumerate(zip(left["turns"], right["turns"])):
                if x["question"] != y["question"]:
                    print(f"{chat} turn {index}: the questions differ; stopping this chat", file=sys.stderr)
                    break
                if args.limit is not None and judged >= args.limit:
                    break
                swap = not a_first(args.seed, chat, index)
                a, b = (y, x) if swap else (x, y)
                try:
                    verdict, usage = judge(client, prompt(earlier, x["question"], a, b, left.get("check")))
                except (anthropic.APIError, RuntimeError) as e:
                    print(f"{chat} turn {index}: {e}", file=sys.stderr)
                    earlier.append(x["question"])
                    continue
                tokens["input"] += usage.input_tokens
                tokens["output"] += usage.output_tokens
                shown = {"A": names[1] if swap else names[0], "B": names[0] if swap else names[1]}
                winner = shown.get(verdict["winner"], "tie")
                score_of = {shown["A"]: verdict["a"], shown["B"]: verdict["b"]}
                for name in names:
                    scores[name].append(score_of[name]["overall"])
                tally[winner] += 1
                by_model[x.get("model") or "?"][winner] += 1
                out.write(
                    json.dumps(
                        {
                            "chat": chat,
                            "turn": index,
                            "question": x["question"],
                            "a": shown["A"],
                            "b": shown["B"],
                            "winner": winner,
                            "scores": score_of,
                            "reason": verdict["reason"],
                            "models": {names[0]: x.get("model"), names[1]: y.get("model")},
                        },
                        ensure_ascii=False,
                    )
                    + "\n"
                )
                out.flush()
                judged += 1
                earlier.append(x["question"])
                print(f"{chat} turn {index}: {winner}", file=sys.stderr)

    print(f"\n{judged} questions judged")
    for name in names:
        mean = sum(scores[name]) / len(scores[name]) if scores[name] else 0
        print(f"  {name}: {tally[name]} wins, mean overall {mean:.1f}")
    print(f"  ties: {tally['tie']}")
    print(f"  by the model that wrote {names[0]}'s reply:")
    for model, counts in sorted(by_model.items()):
        print(f"    {model}: " + ", ".join(f"{k} {v}" for k, v in counts.items()))
    print(f"  judge tokens: {tokens['input']} in, {tokens['output']} out")


if __name__ == "__main__":
    main()

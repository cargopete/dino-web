# Replay and judge

Measures a model or prompt change against real chats: `replay.py` asks a local
dancho server every question of a set of chats, in order and in a fresh chat
each, and records the replies; `judge.py` has Claude Opus 5.5 compare two such
sets blind, one question at a time.

Neither script holds or fetches chats. You give them an export, and they talk
only to the server on this machine and, for judging, to Anthropic.

## Privacy

Replaying sends every question in the export to whichever model providers the
local server uses (Moonshot, Alibaba, Anthropic), with live searches through
Serper. Judging sends each question, both replies and their sources to
Anthropic. Only use chats whose owners have consented to both: the consent
notice must name those providers (#19). Keep exports and answer sets out of the
repository, and delete them when the comparison is done.

## Export the chats

Signed in as an admin, use "Export all (JSONL)" in the admin view, which downloads
`/api/admin/export`: one JSON object per chat, per line. Pick the chats to
replay by removing lines. The scripts read this shape, or a JSON array of it:

```json
{
  "id": "chat id",
  "title": "Weather in Sofia",
  "messages": [
    { "role": "user", "content": "Времето в София?" },
    {
      "role": "assistant",
      "content": "Слънчево, 18 °C [1](https://...)",
      "model": "qwen3.7-plus",
      "sources": [{ "title": "...", "url": "https://...", "snippet": "..." }],
      "trace": { "duration_ms": 12000, "tools": [{ "name": "web_search", "input": {}, "ok": true, "summary": "..." }], "error": null }
    }
  ]
}
```

Only `id`, `messages[].role` and `messages[].content` are required for a
replay; the rest is used when the stored replies are judged. A question with
only a photo or a file is skipped, since its attachment cannot be sent again;
one with words and an attachment is sent as words alone, marked
`attachments: true`.

Optionally a chat has a `check` string: a requirement the judge is told every
reply of that chat must meet. `replay.py` copies it into the answer set.
`cases/` holds invented chats of this kind, for faults seen in production;
replay one with `replay.py scripts/replay/cases/<file>.jsonl` like any export,
and only after checking the cost above. Exports and answer sets stay
ignored by git; only `cases/*.jsonl` is tracked, so never put a real chat there.
`replay.py <case> --stored --out <file>` parses a case without calling any model.

## Replay

Run a server locally with dev auth and a scratch database, so no account or
history is touched, and with the keys for the models you want to compare:

```sh
DANCHO_WEB_DEV_AUTH=1 DANCHO_WEB_DB=/tmp/replay.sqlite DANCHO_WEB_DAILY_LIMIT=10000 cargo run
python3 scripts/replay/replay.py chats.jsonl --model kimi-k3.1-pro --out kimi.jsonl
python3 scripts/replay/replay.py chats.jsonl --stored --out stored.jsonl
```

Normal is Kimi when `MOONSHOT_API_KEY` is set and Qwen otherwise, and only the
offered levels can be asked for, so to replay Qwen run the server without the
Moonshot key. A model that fails falls back as in production; the answer set
records which model wrote each reply.

`--stored` sends nothing; it writes the replies already in the export in the
same shape. The language is guessed per question from its script unless
`--lang` is given. The server refuses a second question in a chat while one is
being answered, so chats are replayed one after another. Each answer set line
is `{ chat, title, turns: [{ question, answer, model, sources, seconds, tools,
error }] }`.

## Judge

```sh
pip install anthropic        # or: uv run scripts/replay/judge.py ...
python3 scripts/replay/judge.py stored.jsonl kimi.jsonl --out verdicts.jsonl
```

Questions are paired by chat and position, and a chat stops at the first
question that differs. Which set is shown as A is random per question, fixed by
`--seed`. The judge sees the earlier questions of the chat, both replies, the
tools each used, and every source each cited. It scores correctness,
completeness, language, sourcing and overall from 1 to 10 and picks a winner.
`verdicts.jsonl` has one line per question; the totals are printed at the end.

## Cost

The replay costs what the same replies cost in production, for the model
asked, plus one Serper search per search call. Judging uses Opus 5.5 at high
effort ($4 per million input tokens, $20 per million output): a question with
two searched replies is about 10,000 tokens in and 2,000 to 4,000 out, so
roughly 5 to 10 cents, or two to four dollars for 35 questions. The script
prints the tokens it used. `--limit` judges only the first few questions, for
a check before a full run.

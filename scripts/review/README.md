# Review

`dump.py` prints the stored chats so a person can read them: every question,
the reply, and what the reply did to get there. Nobody presses the thumbs, so
reading is how faults are found.

```sh
ssh thinkpad python3 - --since 2026-11-12 < scripts/review/dump.py > chats.txt
ssh thinkpad python3 - --flagged < scripts/review/dump.py
```

It reads the database where it lives and writes to standard output only. The
ThinkPad has no `sqlite3` command, and a script quoted inline through ssh loses
its quotes, so pipe the file as above. `--user`, `--reply-chars` and `--db` are
described by `--help`.

`--flagged` keeps the chats with a reply the morning report lists under "Worth
a look": stopped, failed, over a minute, slow to start, a question sent twice word for word,
or a made file with percentages nothing read holds. The thresholds here mirror
`report.rs`; change them together.

## Privacy

The consent notice says the operator reviews conversations, and that is the
whole basis for this. Ghost chats are never stored and never appear. Keep the
output out of the repository and delete it when the review is done.

## What has been worth doing

- Read the questions before the replies: a question sent twice, or a short
  "not that much, surely", says more than the reply does.
- For a made document, check every figure against the `web_fetch` outputs in
  the trace of the same reply.
- A chat led by photos cannot be replayed (`scripts/replay` skips them); judge
  it as stored.

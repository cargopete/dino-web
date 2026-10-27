# RFC-0005: compare two models

Builds on RFC-0001 to RFC-0004. Same conventions.

## Request

`POST /api/compare` with `{ content, models: [a, b], lang?, images?, files? }`.
Two different offered models. Photos follow RFC-0003 (both models must see);
documents follow RFC-0004. Counts as two messages against the daily allowance
(429 `daily_limit` if fewer than two are left; nothing is spent then).

It creates a new chat titled from the question and answers with both models at
once. Neither answer sees earlier history: a comparison is a fresh question.

## Stream

`text/event-stream`, the RFC-0001 events, with two differences:

- `user` and `title` come once, as before.
- Every other event carries `lane: 0 | 1` in its data, for `models[0]` and
  `models[1]`: `text`, `reasoning`, `tool`, `tool_done`, `sources`, `image`,
  `file`, `memory`, `done`, `error`. Each lane ends with its own `done` (or
  `error`).
- A final `compared` event with `{ chat_id }` closes the stream.

The chat is then an ordinary chat: `GET /api/chats/{id}` shows the question
and the two answers, each with its `model`, in the order they finished (which
may differ from lane order; the model, not the position, says which is which). A follow-up message
in it continues with whichever model is picked, without the comparison's history.

Errors before the stream: 400 `same_model`, `unknown_model`,
`model_cannot_see`; the usual 403 `consent_required`.

# RFC-0002: consent, full traces, feedback and the admin view

## Summary

Every conversation is kept in full so the operator can see whether dancho
behaves, and how to improve it. People are told so, and accept or decline,
before they can chat. They can delete their account and everything in it.

## What is kept

- The displayed messages, as before.
- For every reply, a **trace**: model, timings, token usage, the reasoning
  text, every tool call with its full input and full output, and how the reply
  ended (`finished`, `stopped`, `failed` with the error). Kept separately from
  the model's saved history, which is elided to fit the window; the trace never is.
- **Feedback**: a thumbs up or down per assistant message, with an optional comment.
- **Account**: username, password hash, created, last seen, consent and when.

Retention: until the account is deleted.

## Consent

`consent_version` is `"2026-10-27"`. `GET /api/me` gains
`consent: "accepted" | "declined" | null` and `admin: boolean`.

Until consent is `accepted`, `POST /api/chats/{id}/messages` answers 403 with
code `consent_required`. Declining is recorded; the person can accept later or
delete the account.

### Notice text

English:

> **Your conversations are kept.** dancho stores your account and every
> conversation in full, including the searches it runs and the pages it reads,
> and any feedback you give. The operator reviews conversations to check that
> dancho behaves correctly and to improve it. To answer you, your messages are
> sent to Alibaba Cloud (Singapore), and search queries to Serper and Google.
> Your data is kept until you delete your account, which you can do at any time
> from the menu; that removes everything.

Bulgarian:

> **Разговорите ти се пазят.** dancho съхранява профила ти и всеки разговор
> изцяло, включително търсенията, които прави, и страниците, които чете, както и
> оценките, които даваш. Операторът преглежда разговорите, за да провери дали
> dancho работи правилно и да го подобрява. За да ти отговори, съобщенията ти се
> изпращат до Alibaba Cloud (Сингапур), а търсенията до Serper и Google.
> Данните ти се пазят, докато не изтриеш профила си, което можеш да направиш по
> всяко време от менюто; това премахва всичко.

Buttons: Accept / Decline (Приемам / Отказвам). After a decline: a short line
that dancho cannot be used without it, with Accept and Delete account.
If `NEXT_PUBLIC_CONTACT_EMAIL` is set, the notice ends with "Contact: <email>"
("Контакт: <email>").

## HTTP API additions

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/api/consent` | `{ accept: boolean }` | `Me` |
| DELETE | `/api/me` | | 204, session cookie cleared, everything deleted |
| POST | `/api/messages/{id}/feedback` | `{ rating: 1 \| -1, comment?: string }` | `{ rating, comment }` |

Feedback: own assistant messages only; posting again replaces it. `Message`
gains `feedback: { rating, comment } | null`.

### Admin

Admins are usernames listed in `DANCHO_WEB_ADMINS`. Everything below is 403
(`code: "forbidden"`) for anyone else.

| Method | Path | Response |
|---|---|---|
| GET | `/api/admin/users` | `[AdminUser]`, most recently seen first |
| GET | `/api/admin/users/{id}/chats` | `[{ id, title, created_at, updated_at, messages }]` |
| GET | `/api/admin/chats/{id}` | `{ id, title, user: { id, username }, messages: [AdminMessage] }` |
| GET | `/api/admin/export` | `application/x-ndjson`: one JSON object per chat, as `/api/admin/chats/{id}` |

`AdminUser`: `{ id, username, created_at, last_seen_at, consent, consent_at,
chats, messages, thumbs_up, thumbs_down }`.

`AdminMessage`: `Message` plus `trace: Trace | null`. The trace sits on the assistant message, or on the user message when its reply was stopped or failed before writing anything and so has no message of its own.

`Trace`: `{ model, started_at, duration_ms, ending: "finished" | "stopped" |
"failed", error: string | null, usage: { input_tokens, output_tokens,
reasoning_tokens }, reasoning: string, tools: [{ id, name, input, ok, summary,
output, duration_ms }] }`. `output` is the full text the model was given.

## Ghost chats

A chat that is not kept: started from the ghost button, it lives in an
in-memory SQLite database beside the one on disk, so it reaches neither the
backups nor the admin view, and a restart forgets it. Its photos and files sit
in `data/ghost-files`, outside the backed-up `data/files`, cleared at startup.

- No trace, no feedback, and the memory note is neither read nor written
  (`update_memory` is not offered).
- Never listed by `GET /api/chats`, and kept out of the address bar.
- Deleted when the person leaves it or closes the page, and swept after 24
  hours idle otherwise.
- Still counted against the daily message and image limits, and still sent to
  the model provider to be answered.

| Method | Path | Note |
|---|---|---|
| POST | `/api/chats?ghost=true` | id starts `ghost-`; 404 `not_supported` if ghosts are off |
| POST | `/api/uploads?ghost=true` | stored with the ghost chats |

Every other chat route takes a ghost id as it is; `GET /api/chats/{id}` gains
`ghost: boolean`.

## Sensitive chats

A ghost chat whose private details never reach the server. In the browser,
`crates/dancho-sensitive` (built to wasm by `web/scripts/build-sensitive.sh`,
output committed under `web/src/wasm/`) replaces email addresses, IBANs, card
numbers (Luhn), EGNs (date and check digit) and phone numbers with stand-ins
such as `EMAIL_1`, and puts them back into the reply. The map is held by the
tab only. Files are read in the browser too: CSV through burrmill-ingest,
XLSX as CSV per sheet, PDF through pdf.js, DOCX/PPTX/ODT from their XML, and
plain text; only the masked text is sent. Photos are refused. Names and
addresses are not detected.

`POST /api/chats/{id}/messages` takes `sensitive: true` and
`texts: [{ name, text }]` (at most 3, 160,000 characters together), in ghost
chats only (`sensitive_needs_ghost`), and never with uploads
(`sensitive_local_only`). The model is told the stand-ins are placeholders.

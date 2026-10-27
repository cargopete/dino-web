# RFC-0004: files in, and memory

Builds on RFC-0001 to RFC-0003. Same conventions.

## Files in

`POST /api/uploads` also takes documents: the raw file as the body, plus an
`X-Filename` header with the file's name, percent-encoded (`encodeURIComponent`).
Accepted, by their bytes rather than the header: PDF and Word (`.docx`), at most
10 MB. Photos keep their 5 MB limit. The response is unchanged for photos; for a
document it is `{ id, url, media_type, name }`.

Error codes: `not_supported` (415, e.g. `.doc`, `.xls`, anything else),
`too_large` (413).

The message body gains `files?: string[]`, document upload ids, at most 3,
each owned by the sender. A message may be only files. The server reads the
text out of each file and gives it to the model with the message, at most about
50,000 characters per file, saying so when it is cut. A file with no text layer
(a scanned PDF) is passed on as such, and the model is told to ask for photos of
the pages instead.

`Message.files` (from RFC-0003, already `[{ id, url, name, media_type }]`) now
also appears on **user** messages for the documents they sent. Any model may
read documents; no vision is needed.

## Memory

A short note per person, at most 2,000 characters, that dancho reads in every
chat. It is plain text the person can read and edit.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/me/memory` | | `{ memory: string }` |
| PUT | `/api/me/memory` | `{ memory: string }` | `{ memory: string }` |

Empty string clears it. Over the limit: 400 `too_long`.

dancho has a tool `update_memory { memory }` that replaces the note with a
new full version when the person shares something lasting about themselves.
While it runs, the `tool` event has `name: "update_memory"`; when it succeeds
a new stream event arrives:

| event | data | meaning |
|---|---|---|
| `memory` | `{ memory }` | the note was changed; this is the new one |

`GET /api/me` gains nothing; the memory has its own endpoint.

The privacy notice already covers it (the account and everything said is kept).

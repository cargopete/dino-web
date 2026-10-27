# RFC-0001: dancho web architecture

## Summary

A general-purpose chat on the web, for more than one person, that can search
Google and read pages. Not a coding tool: no workspace, no shell, no files.

Two parts in one repository:

- `crates/dancho-web-server`: axum. Owns accounts, chats, the model loop and the
  tools. Uses `dancho-model` and `dancho-protocol` from `cargopete/danchoai` as
  git dependencies, so the provider adapters are not written twice.
- `web/`: Next.js. Renders chats and streams replies. Holds no secrets and calls
  no provider; everything goes through the server's `/api`.

In development Next.js rewrites `/api/*` to the server on `127.0.0.1:8787`, so
the browser sees one origin and no CORS is needed.

## Phases

1. Chat, streaming, `web_search` (Serper), `web_fetch`, history in SQLite. One
   implicit development user, but every row already carries `user_id`.
2. Accounts and sessions, per-user daily quotas, deployment.
3. Attachments, model choice, sharing a chat.

## Tools

- `web_search { query, num? }`: Serper's Google endpoint. Results go to the model
  numbered, and to the browser as sources.
- `web_fetch { url }`: one GET, text only, capped. The server fetches on behalf
  of strangers, so every hop, redirects included, is refused unless the host
  resolves only to public addresses. Without that it is an SSRF into whatever
  network the server sits on.

At most 8 tool rounds per reply.

## HTTP API

All bodies are JSON. Times are RFC 3339 strings. IDs are UUIDv7 strings.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/chats` | | `[{ id, title, updated_at }]`, newest first |
| POST | `/api/chats` | `{}` | `{ id, title, updated_at }` |
| GET | `/api/chats/{id}` | | `{ id, title, updated_at, messages: [Message], answering }` |
| PATCH | `/api/chats/{id}` | `{ title }` | `{ id, title, updated_at }` |
| DELETE | `/api/chats/{id}` | | 204 |
| POST | `/api/chats/{id}/messages` | `{ content, lang? }` | `text/event-stream`, below |
| GET | `/api/health` | | `{ ok: true }` |

`Message`: `{ id, role: "user" | "assistant", content, sources: [Source], created_at }`.
`Source`: `{ title, url, snippet }`. `content` is Markdown; citations appear as
`[n](url)` links, and a bare `[n]` from the model is linked before it is stored.
An assistant `Message` also has `suggestions: [string]`, up to four short replies
the person can tap, taken off a trailing `<suggestions>a | b</suggestions>` line.

`answering` is true while a reply in that chat is being written. A chat that
ends in a question, with `answering` false, lost its reply (the server stopped
mid-answer); the browser offers to ask again. While the server is stopping,
`POST .../messages` answers 503 with code `restarting`.

Errors are `{ error: string }` with a 4xx or 5xx status.

`lang` is `"en"` (default) or `"bg"`: the language chosen in the interface. It
sets the reply's default language and searches Google as google.bg does
(`gl=bg`, `hl=bg`). Tool summaries come back in it. People may still write in
anything.

### Stream events

Each SSE event has a name and a JSON `data` line:

| event | data | meaning |
|---|---|---|
| `user` | `Message` | the stored user message |
| `text` | `{ text }` | append to the reply |
| `reasoning` | `{ text }` | thinking, shown collapsed if at all |
| `tool` | `{ id, name, input }` | a tool call started: `input` is `{query}` or `{url}` |
| `tool_done` | `{ id, ok, summary }` | it finished |
| `sources` | `{ sources: [Source] }` | add to the reply's sources |
| `title` | `{ title }` | the chat was given a title |
| `done` | `Message` | the stored assistant message, final |
| `error` | `{ message }` | the reply failed; whatever text arrived is kept |

## Storage

SQLite through sqlx, file under `data/`. Tables: `users`, `chats(user_id)`,
`messages(chat_id)`, and `chat_state(chat_id)` holding the adapter's exported
native history, so a chat continues with its tool results intact. Displayed
messages and model history are kept separately because they are different
things: the user should not see raw tool output, and the model needs it.

## Configuration

Environment: `QWEN_API_KEY`, `SERPER_API_KEY`, optional `DANCHO_WEB_MODEL`
(default `qwen3.7-plus`), `DANCHO_WEB_API_BASE`, `DANCHO_WEB_ADDR`,
`DANCHO_WEB_DB`.

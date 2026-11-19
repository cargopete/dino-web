# RFC-0005: projects

Builds on RFC-0001 to RFC-0004. Same conventions.

A project is a named set of chats that share instructions and files, as in
Claude's and ChatGPT's projects. Ghost and sensitive chats are never in one.

## How the files reach the model

A file's text is read once, when it is added, and kept, with runs of spaces
and blank lines squeezed out (PDF text is often padded to its columns, which
would otherwise count against every limit). Every chat in the
project then works from that text in one of two ways, decided by the
project's total size:

- **Whole.** Up to 80,000 characters across all files, the text goes into the
  system prompt. Both adapters cache the system prompt, so a follow-up pays
  little for it, and nothing is missed for want of the right search words.
- **Search.** Above that, the system prompt lists the files and the model gets
  a tool, `search_project { query, queries?, file?, page?, page_to? }`. The
  files are cut into passages of about 1,500 characters. Each passage is in an
  SQLite FTS5 index and, when `QWEN_API_KEY` is set, embedded with
  `qwen3.7-text-embedding` (1024 dimensions) into `project_vectors` after the
  background reader has committed the passages and before the file is ready.
  Without the Qwen key, `GEMINI_API_KEY` embeds with `gemini-embedding-001`
  (768 dimensions) and there is no reranker; `DANCHO_WEB_EMBED=qwen|gemini|off`
  overrides the choice. Each vector is stored under its model and size, and a
  change of either re-embeds the passages at startup.
  A file whose embedding fails stays on the keyword index and still becomes
  ready. Keyword and embedding search both skip a file that is not ready. A search
  takes the best keyword hits (a phrase, then a proximity query, then AND, then
  OR) and the nearest embeddings, fuses them by reciprocal rank, and reranks
  the top of that list, with `qwen3-rerank` when the key is set. English words
  use a Snowball stem when that stem is still a prefix of the word, so
  "contract" does not match "contrary"; Bulgarian keeps the short stem, so
  "договора" finds "договор". The tool may send up to three wordings, so a
  Bulgarian question can travel with an English one, and it may limit the
  search to a file or a page range. Each hit comes with the first 600
  characters of the passage after it, as an article often runs on past the
  cut, and with a relevance score. Up to 8 passages come back. Passages are
  numbered with the reply's web sources and cited the same way, each with its
  link; a PDF passage carries its page. A second tool,
  `read_project_file { name, part?, page? }`, reads a file in order, about
  12,000 characters at a time, for work over the file as a whole: a summary,
  an essay, a presentation. A reply may search 6 times and read 8 parts.

## Limits

At most 200 files and 10,000,000 characters per project; instructions at most
4,000 characters; a name 1 to 80. A project file is at most 512 MB (a chat
attachment stays at 10 MB, a photo at 5 MB). One account holds 4 GB of files
on disk. The project page shows both counts ("3 of 200 files, 4.1M of 10M
characters").

A file is uploaded in 8 MB pieces, so a phone can continue after a dropped
connection, and the bytes are written to disk as they arrive. Reading happens
afterwards, not inside the request that added the file.

## Reading a file

`POST /api/projects/{id}/files` answers **202** with the row as soon as the
file is queued. A reader on the server, two files at a time, runs
`extract.py` and updates the row as pages arrive. Status is `queued`,
`reading`, `indexing`, `ready` or `failed`. `progress` is 0–100, `read_pages`
how many are done, `pages` the total once known. `ocr_pages` counts pages
read from an image, `empty_pages` counts pages that still had nothing to
read; both are shown on the file. A failed file keeps its row, an `error`,
an `error_code`, and can be read again with `POST .../files/{file}/retry`.

Closing the page does not stop the read. After a restart, a file left in
`reading` or `indexing` is queued again from the first page. Deleting the
file while it is read drops it, including any passages already written.

Chats in the project can start while a file is still being read. The model
is told which files are not ready, and not to treat them as empty. Only
`ready` files are searched or put into the prompt.

Pages with no real text layer are OCR'd locally (Tesseract, Bulgarian and
English). A page that still cannot be read is kept as `[page N: no text]`
instead of being dropped. An OCR'd passage is cited with "(OCR)". A scan is
not refused.

The file download streams from disk and honours `Range`, so a large PDF is
not held in memory.

## API

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/projects` | | `[ProjectSummary]` |
| POST | `/api/projects` | `{ name }` | 201 `Project` |
| GET | `/api/projects/{id}` | | `Project` |
| PATCH | `/api/projects/{id}` | `{ name?, instructions? }` | `Project` |
| DELETE | `/api/projects/{id}` | `?keep_chats=true` to move its chats out | 204; its chats go with it unless kept |
| GET | `/api/projects/{id}/search?q=` | | `{ chats: [ChatHit], files: [{ file_id, name, page, url, snippet }] }` |
| POST | `/api/projects/{id}/files` | `{ file }`, an upload id | 202 `ProjectFile` (queued). 200 if it was already in the project |
| POST | `/api/projects/{id}/files/{file}/retry` | | 202 `ProjectFile`, only when `status` is `failed` |
| DELETE | `/api/projects/{id}/files/{file}` | | 204 |

```
ProjectSummary = { id, name, updated_at }
Project        = ProjectSummary & { instructions, files: [ProjectFile], mode: "whole" | "search",
                     limits: { files, chars }, used: { files, chars } }
ProjectFile    = { id, url, name, media_type, chars, status, progress, pages, read_pages,
                     empty_pages, ocr_pages, error, error_code }
```

`POST /api/chats?project={id}` starts a chat in the project. `ChatSummary`
gains `project_id: string | null` and `pinned`. `PUT /api/chats/{id}/project { project_id }`
moves a kept chat into a project or out (`null`); its next turn takes the new project's
instructions and files, and its saved model history is dropped. `PUT /api/chats/{id}/pin
{ pinned }` pins it. `POST /api/chats/{id}/branch { reply }` copies it up to that reply into a
new chat in the same project. Ghost chats are refused with `not_in_ghost`.

Error codes: `not_found` (404), `too_long` (400, or `error_code` on a failed file),
`too_many` (400), `unreadable` (`error_code` on a failed file), `quota` (413, the
account's 4 GB), `too_large` (413), `not_supported` (415, documents are off),
`not_in_ghost` (400, a project with `ghost=true`), `not_failed` (409, retry of a
file that did not fail), `offset` (409, a chunk resumed at the wrong byte).

A large upload is `POST /api/uploads` with `x-for: project`, `x-upload-total`,
`x-upload-offset` and, after the first piece, `x-upload-id`. The last piece
answers 201; an earlier piece answers 200 `{ id, offset, complete: false }`.

The `tool` event for `search_project` has `input: { query, queries?, file?, page?, page_to? }`; its sources
are `{ title: "name, p. 4", url: "/api/files/{id}#page=4", snippet }`, or
`#passage={n}` for a file without pages. For `read_project_file` it has
`input: { name, part?, page? }`, and adds no sources.

An admin merge of two accounts moves the projects with the chats.

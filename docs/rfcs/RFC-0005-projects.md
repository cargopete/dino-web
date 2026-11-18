# RFC-0005: projects

Builds on RFC-0001 to RFC-0004. Same conventions.

A project is a named set of chats that share instructions and files, as in
Claude's and ChatGPT's projects. Ghost and sensitive chats are never in one.

## How the files reach the model

A file's bytes are stored when it is added. Its text is read in the background
and kept, with runs of spaces and blank lines squeezed out (PDF text is often
padded to its columns, which would otherwise count against every limit). Every
chat in the project then works from that text, once the file is ready, in one
of two ways, decided by the project's total size:

- **Whole.** Up to 80,000 characters across all files, the text goes into the
  system prompt. Both adapters cache the system prompt, so a follow-up pays
  little for it, and nothing is missed for want of the right search words.
- **Search.** Above that, the system prompt lists the files and the model gets
  a tool, `search_project { query, queries?, file?, page?, page_to? }`. The
  files are cut into passages of about 1,500 characters. Each passage is in an
  SQLite FTS5 index and, when `QWEN_API_KEY` is set, embedded with
  `qwen3.7-text-embedding` (1024 dimensions) into `project_vectors`. A search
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
4,000 characters; a name 1 to 80. A project file may be 300 MB (a message
attachment stays at 10 MB, a photo at 5 MB). An account holds at most 2 GB of
files on disk. PDF, Word, PowerPoint, Excel and CSV, as for files in a
message.

A file is accepted as soon as its bytes are stored. Reading happens in the
background: `queued`, then `reading` (with a page count), `indexing`, `ready`
or `failed`. The page can be closed; a restart queues an interrupted read
again from the start. A failed file can be retried. Deleting a file while it
is being read stops the work and leaves no passages.

Every page, slide and sheet is kept. A page with no text layer, or only a few
letters, is rendered and read with Tesseract (`bul+eng`). The stored text
marks it `[page N: ocr]`, and a page with nothing readable is `[page N: no
text]` rather than disappearing. A fully scanned file on a server without
Tesseract or PyMuPDF fails with `ocr_unavailable` instead of being stored as
empty. Pictures in a Word or PowerPoint file that are large enough to be a
page are read the same way.

The deployment needs `tesseract-ocr`, `tesseract-ocr-bul` and
`tesseract-ocr-eng` beside the Python packages in `deploy/requirements.txt`
(`pymupdf` renders the pages).

## API

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/projects` | | `[ProjectSummary]` |
| POST | `/api/projects` | `{ name }` | 201 `Project` |
| GET | `/api/projects/{id}` | | `Project` |
| PATCH | `/api/projects/{id}` | `{ name?, instructions? }` | `Project` |
| DELETE | `/api/projects/{id}` | | 204; its chats go with it |
| POST | `/api/projects/{id}/files` | `{ file }`, an upload id | 202 `ProjectFile` (200 if it was already there) |
| POST | `/api/projects/{id}/files/{file}/retry` | | `ProjectFile`, queued again |
| DELETE | `/api/projects/{id}/files/{file}` | | 204 |

`POST /api/uploads?project=true` accepts a document up to 300 MB. The body is
written to disk as it arrives; `GET /api/files/{id}` streams it and honours a
`Range` header.

```
ProjectSummary = { id, name, updated_at }
Project        = ProjectSummary & { instructions, files: [ProjectFile], mode: "whole" | "search",
                     chars, chars_limit, files_limit, file_bytes_limit }
ProjectFile    = { id, url, name, media_type, chars, status, progress, pages, read_pages,
                     empty_pages, ocr_pages, tables, slides, error, error_code }
```

`status` is `queued`, `reading`, `indexing`, `ready` or `failed`. `progress`
is 0 to 100. While any file is not `ready` or `failed`, the page polls
`GET /api/projects/{id}`.

`POST /api/chats?project={id}` starts a chat in the project. `ChatSummary`
gains `project_id: string | null`. A chat does not move between projects.
A chat may start while a file is still being read: the project rule names
those files and says they are not empty.

Error codes: `not_found` (404), `too_long` (400), `too_many` (400),
`unreadable` (422, recorded on the file when reading fails),
`ocr_unavailable` (recorded on the file), `quota` (413, the account's 2 GB),
`too_large` (413), `not_supported` (415, documents are off),
`not_in_ghost` (400, a project with `ghost=true`).

The `tool` event for `search_project` has `input: { query, queries?, file?, page?, page_to? }`; its sources
are `{ title: "name, p. 4", url: "/api/files/{id}#page=4", snippet }`, or
`#passage={n}` for a file without pages. For `read_project_file` it has
`input: { name, part?, page? }`, and adds no sources. A page read by OCR is
marked `[page N: ocr]` in the file text.

An admin merge of two accounts moves the projects with the chats.

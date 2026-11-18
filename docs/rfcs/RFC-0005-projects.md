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
  a tool, `search_project { query, queries? }`. Passages of about 1,500
  characters are kept in an SQLite FTS5 index and, beside it, as embedding
  vectors. The keyword side still stems Cyrillic ("договора" finds "договор")
  and matches a word that has every term ahead of one that has only some;
  English is no longer cut two letters short, which made "contract" match
  "contrary". The embedding side matches meaning, including a Bulgarian
  question about an English file. With `QWEN_API_KEY` the vectors are
  DashScope `text-embedding-v4` and the top candidates are reranked with
  `qwen3-rerank`. Without a key, a multilingual MiniLM runs on CPU and each
  passage is embedded in overlapping chunks, because that model only reads
  128 tokens. A lexical hit adds a small bonus to the similarity, so an exact
  word still wins a close call and a false friend ("the empire's fall
  festival") does not outrank the passage that actually answers "why did the
  empire fall". The tool returns the top 8. Each hit comes with the first 600
  characters of the passage after it. Passages are numbered with the reply's
  web sources and cited the same way, each with its link; a PDF passage
  carries its page. `queries` may hold up to two other wordings, such as a
  translation into the file's language. A second tool,
  `read_project_file { name, part?, page? }`, reads a file in order, about
  12,000 characters at a time, for work over the file as a whole: a summary,
  an essay, a presentation. A reply may search 6 times and read 8 parts.
  Passages already stored are embedded in the background when the server
  starts, and each new file is embedded after it is added. `DANCHO_EMBED=off`
  leaves search on the keyword index alone.

## Limits

At most 30 files and 2,000,000 characters per project; instructions at most
4,000 characters; a name 1 to 80. PDF and Word, as for files in a message. A
file with no text (a scan) is refused.

## API

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/projects` | | `[ProjectSummary]` |
| POST | `/api/projects` | `{ name }` | 201 `Project` |
| GET | `/api/projects/{id}` | | `Project` |
| PATCH | `/api/projects/{id}` | `{ name?, instructions? }` | `Project` |
| DELETE | `/api/projects/{id}` | | 204; its chats go with it |
| POST | `/api/projects/{id}/files` | `{ file }`, an upload id | 201 `ProjectFile` |
| DELETE | `/api/projects/{id}/files/{file}` | | 204 |

```
ProjectSummary = { id, name, updated_at }
Project        = ProjectSummary & { instructions, files: [ProjectFile], mode: "whole" | "search" }
ProjectFile    = { id, url, name, media_type, chars }
```

`POST /api/chats?project={id}` starts a chat in the project. `ChatSummary`
gains `project_id: string | null`. A chat does not move between projects.

Error codes: `not_found` (404), `too_long` (400), `too_many` (400),
`no_text` (422, a scan), `unreadable` (422), `not_supported` (415, documents are off),
`not_in_ghost` (400, a project with `ghost=true`).

The `tool` event for `search_project` has `input: { query, queries? }`; its sources
are `{ title: "name, p. 4", url: "/api/files/{id}#page=4", snippet }`, or
`#passage={n}` for a file without pages. For `read_project_file` it has
`input: { name, part?, page? }`, and adds no sources.

An admin merge of two accounts moves the projects with the chats.

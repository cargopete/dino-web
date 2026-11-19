# dancho web

A chat on the web, for everyday questions rather than code, that can search
Google and read pages. The server is Rust (axum) and reuses DanchoAI's model
adapters; the frontend is Next.js. Design and API: [RFC-0001](docs/rfcs/RFC-0001-architecture.md).

Phase 1: chat, streaming, `web_search` through Serper, `web_fetch`, history in
SQLite. One implicit user; accounts and quotas are phase 2.

## Run

The server needs SSH access to the private `cargopete/danchoai` repository for
its git dependencies.

```sh
cp .env.example .env           # fill in the model keys and SERPER_API_KEY
set -a; source .env; set +a
cargo run                      # API on 127.0.0.1:8787

cd web && npm install && npm run dev   # UI on http://localhost:3000
```

Next.js forwards `/api` to the server, so open the UI's port, not the API's.

## Test

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The reply path is tested through the router with a scripted model and a fake
Serper, so the tests need no keys and no network.

## Releasing

`deploy/release.sh`, from a clean `main`, is the only deploy. It bumps
`VERSION` (0.0.1, 0.0.2, ...), tags the commit `vX.Y.Z`, builds and restarts
the API on the ThinkPad, deploys the web to Vercel, and checks that
`/api/health` reports the new version. The sidebar footer shows the release
and commit, and both halves when they differ; each reply's trace records the
release that wrote it.

The API host needs, besides the Python packages in `deploy/requirements.txt`,
LibreOffice to give every made deck and document a PDF beside it:

```sh
sudo apt-get install -y libreoffice-impress libreoffice-writer fonts-liberation fonts-dejavu
```

`fonts-liberation` matches Arial's widths, which the slide layout is measured
in, and has Cyrillic. Without LibreOffice the original file is still offered
and the trace notes why there is no PDF. LibreOffice also reads old `.doc` and
`.ppt` project files, which are converted to their modern form first.

Lecture recordings added to a project are cut into ten-minute pieces with
ffmpeg and transcribed with ElevenLabs Scribe (`ELEVENLABS_API_KEY`, the key
dictation uses):

```sh
sudo apt-get install -y ffmpeg
```

## Project sources from links

A link added to a project is fetched into a stored file and read like an
upload: a web page, an online PDF or Office file, a Google Doc, Sheet, Slides
or Drive file shared with anyone who has the link, or a YouTube video's
captions. A Drive folder shared the same way is listed through Google's
embedded folder view, subfolders three deep and up to 100 files, and each file
is kept as its own source. The server fetches every link source again once a
week, and syncs each folder: new files are added, a file the folder shows as
modified is fetched and read again, and one that fails keeps its last copy and
shows why on the project page.

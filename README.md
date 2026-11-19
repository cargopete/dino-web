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
sudo apt-get install -y libreoffice-impress libreoffice-writer libreoffice-math fonts-liberation fonts-dejavu
```

`fonts-liberation` matches Arial's widths, which the slide layout is measured
in, and has Cyrillic. Without LibreOffice the original file is still offered
and the trace notes why there is no PDF. LibreOffice also reads old `.doc` and
`.ppt` project files, which are converted to their modern form first, and makes
the PDF of any reply from its Word copy; `libreoffice-math` is what draws its
equations, which come out blank without it.

A report asked for as a PDF or as Word is laid out by [typst](https://typst.app)
(a title page, a table of contents with page numbers, equations). `deploy/release.sh`
downloads that binary with `deploy/install-typst.py` into `.venv/bin`; it is not
an apt package. Without it, `make_report` says the PDF cannot be laid out.

Lecture recordings added to a project are cut into ten-minute pieces with
ffmpeg and transcribed with ElevenLabs Scribe (`ELEVENLABS_API_KEY`, the key
dictation uses):

```sh
sudo apt-get install -y ffmpeg
```

## Signing in

Accounts are a username and a password. A session lasts 30 days from the last
visit: every page load renews it, both through the API and through the web's own
`/session` route, since Safari keeps a cookie set by `api.dancho.online` (another
network from Vercel's) only seven days.

"Forgotten password?" on the sign-in page asks for the username and a note on how
to reach the person. It posts to `DANCHO_WEB_ALERT_WEBHOOK`, saying whether the
account exists and linking to it in the admin page, and waits there under
"Forgotten passwords" until an admin sets a temporary password (which the person
must replace when they sign in) or dismisses it. The answer to the asker is the
same either way, and asks are limited to five an hour per address and three an
hour per username.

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

## Google Drive

Private Drive files are off until five settings are given on the API host; a
server with some but not all of them refuses to start. A person connects their
Google account once from a project page and then picks files in Google's
Picker. The app asks only for the `drive.file` scope, which reaches the files
picked and nothing else, so Google does not require a security assessment.
Folders cannot be picked this way: with `drive.file` a picked folder does not
open its contents. A folder shared by link still syncs without any of this.

Setting it up, in the [Google Cloud console](https://console.cloud.google.com/):

1. Create or choose a project. Note its project number (Dashboard, Project info).
2. APIs & Services, Library: enable the **Google Drive API** and the
   **Google Picker API**.
3. Google Auth Platform: on Branding, give the app's name and support email
   and add `dancho.online` as an authorised domain. On Data access, add the
   scope `https://www.googleapis.com/auth/drive.file`. On Audience, choose
   External and publish the app to production (while it is in testing, only
   the test users listed there can connect).
4. Clients: create an OAuth client of type **Web application**, with
   authorised JavaScript origin `https://dancho.online` and authorised
   redirect URI `https://dancho.online/api/google/callback`, which is
   `DANCHO_WEB_APP_URL` followed by `/api/google/callback`.
5. APIs & Services, Credentials: create an API key, restrict it to the Google
   Picker API, and allow only the website `https://dancho.online/*`.
6. On the API host, set and restart:

```sh
GOOGLE_OAUTH_CLIENT_ID=...apps.googleusercontent.com
GOOGLE_OAUTH_CLIENT_SECRET=...
GOOGLE_PICKER_API_KEY=...        # the key from step 5
GOOGLE_CLOUD_PROJECT_NUMBER=...  # the number from step 1
DANCHO_WEB_TOKEN_KEY=...         # openssl rand -base64 32, kept with the backups
```

The refresh tokens are stored encrypted with `DANCHO_WEB_TOKEN_KEY`. Losing or
changing it disconnects everyone; they connect again from a project page.

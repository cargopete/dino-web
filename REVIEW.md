# REVIEW.md

This file is the review guide for our coding workers and human reviewers: what to flag, at what severity, and what to skip. Claude's managed Code Review and Approvals are not installed (the owner's plan is Max, not Team or Enterprise), so nothing here is enforced by a GitHub check. The local `/code-review` command does not read this file; it reads `CLAUDE.md`. Put rules you want in both places in `CLAUDE.md`.

## What matters most here
dancho web is a web chat (axum server in Rust, Next.js frontend in `web/`) that can search Google and read pages for everyday questions. The repository is private and depends on the private `cargopete/danchoai` crate over SSH.

Flag these as Important:
- **SSRF in `web_fetch`.** Any change to fetching a URL on a user's behalf must keep blocking private, loopback and link-local addresses, redirects into them, and non-http schemes.
- **Prompt injection from fetched pages.** Page and search content is untrusted input to the model. Tools must not act on instructions found in it.
- **Secrets.** Model keys and SERPER_API_KEY come from env only. `.env.example` holds placeholders only. Nothing secret is logged, committed, or sent to the browser (anything `NEXT_PUBLIC_` is public).
- **`dancho-sensitive`.** Treat any change as security-sensitive: what counts as sensitive, and what is redacted or refused.
- **User data.** History is stored in SQLite for one implicit user in phase 1. Flag a change that stores more than needed, or breaks the backup scripts in `deploy/`.
- **Deploy scripts and units** (`deploy/`) run on a real host. Flag destructive commands without a guard and anything that prints a secret.
- **Frontend.** Streaming must not drop or reorder tokens; the UI talks to `/api` through the Next.js proxy, not the server's port.
- `cargo test` and `cargo clippy --all-targets -- -D warnings` must pass; `web/` tests run with the `*.test.ts` files.

## Calibration
- Style and naming: Nit, at most 3 per review.

## Skip
`Cargo.lock`, `web/package-lock.json`.

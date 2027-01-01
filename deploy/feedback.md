# Product feedback

Query new entries using an existing signed-in administrator's Netscape cookie jar:

```sh
DANCHO_WEB_URL=https://your-server.example DANCHO_ADMIN_COOKIE_FILE=/path/to/admin.cookies \
  deploy/feedback-since.sh '2027-01-01T00:00:00Z'
```

The script uses the existing admin session authentication and prints only the response.
Keep the cookie jar private and outside the repository. The endpoint is
`GET /api/admin/feedback?since=<ISO timestamp>`.

Product reports share the existing `feedback` table with message ratings. The
backward-compatible migration preserves ratings and adds report metadata and an
optional attached-chat reference. Attachment stores a reference, never a chat copy.

Validation for this change: all SQLite migrations applied in an in-memory database;
`bash -n deploy/feedback-since.sh`, `git diff --check`, and the two checks in
`node --test web/src/lib/feedback.test.ts` passed. Server integration coverage is
in `product_feedback_validates_limits_and_requires_admin_for_listing` in
`crates/dancho-web-server/src/tests.rs`, but could not run because Cargo's git
cache rejected writes with `Operation not permitted`. The full web test run
passed 66 tests and failed two because `fflate` and `react` were not installed.
Browser behaviour, typechecking, and rendered light/dark contrast remain unverified.

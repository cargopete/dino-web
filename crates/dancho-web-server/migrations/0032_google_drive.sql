-- A person's Google account, connected for the Drive files they pick. The
-- refresh token is encrypted with DANCHO_WEB_TOKEN_KEY.
CREATE TABLE google_accounts (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    refresh_token TEXT NOT NULL,
    connected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- A connection on its way through Google's consent page, used once.
CREATE TABLE google_states (
    state TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- Whose connected Drive a private file is read through; absent for a file
-- shared by link.
ALTER TABLE project_files ADD COLUMN drive_user TEXT;

-- "Forgotten password?" asks, kept until the admin sets a new password or
-- dismisses them. `user_id` is empty when the username matched no account.
CREATE TABLE password_requests (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL,
    user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    note TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX password_requests_by_user ON password_requests(user_id);

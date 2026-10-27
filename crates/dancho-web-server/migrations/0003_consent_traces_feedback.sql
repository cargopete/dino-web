ALTER TABLE users ADD COLUMN last_seen_at TEXT;
ALTER TABLE users ADD COLUMN consent TEXT CHECK (consent IN ('accepted', 'declined'));
ALTER TABLE users ADD COLUMN consent_version TEXT;
ALTER TABLE users ADD COLUMN consent_at TEXT;

-- One per reply, keyed by the question: a reply stopped or failed before it
-- wrote anything has no message of its own, and is the one most worth reading.
CREATE TABLE traces (
    user_message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    assistant_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    trace TEXT NOT NULL
);
CREATE INDEX traces_by_reply ON traces(assistant_message_id);

CREATE TABLE feedback (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    rating INTEGER NOT NULL CHECK (rating IN (-1, 1)),
    comment TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

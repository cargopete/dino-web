ALTER TABLE messages ADD COLUMN model TEXT;
ALTER TABLE usage ADD COLUMN images INTEGER NOT NULL DEFAULT 0;

-- Photos people send and images dancho draws, kept on disk under the data
-- directory by id. Alibaba's own links to generated images expire in a day.
CREATE TABLE files (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('upload', 'generated')),
    media_type TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    prompt TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX files_by_user ON files(user_id, created_at);

CREATE TABLE message_images (
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (message_id, file_id)
);

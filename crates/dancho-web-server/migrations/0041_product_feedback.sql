CREATE TABLE feedback_new (
    id TEXT NOT NULL PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
    message_id TEXT UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    rating INTEGER CHECK (rating IN (-1, 1)),
    comment TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    chat_id TEXT REFERENCES chats(id) ON DELETE SET NULL,
    page TEXT,
    app_version TEXT,
    attach_chat INTEGER NOT NULL DEFAULT 0 CHECK (attach_chat IN (0, 1))
);
INSERT INTO feedback_new (id, message_id, user_id, rating, comment, created_at)
SELECT message_id, message_id, user_id, rating, comment, created_at FROM feedback;
DROP TABLE feedback;
ALTER TABLE feedback_new RENAME TO feedback;
CREATE INDEX feedback_by_user_created ON feedback(user_id, created_at);

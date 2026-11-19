-- What a research reply cost and the cap it ran under, shown on the reply:
-- {"usd": 0.42, "cap": 3.0, "billed": true}. Other replies leave it NULL.
ALTER TABLE messages ADD COLUMN cost TEXT;

-- Where a person's browsers can be told a research reply has finished, and the
-- key the server signs those messages with, made once on first use.
CREATE TABLE push_subscriptions (
    endpoint TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    p256dh TEXT NOT NULL,
    auth TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX push_subscriptions_by_user ON push_subscriptions(user_id);

CREATE TABLE push_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    private_key TEXT NOT NULL
);

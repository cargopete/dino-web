-- A person's own persona or task, chatted with like a custom GPT (#406).
CREATE TABLE agents (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    avatar TEXT NOT NULL DEFAULT '',
    instructions TEXT NOT NULL DEFAULT '',
    opening TEXT NOT NULL DEFAULT '',
    default_model TEXT,
    web_search INTEGER NOT NULL DEFAULT 1,
    bgmamma INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX agents_by_user ON agents(user_id, updated_at DESC);

-- A deleted agent leaves its chats, which go on with Dino.
ALTER TABLE chats ADD COLUMN agent_id TEXT REFERENCES agents(id) ON DELETE SET NULL;
CREATE INDEX chats_by_agent ON chats(agent_id);

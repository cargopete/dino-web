-- Chats that share instructions and files. See RFC-0005.
CREATE TABLE projects (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    instructions TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX projects_by_user ON projects(user_id, updated_at DESC);

ALTER TABLE chats ADD COLUMN project_id TEXT REFERENCES projects(id) ON DELETE CASCADE;
CREATE INDEX chats_by_project ON chats(project_id);

-- The text is read once, when the file is added.
CREATE TABLE project_files (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    added_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (project_id, file_id)
);

CREATE VIRTUAL TABLE project_passages USING fts5(
    text,
    project_id UNINDEXED,
    file_id UNINDEXED,
    page UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- A virtual table takes no foreign keys, so its rows go with their file's.
CREATE TRIGGER project_files_gone AFTER DELETE ON project_files BEGIN
    DELETE FROM project_passages WHERE project_id = old.project_id AND file_id = old.file_id;
END;

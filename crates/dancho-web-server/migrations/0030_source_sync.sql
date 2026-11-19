-- Why a link source's last fetch failed, kept until one succeeds.
ALTER TABLE project_files ADD COLUMN sync_error TEXT;
-- The shared Drive folder a file was synced from, and the modified time the
-- folder last showed for it, so an unchanged file is not fetched again.
ALTER TABLE project_files ADD COLUMN folder_id TEXT;
ALTER TABLE project_files ADD COLUMN remote_modified TEXT;

-- A Drive folder shared by link, kept in sync with the project.
CREATE TABLE project_folders (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    folder_id TEXT NOT NULL,
    url TEXT NOT NULL,
    name TEXT NOT NULL,
    -- Whose space the synced copies are kept in.
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    synced_at TEXT,
    sync_error TEXT,
    syncing INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (project_id, folder_id)
);

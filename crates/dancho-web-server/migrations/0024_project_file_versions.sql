-- A file can be described, switched off and replaced. Replacing keeps the old
-- upload as a version of the file that took its place.
ALTER TABLE project_files ADD COLUMN description TEXT NOT NULL DEFAULT '';
ALTER TABLE project_files ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1;
ALTER TABLE project_files ADD COLUMN sha256 TEXT;

-- `current` is the file_id of the project file this is an earlier version of.
CREATE TABLE project_file_versions (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    current TEXT NOT NULL,
    name TEXT NOT NULL,
    replaced_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (project_id, file_id)
);
CREATE INDEX project_file_versions_by_current ON project_file_versions(project_id, current);

CREATE TRIGGER project_file_versions_gone AFTER DELETE ON project_files BEGIN
    DELETE FROM project_file_versions WHERE project_id = old.project_id AND current = old.file_id;
END;

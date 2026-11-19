-- A few sentences on each read file and its top-level topics, made by a small
-- model after it is read. NULL until made; a file that fails three times is left.
ALTER TABLE project_files ADD COLUMN summary TEXT;
ALTER TABLE project_files ADD COLUMN topics TEXT NOT NULL DEFAULT '';
ALTER TABLE project_files ADD COLUMN summary_tries INTEGER NOT NULL DEFAULT 0;

-- The project's files in brief, made from their summaries. It is due again
-- whenever `overview_due` moves past the count it was made at.
ALTER TABLE projects ADD COLUMN overview TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN overview_due INTEGER NOT NULL DEFAULT 0;
ALTER TABLE projects ADD COLUMN overview_made INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER project_overview_file_gone AFTER DELETE ON project_files BEGIN
    UPDATE projects SET overview_due = overview_due + 1 WHERE id = old.project_id;
END;

CREATE TRIGGER project_overview_file_changed AFTER UPDATE OF summary, name, tag, enabled ON project_files
WHEN old.summary IS NOT new.summary OR old.name != new.name OR old.tag != new.tag
    OR old.enabled != new.enabled
BEGIN
    UPDATE projects SET overview_due = overview_due + 1 WHERE id = new.project_id;
END;

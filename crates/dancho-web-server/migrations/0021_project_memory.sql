-- A note kept for the project, shown on its page, and whether its chats also
-- read the person's own note ('default') or only this one ('project_only').
ALTER TABLE projects ADD COLUMN memory TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN memory_mode TEXT NOT NULL DEFAULT 'default';

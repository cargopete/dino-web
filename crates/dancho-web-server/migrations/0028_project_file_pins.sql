-- A pinned file is given whole ahead of the others, within the budget.
ALTER TABLE project_files ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;

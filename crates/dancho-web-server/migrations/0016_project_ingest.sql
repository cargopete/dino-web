-- A project file is stored as soon as it is uploaded, then read in the background.
-- Rows from before this migration were read in the request, so they are ready.
ALTER TABLE project_files ADD COLUMN status TEXT NOT NULL DEFAULT 'ready';
ALTER TABLE project_files ADD COLUMN progress INTEGER NOT NULL DEFAULT 100;
ALTER TABLE project_files ADD COLUMN pages INTEGER;
ALTER TABLE project_files ADD COLUMN read_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN empty_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN ocr_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN tables INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN slides INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN error TEXT;
ALTER TABLE project_files ADD COLUMN error_code TEXT;

-- Project files are read in the background. Existing rows are already read.
ALTER TABLE project_files ADD COLUMN status TEXT NOT NULL DEFAULT 'ready';
ALTER TABLE project_files ADD COLUMN progress INTEGER NOT NULL DEFAULT 100;
ALTER TABLE project_files ADD COLUMN pages INTEGER;
ALTER TABLE project_files ADD COLUMN read_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN empty_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN ocr_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_files ADD COLUMN error TEXT;
ALTER TABLE project_files ADD COLUMN error_code TEXT;

-- A chunked upload keeps its row before the last byte arrives, so a dropped
-- phone can continue. Finished files, the only ones that were possible before
-- this column, stay complete.
ALTER TABLE files ADD COLUMN complete INTEGER NOT NULL DEFAULT 1;

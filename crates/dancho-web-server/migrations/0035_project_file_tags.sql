-- The folder a file was dropped or unzipped from, such as "Week 3", kept as its tag.
ALTER TABLE project_files ADD COLUMN tag TEXT NOT NULL DEFAULT '';

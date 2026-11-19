-- A file fetched from a link rather than uploaded: a web page, a public
-- Google Drive file or a YouTube video's captions. It can be fetched again.
ALTER TABLE project_files ADD COLUMN origin TEXT CHECK (origin IN ('url', 'drive', 'youtube'));
ALTER TABLE project_files ADD COLUMN origin_url TEXT;
ALTER TABLE project_files ADD COLUMN fetched_at TEXT;

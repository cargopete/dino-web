-- One embedding per passage, beside the FTS5 index. A project holds at most a
-- few thousand passages (several full textbooks), which search scores in
-- process, so there is no ANN extension to load.
CREATE TABLE project_vectors (
    passage_rowid INTEGER PRIMARY KEY,
    project_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    model TEXT NOT NULL,
    embedding BLOB NOT NULL
);
CREATE INDEX project_vectors_by_project ON project_vectors(project_id, model);
CREATE INDEX project_vectors_by_file ON project_vectors(project_id, file_id);

-- project_passages is virtual, so it cannot own the rows. The file's going
-- already deletes its passages; this deletes their vectors too.
CREATE TRIGGER project_vectors_gone AFTER DELETE ON project_files BEGIN
    DELETE FROM project_vectors WHERE project_id = old.project_id AND file_id = old.file_id;
END;

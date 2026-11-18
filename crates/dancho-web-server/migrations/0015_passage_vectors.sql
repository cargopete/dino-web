-- Embedding of a project passage, beside the FTS index. A passage may have
-- several rows: the local model only reads a few hundred characters, so a
-- long passage is stored as overlapping chunks and search keeps the best.
-- `passage_id` is `project_passages.rowid`. A virtual table cannot be the
-- target of a foreign key, and this table is not one either; the trigger
-- on `project_files` drops the vectors with the file.
CREATE TABLE project_passage_vectors (
    passage_id INTEGER NOT NULL,
    chunk INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    model TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (passage_id, chunk, model)
);
CREATE INDEX project_passage_vectors_by_project
    ON project_passage_vectors(project_id, model);

CREATE TRIGGER project_files_vectors_gone AFTER DELETE ON project_files BEGIN
    DELETE FROM project_passage_vectors
    WHERE project_id = old.project_id AND file_id = old.file_id;
END;

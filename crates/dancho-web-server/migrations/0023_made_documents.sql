-- What a made document, deck or spreadsheet was built from, so a change can be
-- made to it without the model writing it all out again, and the pages read for
-- it, so a change does not read them again. `pdf_id` is the copy offered for a
-- phone with no Office on it; `pdf_error` says why there is none.
CREATE TABLE made_documents (
    file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    spec TEXT NOT NULL,
    sources TEXT NOT NULL DEFAULT '[]',
    pdf_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    pdf_error TEXT
);

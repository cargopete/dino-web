-- What a vision model added to a page of a stored file: figure descriptions and
-- drawn maths as LaTeX. Kept so reading the file again does not pay again.
CREATE TABLE page_looks (
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    model TEXT NOT NULL,
    text TEXT NOT NULL,
    usd REAL NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (file_id, page, model)
);

-- Every look, at ingest or asked for in a reply, against the daily cap.
CREATE TABLE vision_spend (
    day TEXT PRIMARY KEY,
    usd REAL NOT NULL DEFAULT 0,
    pages INTEGER NOT NULL DEFAULT 0
);

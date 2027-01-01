-- Which releases' "what is new" notes a person has closed.
CREATE TABLE news_seen (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    PRIMARY KEY (user_id, version)
);

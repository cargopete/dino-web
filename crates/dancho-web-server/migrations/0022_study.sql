-- Flashcards kept from a project's replies, each on its own SM-2 schedule.
CREATE TABLE study_cards (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    deck TEXT NOT NULL DEFAULT '',
    front TEXT NOT NULL,
    back TEXT NOT NULL,
    source_title TEXT,
    source_url TEXT,
    page INTEGER,
    ease REAL NOT NULL DEFAULT 2.5,
    interval_days INTEGER NOT NULL DEFAULT 0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    due_on TEXT NOT NULL DEFAULT (date('now')),
    reviewed_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (user_id, project_id, front)
);
CREATE INDEX study_cards_due ON study_cards(user_id, project_id, due_on);

-- A quiz taken in a project's chat, so the project page can show what was studied.
CREATE TABLE study_quizzes (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    score INTEGER NOT NULL,
    total INTEGER NOT NULL,
    missed TEXT NOT NULL DEFAULT '[]',
    taken_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX study_quizzes_by_project ON study_quizzes(user_id, project_id, taken_at DESC);

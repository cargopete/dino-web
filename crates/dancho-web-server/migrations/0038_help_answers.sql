-- Answers to the Help Dancho questions, one row per question a person has met.
-- `value` is JSON and NULL unless answered; `version` is the question's wording then.
CREATE TABLE help_answers (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    question_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('answered', 'later', 'never')),
    value TEXT,
    answered_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (user_id, question_id)
);
CREATE INDEX help_answers_by_question ON help_answers(question_id, status);

-- A question compared across two models has two answers, so a trace is keyed
-- by its own id rather than by the question.
CREATE TABLE traces_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    assistant_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    trace TEXT NOT NULL
);
INSERT INTO traces_new (user_message_id, assistant_message_id, trace)
    SELECT user_message_id, assistant_message_id, trace FROM traces;
DROP TABLE traces;
ALTER TABLE traces_new RENAME TO traces;
CREATE INDEX traces_by_question ON traces(user_message_id);
CREATE INDEX traces_by_reply ON traces(assistant_message_id);

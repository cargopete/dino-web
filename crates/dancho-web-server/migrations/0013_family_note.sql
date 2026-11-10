-- Who is who in the family, written by the operator and put in every person's
-- chats, so dancho knows the household without each person explaining it.
CREATE TABLE family_note (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    note TEXT NOT NULL DEFAULT ''
);

-- A chat in which Dancho tutors by asking guiding questions rather than answering.
ALTER TABLE chats ADD COLUMN socratic INTEGER NOT NULL DEFAULT 0;

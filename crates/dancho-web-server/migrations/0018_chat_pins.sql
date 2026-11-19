-- A pinned chat stays at the top of its list, in or out of a project.
ALTER TABLE chats ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;

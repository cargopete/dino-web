-- A short note per person that dancho reads in every chat, and they can edit.
ALTER TABLE users ADD COLUMN memory TEXT NOT NULL DEFAULT '';

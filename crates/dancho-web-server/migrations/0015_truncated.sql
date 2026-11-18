-- A reply the model cut off at its output limit. It is not finished, and
-- the person can continue it. Older rows are finished.
ALTER TABLE messages ADD COLUMN truncated INTEGER NOT NULL DEFAULT 0;

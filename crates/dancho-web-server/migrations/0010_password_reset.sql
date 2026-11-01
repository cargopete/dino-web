-- Set when the admin gives a temporary password; cleared when the person picks their own.
ALTER TABLE users ADD COLUMN must_change_password INTEGER NOT NULL DEFAULT 0;

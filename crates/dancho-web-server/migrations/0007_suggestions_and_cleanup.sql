-- Replies a person can tap under an answer.
ALTER TABLE messages ADD COLUMN suggestions TEXT NOT NULL DEFAULT '[]';

-- An account from before usernames, which nobody can sign in to. The local
-- development user has no username either, and is kept.
DELETE FROM users
WHERE username IS NULL
  AND id <> 'local'
  AND NOT EXISTS (SELECT 1 FROM chats WHERE chats.user_id = users.id);

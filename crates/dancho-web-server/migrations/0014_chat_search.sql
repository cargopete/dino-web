-- Finding a chat by what was said in it. unicode61 folds Cyrillic case, which
-- LIKE and lower() do not.
CREATE VIRTUAL TABLE message_search USING fts5(
    content,
    content = 'messages',
    content_rowid = 'seq',
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO message_search (rowid, content) SELECT seq, content FROM messages;

-- The index holds no text of its own, so it is told of every change. A chat
-- or account deleted takes its messages by cascade, which fires these too.
CREATE TRIGGER messages_indexed AFTER INSERT ON messages BEGIN
    INSERT INTO message_search (rowid, content) VALUES (new.seq, new.content);
END;
CREATE TRIGGER messages_unindexed AFTER DELETE ON messages BEGIN
    INSERT INTO message_search (message_search, rowid, content)
        VALUES ('delete', old.seq, old.content);
END;
CREATE TRIGGER messages_reindexed AFTER UPDATE OF content ON messages BEGIN
    INSERT INTO message_search (message_search, rowid, content)
        VALUES ('delete', old.seq, old.content);
    INSERT INTO message_search (rowid, content) VALUES (new.seq, new.content);
END;

-- Titles keep a copy: chats have no integer key for an index to point at.
CREATE VIRTUAL TABLE chat_title_search USING fts5(
    title,
    chat_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO chat_title_search (title, chat_id) SELECT title, id FROM chats;

CREATE TRIGGER chats_titled AFTER INSERT ON chats BEGIN
    INSERT INTO chat_title_search (title, chat_id) VALUES (new.title, new.id);
END;
CREATE TRIGGER chats_retitled AFTER UPDATE OF title ON chats BEGIN
    DELETE FROM chat_title_search WHERE chat_id = old.id;
    INSERT INTO chat_title_search (title, chat_id) VALUES (new.title, new.id);
END;
CREATE TRIGGER chats_untitled AFTER DELETE ON chats BEGIN
    DELETE FROM chat_title_search WHERE chat_id = old.id;
END;

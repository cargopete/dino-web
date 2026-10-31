-- The last message a saved model history covers. Anything after it is added
-- back as plain text, so a stopped or failed reply stays in the conversation.
ALTER TABLE chat_state ADD COLUMN through_seq INTEGER NOT NULL DEFAULT 0;

-- Until now a history was saved only when a reply finished.
UPDATE chat_state SET through_seq = coalesce(
    (SELECT max(m.seq) FROM traces t JOIN messages m ON m.id = t.assistant_message_id
     WHERE m.chat_id = chat_state.chat_id AND json_extract(t.trace, '$.ending') = 'finished'),
    (SELECT max(seq) FROM messages WHERE chat_id = chat_state.chat_id),
    0
);

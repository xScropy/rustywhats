-- Counting the links of a long chat must not read all of its messages.
CREATE INDEX messages_links ON messages (chat_id, time, id) WHERE kind = 0 AND instr(text, '.') > 0;

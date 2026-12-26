-- The card under a link: the page's title and a line about it.
ALTER TABLE messages ADD COLUMN title TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN detail TEXT NOT NULL DEFAULT '';

-- Media is a small part of a chat; this finds it without reading the rest.
CREATE INDEX messages_media ON messages (chat_id, time, id) WHERE kind <> 0;

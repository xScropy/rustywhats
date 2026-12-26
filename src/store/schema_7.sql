-- Tells one sticker from another, so each is offered once.
ALTER TABLE messages ADD COLUMN hash TEXT NOT NULL DEFAULT '';
CREATE INDEX messages_stickers ON messages (hash, time) WHERE kind = 6;

CREATE TABLE favorite_stickers (
    hash  TEXT PRIMARY KEY,
    added INTEGER NOT NULL
) WITHOUT ROWID;

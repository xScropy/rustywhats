ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0;

-- When each person received, read and played your messages. Zero: not yet.
CREATE TABLE receipts (
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    remote_id TEXT    NOT NULL,
    person    TEXT    NOT NULL,
    delivered INTEGER NOT NULL DEFAULT 0,
    read      INTEGER NOT NULL DEFAULT 0,
    played    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_id, remote_id, person)
) WITHOUT ROWID;
CREATE INDEX receipts_person ON receipts (person);

-- People in a group, without you, as last heard from WhatsApp.
CREATE TABLE members (
    chat_id INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    person  TEXT    NOT NULL,
    PRIMARY KEY (chat_id, person)
) WITHOUT ROWID;
CREATE INDEX members_person ON members (person);

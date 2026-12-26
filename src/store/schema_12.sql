-- What was being written in each chat, and what else a chat has.
ALTER TABLE chats ADD COLUMN draft TEXT NOT NULL DEFAULT '';
-- Seconds after which new messages disappear; 0 when they stay.
ALTER TABLE chats ADD COLUMN lasts INTEGER NOT NULL DEFAULT 0;

-- When a message disappears; 0 when it stays.
ALTER TABLE messages ADD COLUMN expires INTEGER NOT NULL DEFAULT 0;
-- 1: to be seen once, 2: seen, 3: can be seen on the phone only.
ALTER TABLE messages ADD COLUMN once INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;
-- The content of a contact, place or poll, one part to a line.
ALTER TABLE messages ADD COLUMN extra TEXT NOT NULL DEFAULT '';
CREATE INDEX messages_expires ON messages (expires) WHERE expires > 0;
CREATE INDEX messages_starred ON messages (time DESC) WHERE starred = 1;

-- Messages kept at the top of a chat, until a moment.
CREATE TABLE pins (
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    remote_id TEXT    NOT NULL,
    until     INTEGER NOT NULL,
    PRIMARY KEY (chat_id, remote_id)
) WITHOUT ROWID;

-- The latest vote of each person; choices are places in the poll's list.
CREATE TABLE poll_votes (
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    remote_id TEXT    NOT NULL,
    voter     TEXT    NOT NULL,
    choices   TEXT    NOT NULL,
    time      INTEGER NOT NULL,
    PRIMARY KEY (chat_id, remote_id, voter)
) WITHOUT ROWID;

CREATE TABLE blocked (jid TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE favorite_chats (jid TEXT PRIMARY KEY, place INTEGER NOT NULL) WITHOUT ROWID;
ALTER TABLE members ADD COLUMN admin INTEGER NOT NULL DEFAULT 0;
-- What you may do in a group, one bit each; 0 until known.
ALTER TABLE chats ADD COLUMN rights INTEGER NOT NULL DEFAULT 0;

-- Chats put together under a name of yours, on this computer only.
CREATE TABLE folders (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE folder_chats (
    folder_id INTEGER NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    PRIMARY KEY (folder_id, chat_id)
) WITHOUT ROWID;

-- Messages to be reminded of, on this computer only.
CREATE TABLE reminders (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    time       INTEGER NOT NULL
);

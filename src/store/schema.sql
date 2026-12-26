CREATE TABLE chats (
    id           INTEGER PRIMARY KEY,
    jid          TEXT    NOT NULL UNIQUE,
    name         TEXT    NOT NULL,
    is_group     INTEGER NOT NULL DEFAULT 0,
    pinned       INTEGER NOT NULL DEFAULT 0,
    archived     INTEGER NOT NULL DEFAULT 0,
    muted_until  INTEGER NOT NULL DEFAULT 0,
    unread       INTEGER NOT NULL DEFAULT 0,
    -- Copied from the newest message so the chat list needs no join.
    last_time    INTEGER NOT NULL DEFAULT 0,
    last_text    TEXT    NOT NULL DEFAULT '',
    last_outgoing INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX chats_order ON chats (archived, pinned DESC, last_time DESC);

CREATE TABLE messages (
    id        INTEGER PRIMARY KEY,
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    sender    TEXT    NOT NULL,
    remote_id TEXT    NOT NULL,
    time      INTEGER NOT NULL,
    outgoing  INTEGER NOT NULL,
    status    INTEGER NOT NULL,
    text      TEXT    NOT NULL,
    -- WhatsApp may deliver a message twice; ids are unique per chat and sender.
    UNIQUE (chat_id, sender, remote_id)
);
CREATE INDEX messages_page ON messages (chat_id, time, id);

-- Holds folded text only; the original stays in messages.
CREATE VIRTUAL TABLE messages_search USING fts5 (
    text, content = '', contentless_delete = 1, tokenize = 'unicode61'
);

-- Messages waiting to be sent. A row leaves only once the server accepts it.
CREATE TABLE outbox (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    attempts   INTEGER NOT NULL DEFAULT 0,
    next_try   INTEGER NOT NULL DEFAULT 0
);

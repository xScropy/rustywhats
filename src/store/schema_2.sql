-- What a message is; see Kind. Media keeps its encoded description, which
-- holds the keys needed to download it later.
ALTER TABLE messages ADD COLUMN kind INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN payload BLOB;
CREATE INDEX messages_remote ON messages (chat_id, remote_id);

CREATE TABLE contacts (
    jid        TEXT PRIMARY KEY,
    -- The name in your address book, and the one they chose for themselves.
    saved_name TEXT NOT NULL DEFAULT '',
    push_name  TEXT NOT NULL DEFAULT ''
) WITHOUT ROWID;

-- WhatsApp names one person by phone number or by private id. Everything is
-- filed under the phone number once it is known.
CREATE TABLE aliases (
    alias TEXT PRIMARY KEY,
    jid   TEXT NOT NULL
) WITHOUT ROWID;

-- History as received, kept until it has been read into the tables above, so
-- a crash part-way cannot lose any. WhatsApp sends each part only once.
CREATE TABLE history_parts (
    id   INTEGER PRIMARY KEY,
    data BLOB NOT NULL
);

CREATE TABLE settings (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- Statuses are messages in one hidden chat. A text status has a ground colour.
ALTER TABLE messages ADD COLUMN tint INTEGER NOT NULL DEFAULT 0;

-- Who a status of yours goes to, kept until it has been sent and for deleting it.
CREATE TABLE status_posts (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    audience   TEXT NOT NULL,
    people     TEXT NOT NULL
);

-- Messages to send later.
CREATE TABLE scheduled (
    id        INTEGER PRIMARY KEY,
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    text      TEXT    NOT NULL,
    send_at   INTEGER NOT NULL,
    state     INTEGER NOT NULL,
    -- Set for a message WhatsApp itself is holding.
    remote_id TEXT    NOT NULL DEFAULT '',
    reveal_id TEXT    NOT NULL DEFAULT ''
);

-- Scheduled messages that arrived locked, waiting for their key.
CREATE TABLE sealed (
    reveal_id TEXT PRIMARY KEY,
    chat      TEXT    NOT NULL,
    sender    TEXT    NOT NULL,
    push_name TEXT    NOT NULL,
    remote_id TEXT    NOT NULL,
    outgoing  INTEGER NOT NULL,
    payload   BLOB    NOT NULL,
    -- Only for one of your own, scheduled on another device.
    key       BLOB
) WITHOUT ROWID;

ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
-- The message this one replies to, copied because it may not be stored here.
ALTER TABLE messages ADD COLUMN quoted_id TEXT;
ALTER TABLE messages ADD COLUMN quoted_sender TEXT;
ALTER TABLE messages ADD COLUMN quoted_text TEXT;
-- Small preview of a photo or video, and the full file once downloaded.
ALTER TABLE messages ADD COLUMN thumb BLOB;
ALTER TABLE messages ADD COLUMN file TEXT;
-- What the window needs to draw media before it is downloaded.
ALTER TABLE messages ADD COLUMN seconds INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN width INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN height INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN waveform BLOB;

ALTER TABLE contacts ADD COLUMN username TEXT NOT NULL DEFAULT '';
ALTER TABLE contacts ADD COLUMN about TEXT NOT NULL DEFAULT '';

-- One reaction per person per message. The message may arrive later.
CREATE TABLE reactions (
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    remote_id TEXT    NOT NULL,
    sender    TEXT    NOT NULL,
    emoji     TEXT    NOT NULL,
    time      INTEGER NOT NULL,
    PRIMARY KEY (chat_id, remote_id, sender)
) WITHOUT ROWID;

-- Profile pictures. No data means "asked, and there is none to show".
CREATE TABLE pictures (
    jid        TEXT PRIMARY KEY,
    picture_id TEXT    NOT NULL DEFAULT '',
    checked    INTEGER NOT NULL,
    data       BLOB
);

-- Joining a person's two addresses looks messages up by sender.
CREATE INDEX messages_sender ON messages (sender);
CREATE INDEX messages_quoted_sender ON messages (quoted_sender) WHERE quoted_sender IS NOT NULL;
CREATE INDEX reactions_sender ON reactions (sender);

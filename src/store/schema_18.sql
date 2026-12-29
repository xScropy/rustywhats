-- Labels, on whole chats and on single messages (remote_id is '' for a chat).
CREATE TABLE labels (
    key INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    color INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE labelled (
    label TEXT NOT NULL,
    chat TEXT NOT NULL,
    remote_id TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (label, chat, remote_id)
) WITHOUT ROWID;
CREATE INDEX labelled_place ON labelled (chat, remote_id);

CREATE TABLE quick_replies (id TEXT PRIMARY KEY, shortcut TEXT NOT NULL, text TEXT NOT NULL) WITHOUT ROWID;

-- The community a group belongs to, and whether it is where that one's
-- admins write to everybody.
ALTER TABLE chats ADD COLUMN community TEXT NOT NULL DEFAULT '';
ALTER TABLE chats ADD COLUMN announcements INTEGER NOT NULL DEFAULT 0;

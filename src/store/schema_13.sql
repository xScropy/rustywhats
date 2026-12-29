-- Who put a status of yours into their own. Goes with the status.
CREATE TABLE reshares (
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    remote_id TEXT    NOT NULL,
    person    TEXT    NOT NULL,
    time      INTEGER NOT NULL,
    PRIMARY KEY (chat_id, remote_id, person)
) WITHOUT ROWID;

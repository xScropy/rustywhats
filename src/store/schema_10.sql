CREATE TABLE calls (
    id       TEXT PRIMARY KEY,
    jid      TEXT    NOT NULL,
    incoming INTEGER NOT NULL,
    video    INTEGER NOT NULL,
    time     INTEGER NOT NULL,
    seconds  INTEGER NOT NULL DEFAULT 0,
    outcome  INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX calls_time ON calls (time DESC);

-- Where reading stopped in a chat, further up than its end; 0 for the end.
ALTER TABLE chats ADD COLUMN place_time INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN place_id INTEGER NOT NULL DEFAULT 0;

-- What you want to remember about someone, on this computer only.
CREATE TABLE notes (jid TEXT PRIMARY KEY, text TEXT NOT NULL) WITHOUT ROWID;

ALTER TABLE folders ADD COLUMN place INTEGER NOT NULL DEFAULT 0;
ALTER TABLE folders ADD COLUMN icon TEXT NOT NULL DEFAULT '';
-- Which chats come in by themselves, one bit for each reason, and a word
-- that their name must hold.
ALTER TABLE folders ADD COLUMN rules INTEGER NOT NULL DEFAULT 0;
ALTER TABLE folders ADD COLUMN word TEXT NOT NULL DEFAULT '';
UPDATE folders SET place = id;

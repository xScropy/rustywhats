-- A document's own name, and the size of any file, known before downloading.
ALTER TABLE messages ADD COLUMN name TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN size INTEGER NOT NULL DEFAULT 0;

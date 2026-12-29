-- Days after which a scheduled message goes again; 0 for only once.
ALTER TABLE scheduled ADD COLUMN repeat INTEGER NOT NULL DEFAULT 0;

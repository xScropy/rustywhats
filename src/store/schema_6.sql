-- Addresses named with "@" in a message, one per line, as WhatsApp gave them.
ALTER TABLE messages ADD COLUMN mentions TEXT NOT NULL DEFAULT '';

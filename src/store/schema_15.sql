-- What a group says about itself, and what its members may do, one bit each.
ALTER TABLE chats ADD COLUMN description TEXT NOT NULL DEFAULT '';
ALTER TABLE chats ADD COLUMN rules INTEGER NOT NULL DEFAULT 0;

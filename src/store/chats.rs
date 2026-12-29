//! What you decide about a chat: pinned, muted, put away, a favourite,
//! unread, blocked. Your phone decides the same things.

use rusqlite::params;

use super::sync::{canonical, find_chat};
use super::{Connection, Result, Store};

/// As many as WhatsApp allows.
pub const MOST_PINNED: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatChange {
    Pinned(bool),
    Archived(bool),
    /// Until this moment; 0 for not muted, the largest number for always.
    MutedUntil(i64),
    Favorite(bool),
    Unread(bool),
    Blocked(bool),
    /// New messages disappear after so many seconds; 0 for never.
    Lasts(u32),
    /// Deletes the messages, except those with a star.
    Clear,
    /// Takes the chat out of the list with all that was in it.
    Delete,
}

impl Store {
    pub fn change_chat(&mut self, chat_id: i64, change: ChatChange) -> Result<()> {
        let jid = self.chat_jid(chat_id)?;
        let connection = &self.connection;
        let set = |column: &str, value: i64| {
            connection.execute(&format!("UPDATE chats SET {column} = ?2 WHERE id = ?1"), params![chat_id, value]).map(drop)
        };
        match change {
            ChatChange::Pinned(on) => set("pinned", on.into()),
            ChatChange::Archived(on) => {
                // A chat put away is not kept at the top as well.
                if on {
                    set("pinned", 0)?;
                }
                set("archived", on.into())
            }
            ChatChange::MutedUntil(time) => set("muted_until", time),
            ChatChange::Unread(false) => set("unread", 0),
            ChatChange::Unread(true) => {
                connection.execute("UPDATE chats SET unread = max(unread, 1) WHERE id = ?1", [chat_id]).map(drop)
            }
            ChatChange::Favorite(on) => {
                forget(connection, "favorite_chats", &jid)?;
                if on {
                    connection.execute(
                        "INSERT INTO favorite_chats SELECT ?1, coalesce(max(place), 0) + 1 FROM favorite_chats",
                        [jid],
                    )?;
                }
                Ok(())
            }
            ChatChange::Blocked(on) => self.set_blocked(&jid, on),
            ChatChange::Lasts(seconds) => set("lasts", seconds.into()),
            ChatChange::Clear => self.empty_chat(chat_id, false).map(drop),
            ChatChange::Delete => self.empty_chat(chat_id, true).map(drop),
        }
    }

    /// Deletes a chat's messages: all with the chat itself, or those without a
    /// star. Returns the files that no other message uses.
    pub fn empty_chat(&mut self, chat_id: i64, whole: bool) -> Result<Vec<String>> {
        let transaction = self.connection.transaction()?;
        let gone = "chat_id = ?1 AND (?2 OR starred = 0)";
        transaction.execute(
            &format!("DELETE FROM messages_search WHERE rowid IN (SELECT id FROM messages WHERE {gone})"),
            params![chat_id, whole],
        )?;
        let files: Vec<String> = transaction
            .prepare(&format!("DELETE FROM messages WHERE {gone} RETURNING file"))?
            .query_map(params![chat_id, whole], |row| row.get::<_, Option<String>>(0))?
            .filter_map(Result::transpose)
            .collect::<Result<_>>()?;
        if whole {
            transaction.execute("DELETE FROM chats WHERE id = ?1", [chat_id])?;
        } else {
            transaction.execute("UPDATE chats SET last_text = '', last_outgoing = 0, unread = 0 WHERE id = ?1", [chat_id])?;
        }
        // Forwarding does not copy a file, so another chat may still show it.
        let files = files
            .into_iter()
            .filter_map(|file| {
                let used = transaction.prepare_cached("SELECT 1 FROM messages WHERE file = ?1").and_then(|mut used| used.exists([&file]));
                used.map(|used| (!used).then_some(file)).transpose()
            })
            .collect::<Result<_>>()?;
        transaction.commit()?;
        Ok(files)
    }

    pub fn set_blocked(&mut self, jid: &str, on: bool) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        forget(&self.connection, "blocked", &jid)?;
        if on {
            self.connection.execute("INSERT INTO blocked VALUES (?1)", [jid])?;
        }
        Ok(())
    }

    /// Replaces the list of blocked people.
    pub fn set_all_blocked(&mut self, people: &[String]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM blocked", [])?;
        for jid in people {
            let jid = canonical(&transaction, jid)?;
            transaction.execute("INSERT OR IGNORE INTO blocked VALUES (?1)", [jid])?;
        }
        transaction.commit()
    }

    pub fn is_blocked(&self, jid: &str) -> Result<bool> {
        let jid = canonical(&self.connection, jid)?;
        self.connection.query_row("SELECT EXISTS (SELECT 1 FROM blocked WHERE jid = ?1)", [jid], |row| row.get(0))
    }

    /// Replaces the favourite chats, in this order.
    pub fn set_favorite_chats(&mut self, chats: &[String]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM favorite_chats", [])?;
        for (place, jid) in chats.iter().enumerate() {
            let jid = canonical(&transaction, jid)?;
            transaction.execute("INSERT OR IGNORE INTO favorite_chats VALUES (?1, ?2)", params![jid, place as i64])?;
        }
        transaction.commit()
    }

    pub fn favorite_chats(&self) -> Result<Vec<String>> {
        let mut found = self.connection.prepare_cached("SELECT jid FROM favorite_chats ORDER BY place")?;
        found.query_map([], |row| row.get(0))?.collect()
    }

    /// Stars a message or takes the star away; one not kept here is passed by.
    pub fn star(&mut self, chat: &str, remote_id: &str, on: bool) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        if let Some(chat_id) = find_chat(&self.connection, &chat)? {
            self.connection.execute(
                "UPDATE messages SET starred = ?3 WHERE chat_id = ?1 AND remote_id = ?2",
                params![chat_id, remote_id, on],
            )?;
        }
        Ok(())
    }

    /// Keeps a message at the top of its chat, or stops that.
    pub fn pin_message(&mut self, chat: &str, remote_id: &str, on: bool, until: i64) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let Some(chat_id) = find_chat(&self.connection, &chat)? else { return Ok(()) };
        if on {
            self.connection
                .execute("INSERT OR REPLACE INTO pins VALUES (?1, ?2, ?3)", params![chat_id, remote_id, until])
                .map(drop)
        } else {
            self.connection
                .execute("DELETE FROM pins WHERE chat_id = ?1 AND remote_id = ?2", params![chat_id, remote_id])
                .map(drop)
        }
    }
}

fn forget(connection: &Connection, table: &str, jid: &str) -> Result<()> {
    connection.execute(&format!("DELETE FROM {table} WHERE jid = ?1"), [jid]).map(drop)
}

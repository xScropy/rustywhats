//! What only RustyWhats knows: folders of chats, and messages to be reminded of.

use rusqlite::params;

use super::{Chat, Cursor, Result, Store};
use crate::text::direction::normalize_for_search;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub name: String,
    pub chats: Vec<i64>,
    /// The symbol before its name; empty for the usual one.
    pub icon: String,
    pub rules: Rules,
    /// A word in the names of chats that come in by themselves.
    pub word: String,
}

/// A reason for a chat to be in a folder without being put there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Groups,
    People,
    Unread,
    Favorites,
}

/// Which reasons are on, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules(i64);

impl Rules {
    pub fn has(self, reason: Reason) -> bool {
        self.0 >> reason as i64 & 1 == 1
    }

    pub fn turned(self, reason: Reason) -> Self {
        Self(self.0 ^ 1 << reason as i64)
    }
}

impl Folder {
    pub fn holds(&self, chat: &Chat) -> bool {
        let fits = |(reason, is_so): (Reason, bool)| is_so && self.rules.has(reason);
        let reasons = [
            (Reason::Groups, chat.is_group),
            (Reason::People, !chat.is_group),
            (Reason::Unread, chat.unread > 0),
            (Reason::Favorites, chat.favorite),
        ];
        // What was put away stays away, unless it was put here by hand.
        let by_itself = || {
            let named = !self.word.is_empty() && normalize_for_search(&chat.name).contains(&normalize_for_search(&self.word));
            !chat.archived && (named || reasons.into_iter().any(fits))
        };
        self.chats.contains(&chat.id) || by_itself()
    }
}

/// A message whose time to be shown again has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reminder {
    pub chat_id: i64,
    pub at: Cursor,
    pub chat: String,
    pub text: String,
}

impl Store {
    pub fn folders(&self) -> Result<Vec<Folder>> {
        let mut all = self.connection.prepare_cached("SELECT id, name, icon, rules, word FROM folders ORDER BY place, id")?;
        let mut chats = self.connection.prepare_cached("SELECT chat_id FROM folder_chats WHERE folder_id = ?1")?;
        let folder = |row: &rusqlite::Row| {
            Ok(Folder { id: row.get(0)?, name: row.get(1)?, chats: Vec::new(), icon: row.get(2)?, rules: Rules(row.get(3)?), word: row.get(4)? })
        };
        let folders: Vec<Folder> = all.query_map([], folder)?.collect::<Result<_>>()?;
        let with_chats = |folder: Folder| {
            let chats = chats.query_map([folder.id], |row| row.get(0))?.collect::<Result<_>>()?;
            Ok(Folder { chats, ..folder })
        };
        folders.into_iter().map(with_chats).collect()
    }

    pub fn add_folder(&mut self, name: &str) -> Result<i64> {
        self.connection.execute("INSERT INTO folders (name, place) SELECT ?1, coalesce(max(place), 0) + 1 FROM folders", [name])?;
        Ok(self.connection.last_insert_rowid())
    }

    pub fn rename_folder(&mut self, id: i64, name: &str) -> Result<()> {
        self.connection.execute("UPDATE folders SET name = ?2 WHERE id = ?1", params![id, name]).map(drop)
    }

    pub fn set_folder_icon(&mut self, id: i64, icon: &str) -> Result<()> {
        self.connection.execute("UPDATE folders SET icon = ?2 WHERE id = ?1", params![id, icon]).map(drop)
    }

    pub fn set_folder_rules(&mut self, id: i64, rules: Rules, word: &str) -> Result<()> {
        self.connection.execute("UPDATE folders SET rules = ?2, word = ?3 WHERE id = ?1", params![id, rules.0, word]).map(drop)
    }

    /// Puts the folders in this order.
    pub fn order_folders(&mut self, ids: &[i64]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (place, id) in ids.iter().enumerate() {
            transaction.execute("UPDATE folders SET place = ?2 WHERE id = ?1", params![id, place as i64])?;
        }
        transaction.commit()
    }

    /// The chats in it stay where they are.
    pub fn delete_folder(&mut self, id: i64) -> Result<()> {
        self.connection.execute("DELETE FROM folders WHERE id = ?1", [id]).map(drop)
    }

    pub fn put_in_folder(&mut self, id: i64, chat_id: i64, on: bool) -> Result<()> {
        let change = if on {
            "INSERT OR IGNORE INTO folder_chats VALUES (?1, ?2)"
        } else {
            "DELETE FROM folder_chats WHERE folder_id = ?1 AND chat_id = ?2"
        };
        self.connection.execute(change, params![id, chat_id]).map(drop)
    }

    /// Notes when to be reminded of a message; 0 for no longer.
    pub fn remind(&mut self, message_id: i64, time: i64) -> Result<()> {
        self.connection.execute("DELETE FROM reminders WHERE message_id = ?1", [message_id])?;
        if time > 0 {
            self.connection.execute("INSERT INTO reminders VALUES (?1, ?2)", [message_id, time])?;
        }
        Ok(())
    }

    /// The reminders whose time has come, which are then done with.
    pub fn due_reminders(&mut self, now: i64) -> Result<Vec<Reminder>> {
        let transaction = self.connection.transaction()?;
        let due = transaction
            .prepare_cached(
                "SELECT m.chat_id, m.time, m.id, c.name, m.text, m.kind FROM reminders r
                 JOIN messages m ON m.id = r.message_id JOIN chats c ON c.id = m.chat_id
                 WHERE r.time <= ?1 ORDER BY r.time",
            )?
            .query_map([now], |row| {
                let (text, kind): (String, i64) = (row.get(4)?, row.get(5)?);
                let text = if text.is_empty() { super::Kind::from_column(kind).label().to_owned() } else { text };
                Ok(Reminder { chat_id: row.get(0)?, at: Cursor { time: row.get(1)?, id: row.get(2)? }, chat: row.get(3)?, text })
            })?
            .collect::<Result<_>>()?;
        transaction.execute("DELETE FROM reminders WHERE time <= ?1", [now])?;
        transaction.commit()?;
        Ok(due)
    }

    /// Where a message of this chat is, by its id on WhatsApp.
    pub fn place_of(&self, chat_id: i64, remote_id: &str) -> Result<Option<Cursor>> {
        let mut found = self.connection.prepare_cached("SELECT time, id FROM messages WHERE chat_id = ?1 AND remote_id = ?2 LIMIT 1")?;
        let mut rows = found.query_map(params![chat_id, remote_id], |row| Ok(Cursor { time: row.get(0)?, id: row.get(1)? }))?;
        rows.next().transpose()
    }
}

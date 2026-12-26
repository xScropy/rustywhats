//! What only RustyWhats knows: folders of chats, and messages to be reminded of.

use rusqlite::params;

use super::{Cursor, Result, Store};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub name: String,
    pub chats: Vec<i64>,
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
        let mut all = self.connection.prepare_cached("SELECT id, name FROM folders ORDER BY id")?;
        let mut chats = self.connection.prepare_cached("SELECT chat_id FROM folder_chats WHERE folder_id = ?1")?;
        let names: Vec<(i64, String)> = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_>>()?;
        let with_chats = |(id, name): (i64, String)| {
            let chats = chats.query_map([id], |row| row.get(0))?.collect::<Result<_>>()?;
            Ok(Folder { id, name, chats })
        };
        names.into_iter().map(with_chats).collect()
    }

    pub fn add_folder(&mut self, name: &str) -> Result<i64> {
        self.connection.execute("INSERT INTO folders (name) VALUES (?1)", [name])?;
        Ok(self.connection.last_insert_rowid())
    }

    pub fn rename_folder(&mut self, id: i64, name: &str) -> Result<()> {
        self.connection.execute("UPDATE folders SET name = ?2 WHERE id = ?1", params![id, name]).map(drop)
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

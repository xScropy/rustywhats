//! New messages worth telling the user about.

use rusqlite::params;

use super::sync::{Incoming, fallback_name};
use super::{Kind, Result, Store, name_numbers, preview_text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub chat_id: i64,
    pub jid: String,
    pub title: String,
    /// Who wrote it, in a group.
    pub sender: Option<String>,
    pub text: String,
}

impl Store {
    /// Saves a batch like [`Store::save_incoming`], and returns the new
    /// messages from chats that are neither muted nor archived.
    pub fn save_with_news(&mut self, batch: &[Incoming], now: i64) -> Result<Vec<News>> {
        let last: i64 = self.connection.query_row("SELECT coalesce(max(id), 0) FROM messages", [], |row| row.get(0))?;
        self.save_incoming(batch)?;
        let mut news: Vec<News> = self
            .connection
            .prepare_cached(
                "SELECT c.id, c.jid, c.name, c.is_group, m.sender, m.kind, m.text,
                     (SELECT coalesce(nullif(saved_name, ''), push_name) FROM contacts WHERE jid = m.sender)
                 FROM messages m JOIN chats c ON c.id = m.chat_id
                 WHERE m.id > ?1 AND m.outgoing = 0 AND c.unread > 0 AND c.archived = 0 AND c.muted_until <= ?2
                 ORDER BY m.id",
            )?
            .query_map(params![last, now], |row| {
                let sender: String = row.get(4)?;
                let name: Option<String> = row.get(7)?;
                let name = name.filter(|name| !name.is_empty()).unwrap_or_else(|| fallback_name(&sender));
                Ok(News {
                    chat_id: row.get(0)?,
                    jid: row.get(1)?,
                    title: row.get(2)?,
                    sender: row.get::<_, bool>(3)?.then_some(name),
                    text: preview_text(Kind::from_column(row.get(5)?), &row.get::<_, String>(6)?),
                })
            })?
            .collect::<Result<_>>()?;
        for item in &mut news {
            item.text = name_numbers(&self.connection, &item.text)?;
        }
        Ok(news)
    }

    /// Removes everything of this account, and what it left in the file.
    pub fn wipe(&mut self) -> Result<()> {
        self.clear()?;
        self.connection.execute_batch(
            "DELETE FROM favorite_stickers;
             DELETE FROM settings WHERE name IN ('account', 'media_details');
             VACUUM;
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
    }
}

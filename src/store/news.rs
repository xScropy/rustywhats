//! New messages worth telling the user about.

use rusqlite::{OptionalExtension, params};

use super::sync::{Incoming, canonical, fallback_name};
use super::{Kind, Result, Store, name_numbers, preview_text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub chat_id: i64,
    pub jid: String,
    pub title: String,
    /// Who wrote it, in a group.
    pub sender: Option<String>,
    pub text: String,
    /// A reaction to something of yours, rather than a message.
    pub reaction: bool,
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
                    reaction: false,
                })
            })?
            .collect::<Result<_>>()?;
        for item in &mut news {
            item.text = name_numbers(&self.connection, &item.text)?;
        }
        Ok(news)
    }

    /// A reaction about to be kept, if it is a new one to a message or status
    /// of yours whose chat is neither muted nor archived.
    pub fn reaction_news(
        &self,
        chat: &str,
        remote_id: &str,
        sender: &str,
        emoji: &str,
        time: i64,
        now: i64,
    ) -> Result<Option<News>> {
        if sender == "me" || emoji.is_empty() {
            return Ok(None);
        }
        let (chat, sender) = (canonical(&self.connection, chat)?, canonical(&self.connection, sender)?);
        let found = self
            .connection
            .prepare_cached(
                "SELECT c.id, c.name, c.is_group, m.kind, m.text FROM messages m JOIN chats c ON c.id = m.chat_id
                 WHERE c.jid = ?1 AND m.remote_id = ?2 AND m.outgoing = 1 AND m.deleted = 0
                   AND c.archived = 0 AND c.muted_until <= ?5
                   AND NOT EXISTS (SELECT 1 FROM reactions r WHERE r.chat_id = c.id AND r.remote_id = ?2
                       AND r.sender = ?3 AND r.time >= ?4)",
            )?
            .query_row(params![chat, remote_id, sender, time, now], |row| {
                let text = preview_text(Kind::from_column(row.get(3)?), &row.get::<_, String>(4)?);
                Ok((row.get(0)?, row.get::<_, String>(1)?, row.get::<_, bool>(2)?, text))
            })
            .optional()?;
        let Some((chat_id, title, is_group, text)) = found else { return Ok(None) };
        let name = self.person(&sender)?.name();
        let is_status = chat == super::statuses::CHAT;
        let text = match is_status {
            true => format!("Reacted {emoji} to your status"),
            false => format!("Reacted {emoji} to: {}", name_numbers(&self.connection, &text)?),
        };
        Ok(Some(News {
            chat_id,
            jid: if is_group { chat } else { sender },
            title: if is_status { name.clone() } else { title },
            sender: is_group.then_some(name),
            text,
            reaction: true,
        }))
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

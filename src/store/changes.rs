//! Changes to messages already stored: reactions, edits, deletions, files.

use rusqlite::{Connection, OptionalExtension, params};

use super::sync::{canonical, find_chat};
use super::{Kind, Media, Quote, Reaction, Result, Store, preview_text};
use crate::text::direction::normalize_for_search;

pub const DELETED: &str = "This message was deleted";

/// What the network layer needs to act on a stored message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub chat: String,
    pub remote_id: String,
    pub sender: String,
    pub outgoing: bool,
    pub time: i64,
    pub text: String,
    pub kind: Kind,
    pub payload: Option<Vec<u8>>,
    pub file: Option<String>,
    pub quote: Option<Quote>,
    pub forwarded: bool,
    pub mentions: Vec<String>,
}

impl Store {
    pub fn target(&self, message_id: i64) -> Result<Target> {
        self.connection.query_row(
            "SELECT c.jid, m.remote_id, m.sender, m.outgoing, m.time, m.text, m.kind, m.payload, m.file,
                 m.quoted_id, m.quoted_sender, m.quoted_text, m.forwarded, m.mentions
             FROM messages m JOIN chats c ON c.id = m.chat_id WHERE m.id = ?1",
            [message_id],
            |row| {
                Ok(Target {
                    chat: row.get(0)?,
                    remote_id: row.get(1)?,
                    sender: row.get(2)?,
                    outgoing: row.get(3)?,
                    time: row.get(4)?,
                    text: row.get(5)?,
                    kind: Kind::from_column(row.get(6)?),
                    payload: row.get(7)?,
                    file: row.get(8)?,
                    quote: match row.get::<_, Option<String>>(9)? {
                        Some(remote_id) => Some(Quote {
                            remote_id,
                            sender: row.get(10)?,
                            sender_name: String::new(),
                            text: row.get(11)?,
                        }),
                        None => None,
                    },
                    forwarded: row.get(12)?,
                    mentions: row.get::<_, String>(13)?.lines().map(str::to_owned).collect(),
                })
            },
        )
    }

    /// The last message of a chat.
    pub fn newest_target(&self, chat_id: i64) -> Result<Option<Target>> {
        let newest: Option<i64> = self
            .connection
            .query_row("SELECT id FROM messages WHERE chat_id = ?1 ORDER BY time DESC, id DESC LIMIT 1", [chat_id], |row| row.get(0))
            .optional()?;
        newest.map(|id| self.target(id)).transpose()
    }

    /// Records a reaction; an empty `emoji` takes it back. `sender` is "me"
    /// for your own. An older reaction never replaces a newer one.
    pub fn react(&mut self, chat: &str, remote_id: &str, sender: &str, emoji: &str, time: i64) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let sender = canonical(&self.connection, sender)?;
        let Some(chat_id) = find_chat(&self.connection, &chat)? else { return Ok(()) };
        // An emptied reaction stays as a row, so a late older one cannot return.
        self.connection
            .prepare_cached(
                "INSERT INTO reactions (chat_id, remote_id, sender, emoji, time) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO UPDATE SET emoji = excluded.emoji, time = excluded.time
                 WHERE excluded.time >= time",
            )?
            .execute(params![chat_id, remote_id, sender, emoji, time])?;
        Ok(())
    }

    /// Replaces a message's text, if `sender` wrote it.
    pub fn edit(&mut self, chat: &str, remote_id: &str, sender: &str, text: &str) -> Result<bool> {
        let transaction = self.connection.transaction()?;
        let found = find_message(&transaction, chat, remote_id)?;
        let sender = canonical(&transaction, sender)?;
        let Some(found) = found.filter(|found| found.sender == sender && !found.deleted) else {
            return Ok(false);
        };
        transaction.execute("UPDATE messages SET text = ?2, edited = 1 WHERE id = ?1", params![found.id, text])?;
        replace_search_text(&transaction, found.id, text)?;
        refresh_preview(&transaction, &found, &preview_text(found.kind, text))?;
        transaction.commit()?;
        Ok(true)
    }

    /// Empties a message its sender, or a group admin, deleted for everyone.
    pub fn revoke(&mut self, chat: &str, remote_id: &str, sender: &str) -> Result<bool> {
        let transaction = self.connection.transaction()?;
        let sender = canonical(&transaction, sender)?;
        let is_group = chat.ends_with("@g.us");
        let Some(found) = find_message(&transaction, chat, remote_id)?
            .filter(|found| found.sender == sender || is_group)
        else {
            return Ok(false);
        };
        transaction.execute(
            "UPDATE messages SET deleted = 1, text = '', kind = 0, payload = NULL, thumb = NULL,
                 file = NULL, quoted_id = NULL, quoted_sender = NULL, quoted_text = NULL
             WHERE id = ?1",
            [found.id],
        )?;
        transaction.execute("DELETE FROM messages_search WHERE rowid = ?1", [found.id])?;
        refresh_preview(&transaction, &found, DELETED)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Removes a message from this computer only.
    pub fn delete_message(&mut self, message_id: i64) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let chat_id: Option<i64> = transaction
            .query_row("DELETE FROM messages WHERE id = ?1 RETURNING chat_id", [message_id], |row| row.get(0))
            .optional()?;
        transaction.execute("DELETE FROM messages_search WHERE rowid = ?1", [message_id])?;
        if let Some(chat_id) = chat_id {
            let newest = transaction
                .query_row(
                    "SELECT kind, text, deleted, outgoing FROM messages WHERE chat_id = ?1
                     ORDER BY time DESC, id DESC LIMIT 1",
                    [chat_id],
                    |row| {
                        let text = match row.get(2)? {
                            true => DELETED.to_owned(),
                            false => preview_text(Kind::from_column(row.get(0)?), &row.get::<_, String>(1)?),
                        };
                        Ok((text, row.get::<_, bool>(3)?))
                    },
                )
                .optional()?
                .unwrap_or_default();
            // The time stays, so the chat keeps its place in the list.
            transaction.execute(
                "UPDATE chats SET last_text = ?2, last_outgoing = ?3 WHERE id = ?1",
                params![chat_id, newest.0, newest.1],
            )?;
        }
        transaction.commit()
    }

    /// The quote to attach when replying to a stored message.
    pub fn quote_of(&self, message_id: i64) -> Result<Quote> {
        let target = self.target(message_id)?;
        let text = if target.text.is_empty() { target.kind.label().to_owned() } else { target.text };
        Ok(Quote { remote_id: target.remote_id, sender: target.sender, sender_name: String::new(), text })
    }

    pub fn set_file(&mut self, message_id: i64, file: &str) -> Result<()> {
        self.connection.execute("UPDATE messages SET file = ?2 WHERE id = ?1", params![message_id, file])?;
        Ok(())
    }

    pub fn set_hash(&mut self, message_id: i64, hash: &str) -> Result<()> {
        self.connection.execute("UPDATE messages SET hash = ?2 WHERE id = ?1", params![message_id, hash])?;
        Ok(())
    }

    pub fn thumb(&self, message_id: i64) -> Result<Option<Vec<u8>>> {
        self.connection
            .prepare_cached("SELECT thumb FROM messages WHERE id = ?1")?
            .query_row([message_id], |row| row.get(0))
            .optional()
            .map(Option::flatten)
    }

    pub fn set_payload(&mut self, message_id: i64, payload: &[u8]) -> Result<()> {
        self.connection.execute("UPDATE messages SET payload = ?2 WHERE id = ?1", params![message_id, payload])?;
        Ok(())
    }

    /// Media received before its details were kept: id and description.
    pub fn media_after(&self, after: i64, limit: u32) -> Result<Vec<(i64, Vec<u8>)>> {
        self.connection
            .prepare_cached(
                "SELECT id, payload FROM messages
                 WHERE id > ?1 AND kind IN (1, 2, 3, 4, 5, 6, 7, 8, 9) AND payload IS NOT NULL
                 ORDER BY id LIMIT ?2",
            )?
            .query_map(params![after, limit], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub fn set_media(&mut self, items: &[(i64, Option<Vec<u8>>, Media)]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (id, thumb, media) in items {
            transaction
                .prepare_cached(
                    "UPDATE messages SET thumb = coalesce(?2, thumb), seconds = ?3, width = ?4,
                         height = ?5, waveform = ?6, name = ?7, size = ?8, hash = ?9,
                         title = ?10, detail = ?11, extra = ?12, once = max(once, ?13) WHERE id = ?1",
                )?
                .execute(params![id, thumb, media.seconds, media.width, media.height, media.waveform, media.name, media.size as i64, media.hash, media.title, media.detail, media.extra, media.once])?;
        }
        transaction.commit()
    }

    /// Gives words to messages that were kept without any.
    pub fn set_texts(&mut self, items: &[(i64, String)]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (id, text) in items {
            transaction.execute("UPDATE messages SET text = ?2 WHERE id = ?1 AND text = ''", params![id, text])?;
            replace_search_text(&transaction, *id, text)?;
        }
        transaction.commit()
    }

    pub fn media(&self, message_id: i64) -> Result<Media> {
        self.connection.query_row(
            "SELECT seconds, width, height, waveform, name, size, hash, title, detail, tint, extra, once FROM messages WHERE id = ?1",
            [message_id],
            |row| {
                Ok(Media {
                    seconds: row.get(0)?,
                    width: row.get(1)?,
                    height: row.get(2)?,
                    waveform: row.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default(),
                    name: row.get(4)?,
                    size: row.get::<_, i64>(5)? as u64,
                    hash: row.get(6)?,
                    title: row.get(7)?,
                    detail: row.get(8)?,
                    tint: row.get(9)?,
                    extra: row.get(10)?,
                    once: row.get(11)?,
                    lasts: 0,
                })
            },
        )
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        self.connection
            .query_row("SELECT value FROM settings WHERE name = ?1", [name], |row| row.get(0))
            .optional()
    }

    /// The pictures behind messages, by chat; 0 stands for all.
    pub fn backgrounds(&self) -> Result<std::collections::HashMap<i64, String>> {
        self.connection
            .prepare("SELECT CAST(substr(name, 12) AS INTEGER), value FROM settings WHERE name LIKE 'background.%'")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<()> {
        self.connection
            .execute("INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)", [name, value])?;
        Ok(())
    }
}

/// Reactions to one message, most used first.
pub(super) fn reactions(connection: &Connection, chat_id: i64, remote_id: &str) -> Result<Vec<Reaction>> {
    connection
        .prepare_cached(
            "SELECT emoji, count(*), max(sender = 'me') FROM reactions
             WHERE chat_id = ?1 AND remote_id = ?2 AND emoji <> ''
             GROUP BY emoji ORDER BY count(*) DESC, min(time)",
        )?
        .query_map(params![chat_id, remote_id], |row| {
            Ok(Reaction { emoji: row.get(0)?, count: row.get(1)?, mine: row.get(2)? })
        })?
        .collect()
}

struct Found {
    id: i64,
    chat_id: i64,
    sender: String,
    kind: Kind,
    deleted: bool,
}

fn find_message(connection: &Connection, chat: &str, remote_id: &str) -> Result<Option<Found>> {
    let chat = canonical(connection, chat)?;
    let Some(chat_id) = find_chat(connection, &chat)? else { return Ok(None) };
    connection
        .prepare_cached("SELECT id, sender, kind, deleted FROM messages WHERE chat_id = ?1 AND remote_id = ?2")?
        .query_row(params![chat_id, remote_id], |row| {
            Ok(Found {
                id: row.get(0)?,
                chat_id,
                sender: row.get(1)?,
                kind: Kind::from_column(row.get(2)?),
                deleted: row.get(3)?,
            })
        })
        .optional()
}

fn replace_search_text(connection: &Connection, id: i64, text: &str) -> Result<()> {
    connection.execute("DELETE FROM messages_search WHERE rowid = ?1", [id])?;
    connection.execute(
        "INSERT INTO messages_search (rowid, text) VALUES (?1, ?2)",
        params![id, normalize_for_search(text)],
    )?;
    Ok(())
}

/// Updates the chat list only when the changed message is the newest one.
fn refresh_preview(connection: &Connection, found: &Found, text: &str) -> Result<()> {
    connection.execute(
        "UPDATE chats SET last_text = ?3 WHERE id = ?1 AND ?2 =
             (SELECT id FROM messages WHERE chat_id = ?1 ORDER BY time DESC, id DESC LIMIT 1)",
        params![found.chat_id, found.id, text],
    )?;
    Ok(())
}

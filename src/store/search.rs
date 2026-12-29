//! Looking for messages by words, type, writer and time.

use rusqlite::params;

use super::sync::canonical;
use super::{MESSAGE_COLUMNS, Message, Result, Store, search_expression};
use crate::text::links::first_web;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Type {
    #[default]
    Any,
    Photos,
    Videos,
    Voice,
    Files,
    Links,
}

/// What a message must be, besides holding the words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub kind: Type,
    /// Who wrote it; "me" for you.
    pub sender: Option<String>,
    /// From this moment on; 0 for any time.
    pub since: i64,
}

impl Wanted {
    pub fn is_any(&self) -> bool {
        *self == Self::default()
    }
}

impl Store {
    /// The newest messages that fit. Without words the rest decides alone.
    pub fn search_for(&self, query: &str, wanted: &Wanted, limit: u32) -> Result<Vec<Message>> {
        let words = search_expression(query);
        if wanted.is_any() {
            return self.search(query, limit);
        }
        if words.is_none() && !query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let kinds = match wanted.kind {
            Type::Any => "1",
            Type::Photos => "m.kind <> 0 AND m.kind = 1",
            Type::Videos => "m.kind <> 0 AND m.kind = 2",
            Type::Voice => "m.kind <> 0 AND m.kind IN (3, 4)",
            Type::Files => "m.kind <> 0 AND m.kind = 5",
            Type::Links => "m.kind = 0 AND instr(m.text, '.') > 0",
        };
        let sender = wanted.sender.as_deref().map(|jid| canonical(&self.connection, jid)).transpose()?;
        let words_fit = if words.is_some() { "m.id IN (SELECT rowid FROM messages_search WHERE messages_search MATCH ?1)" } else { "?1 IS NULL" };
        self.connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE {words_fit} AND {kinds} AND (?2 IS NULL OR m.sender = ?2) AND m.time >= ?3 AND m.deleted = 0 AND m.once = 0
                     AND m.chat_id NOT IN (SELECT id FROM chats WHERE jid IN ('status@broadcast', 'stickers@mirsal'))
                 ORDER BY m.time DESC, m.id DESC"
            ))?
            .query_map(params![words, sender, wanted.since], Message::from_row)?
            .filter(|message| wanted.kind != Type::Links || message.as_ref().map_or(true, |message| first_web(&message.text).is_some()))
            .take(limit as usize)
            .collect()
    }

    pub fn note(&self, jid: &str) -> Result<String> {
        let jid = canonical(&self.connection, jid)?;
        let mut note = self.connection.prepare_cached("SELECT text FROM notes WHERE jid = ?1")?;
        let mut rows = note.query_map([jid], |row| row.get(0))?;
        rows.next().unwrap_or_else(|| Ok(String::new()))
    }

    /// An empty one is forgotten.
    pub fn set_note(&mut self, jid: &str, text: &str) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.connection.execute("DELETE FROM notes WHERE jid = ?1", [&jid])?;
        if !text.is_empty() {
            self.connection.execute("INSERT INTO notes VALUES (?1, ?2)", [jid.as_str(), text])?;
        }
        Ok(())
    }

    /// The photo of this chat before or after a place.
    pub fn photo_beside(&self, chat_id: i64, at: super::Cursor, older: bool) -> Result<Option<Message>> {
        let (sign, order) = if older { ("<", "DESC") } else { (">", "ASC") };
        let mut found = self.connection.prepare_cached(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages m WHERE m.chat_id = ?1 AND m.kind <> 0 AND m.kind = 1 AND m.deleted = 0
             AND m.once = 0 AND (m.time, m.id) {sign} (?2, ?3) ORDER BY m.time {order}, m.id {order} LIMIT 1"
        ))?;
        found.query_map(params![chat_id, at.time, at.id], Message::from_row)?.next().transpose()
    }

    /// Where reading stopped; nothing when that was the end.
    pub fn reading_place(&self, chat_id: i64) -> Result<Option<super::Cursor>> {
        self.connection
            .prepare_cached(
                "SELECT m.time, m.id FROM chats c JOIN messages m ON m.id = c.place_id AND m.chat_id = c.id WHERE c.id = ?1",
            )?
            .query_map([chat_id], |row| Ok(super::Cursor { time: row.get(0)?, id: row.get(1)? }))?
            .next()
            .transpose()
    }

    pub fn set_reading_place(&mut self, chat_id: i64, at: Option<super::Cursor>) -> Result<()> {
        let (time, id) = at.map_or((0, 0), |at| (at.time, at.id));
        self.connection
            .prepare_cached("UPDATE chats SET place_time = ?2, place_id = ?3 WHERE id = ?1 AND place_id <> ?3")?
            .execute(params![chat_id, time, id])?;
        Ok(())
    }
}

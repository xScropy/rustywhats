//! What was shared in a chat, sorted by type.

use rusqlite::{OptionalExtension, params};

use super::{Cursor, MESSAGE_COLUMNS, Message, Result, Store, search_expression};
use crate::text::links::first_web;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Pictures,
    Voice,
    Files,
    Links,
    Stickers,
    Starred,
    /// With this label, in every chat.
    Label(i64),
}

impl Store {
    /// The messages pinned in a chat now, newest first.
    pub fn pinned(&self, chat_id: i64, now: i64) -> Result<Vec<Message>> {
        let mut pinned = self.connection.prepare_cached(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM pins p JOIN messages m ON m.chat_id = p.chat_id AND m.remote_id = p.remote_id
             WHERE p.chat_id = ?1 AND p.until > ?2 AND m.deleted = 0 ORDER BY m.time DESC, m.id DESC"
        ))?;
        pinned.query_map(params![chat_id, now], Message::from_row)?.collect()
    }

    /// Where the messages of one chat hold every word of `query`, newest
    /// first.
    pub fn search_in(&self, chat_id: i64, query: &str, limit: usize) -> Result<Vec<Cursor>> {
        let Some(expression) = search_expression(query) else { return Ok(Vec::new()) };
        self.connection
            .prepare_cached(
                "SELECT m.time, m.id FROM messages_search s JOIN messages m ON m.id = s.rowid
                 WHERE messages_search MATCH ?1 AND m.chat_id = ?2 ORDER BY m.time DESC, m.id DESC LIMIT ?3",
            )?
            .query_map(params![expression, chat_id, limit as i64], |row| Ok(Cursor { time: row.get(0)?, id: row.get(1)? }))?
            .collect()
    }

    /// The first message from this moment on, or the last one before it.
    pub fn first_since(&self, chat_id: i64, time: i64) -> Result<Option<Cursor>> {
        let find = |condition: &str, order: &str| {
            let query = format!("SELECT time, id FROM messages WHERE chat_id = ?1 AND time {condition} ?2 ORDER BY time {order}, id {order} LIMIT 1");
            let place = |row: &rusqlite::Row| Ok(Cursor { time: row.get(0)?, id: row.get(1)? });
            self.connection.query_row(&query, params![chat_id, time], place).optional()
        };
        Ok(find(">=", "ASC")?.or(find("<", "DESC")?))
    }

    /// Up to `limit` messages of one type older than `before`, newest first.
    /// Those with a star may also be had from every chat, with 0 for the chat.
    pub fn shelf(&self, chat_id: i64, shelf: Shelf, before: Option<Cursor>, limit: usize) -> Result<Vec<Message>> {
        let before = before.unwrap_or(Cursor { time: i64::MAX, id: i64::MAX });
        if (chat_id, shelf) == (0, Shelf::Starred) {
            return self
                .connection
                .prepare_cached(&format!(
                    "SELECT {MESSAGE_COLUMNS} FROM messages m WHERE m.starred = 1 AND (m.time, m.id) < (?1, ?2) AND m.deleted = 0
                     ORDER BY m.time DESC, m.id DESC LIMIT ?3"
                ))?
                .query_map(params![before.time, before.id, limit as i64], Message::from_row)?
                .collect();
        }
        if let Shelf::Label(key) = shelf {
            return self
                .connection
                .prepare_cached(&format!(
                    "SELECT {MESSAGE_COLUMNS} FROM labels b JOIN labelled l ON l.label = b.id AND l.remote_id <> ''
                     JOIN chats c ON c.jid = l.chat JOIN messages m ON m.chat_id = c.id AND m.remote_id = l.remote_id
                     WHERE b.key = ?1 AND (m.time, m.id) < (?2, ?3) AND m.deleted = 0
                     ORDER BY m.time DESC, m.id DESC LIMIT ?4"
                ))?
                .query_map(params![key, before.time, before.id, limit as i64], Message::from_row)?
                .collect();
        }
        // "kind <> 0" lets the smaller index be used.
        let wanted = match shelf {
            Shelf::Pictures => "m.kind <> 0 AND m.kind IN (1, 2)",
            Shelf::Voice => "m.kind <> 0 AND m.kind IN (3, 4)",
            Shelf::Files => "m.kind <> 0 AND m.kind = 5",
            Shelf::Stickers => "m.kind <> 0 AND m.kind = 6",
            Shelf::Starred | Shelf::Label(_) => "m.starred = 1",
            // Only a guess, checked properly below.
            Shelf::Links => "m.kind = 0 AND instr(m.text, '.') > 0",
        };
        self.connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.chat_id = ?1 AND (m.time, m.id) < (?2, ?3) AND m.deleted = 0 AND m.once = 0 AND {wanted}
                 ORDER BY m.time DESC, m.id DESC"
            ))?
            .query_map(params![chat_id, before.time, before.id], Message::from_row)?
            .filter(|message| {
                shelf != Shelf::Links || message.as_ref().map_or(true, |message| first_web(&message.text).is_some())
            })
            .take(limit)
            .collect()
    }
}

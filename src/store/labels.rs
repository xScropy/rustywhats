//! Labels on chats and messages, answers kept ready, and the colours of
//! single chats.

use std::collections::HashMap;

use rusqlite::params;

use super::sync::{canonical, find_chat};
use super::{Quote, Result, Store};

/// WhatsApp knows its label colours by number only.
const TINTS: [u32; 20] = [
    0xFF9485, 0x64C4FF, 0xE5B800, 0xB79BEF, 0x99A4AD, 0x4FC9B4, 0xF08FC0, 0xE0A070, 0x7E90E8, 0x8FC050,
    0x35B0D0, 0xD07070, 0xA0A030, 0xC080D8, 0x60A080, 0xE88050, 0x5090C8, 0x90B8A0, 0xC8A060, 0xA088A8,
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub key: i64,
    /// As WhatsApp calls it.
    pub id: String,
    pub name: String,
    pub color: u32,
}

impl Label {
    pub fn tint(&self) -> u32 {
        TINTS[self.color as usize % TINTS.len()]
    }
}

/// What a label is put on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Labelled {
    Nothing,
    Chat(i64),
    Message(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabelChange {
    /// Made, and put on this at once.
    New { name: String, on: Labelled },
    Rename { id: String, name: String },
    Delete { id: String },
    Put { id: String, what: Labelled, on: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickReply {
    pub id: String,
    /// What is written after "/" to get it.
    pub shortcut: String,
    pub text: String,
}

impl Store {
    pub fn labels(&self) -> Result<Vec<Label>> {
        self.connection
            .prepare_cached("SELECT key, id, name, color FROM labels ORDER BY key")?
            .query_map([], |row| Ok(Label { key: row.get(0)?, id: row.get(1)?, name: row.get(2)?, color: row.get(3)? }))?
            .collect()
    }

    pub fn put_label(&mut self, id: &str, name: &str, color: u32) -> Result<()> {
        let change = "INSERT INTO labels (id, name, color) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, color = excluded.color";
        self.connection.execute(change, params![id, name, color]).map(drop)
    }

    pub fn delete_label(&mut self, id: &str) -> Result<()> {
        self.connection.execute("DELETE FROM labels WHERE id = ?1", [id])?;
        self.connection.execute("DELETE FROM labelled WHERE label = ?1", [id]).map(drop)
    }

    /// Puts a label on a chat, or on one of its messages, or takes it off.
    /// The label itself may become known only later.
    pub fn set_labelled(&mut self, id: &str, chat: &str, remote_id: &str, on: bool) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let change = if on {
            "INSERT OR IGNORE INTO labelled VALUES (?1, ?2, ?3)"
        } else {
            "DELETE FROM labelled WHERE label = ?1 AND chat = ?2 AND remote_id = ?3"
        };
        self.connection.execute(change, params![id, chat, remote_id]).map(drop)
    }

    /// Takes over the labels the phone has, and the chats they are on.
    pub fn set_labels(&mut self, labels: &[(String, String, u32)], chats: &[(String, String)]) -> Result<()> {
        for label in self.labels()? {
            if !labels.iter().any(|(id, ..)| *id == label.id) {
                self.delete_label(&label.id)?;
            }
        }
        for (id, name, color) in labels {
            self.put_label(id, name, *color)?;
        }
        self.connection.execute("DELETE FROM labelled WHERE remote_id = ''", [])?;
        for (id, chat) in chats {
            self.set_labelled(id, chat, "", true)?;
        }
        Ok(())
    }

    /// A number no label has yet.
    pub fn free_label_id(&self) -> Result<u32> {
        let largest = "SELECT coalesce(max(CAST(id AS INTEGER)), 0) FROM labels";
        self.connection.query_row(largest, [], |row| row.get::<_, u32>(0)).map(|largest| largest + 1)
    }

    /// `id` is that of a new label; its colour follows from it.
    pub fn change_label(&mut self, change: &LabelChange, id: &str) -> Result<()> {
        match change {
            LabelChange::New { name, on } => {
                self.put_label(id, name, id.parse().unwrap_or(0) % TINTS.len() as u32)?;
                self.label(id, *on, true)
            }
            LabelChange::Rename { id, name } => {
                self.connection.execute("UPDATE labels SET name = ?2 WHERE id = ?1", [id, name]).map(drop)
            }
            LabelChange::Delete { id } => self.delete_label(id),
            LabelChange::Put { id, what, on } => self.label(id, *what, *on),
        }
    }

    fn label(&mut self, id: &str, what: Labelled, on: bool) -> Result<()> {
        match what {
            Labelled::Nothing => Ok(()),
            Labelled::Chat(chat_id) => {
                let chat = self.chat_jid(chat_id)?;
                self.set_labelled(id, &chat, "", on)
            }
            Labelled::Message(message_id) => {
                let target = self.target(message_id)?;
                self.set_labelled(id, &target.chat, &target.remote_id, on)
            }
        }
    }

    /// The labels of every chat that has any, by the chat's address.
    pub(super) fn chat_labels(&self) -> Result<HashMap<String, Vec<Label>>> {
        let mut found: HashMap<String, Vec<Label>> = HashMap::new();
        let mut labels = self.connection.prepare_cached(
            "SELECT l.chat, b.key, b.id, b.name, b.color FROM labelled l JOIN labels b ON b.id = l.label
             WHERE l.remote_id = '' ORDER BY b.key",
        )?;
        let mut rows = labels.query([])?;
        while let Some(row) = rows.next()? {
            let label = Label { key: row.get(1)?, id: row.get(2)?, name: row.get(3)?, color: row.get(4)? };
            found.entry(row.get(0)?).or_default().push(label);
        }
        Ok(found)
    }

    pub(super) fn message_labels(&self, chat_id: i64, remote_id: &str) -> Result<Vec<Label>> {
        self.connection
            .prepare_cached(
                "SELECT b.key, b.id, b.name, b.color FROM labelled l JOIN labels b ON b.id = l.label
                 WHERE l.chat = (SELECT jid FROM chats WHERE id = ?1) AND l.remote_id = ?2 AND ?2 <> '' ORDER BY b.key",
            )?
            .query_map(params![chat_id, remote_id], |row| {
                Ok(Label { key: row.get(0)?, id: row.get(1)?, name: row.get(2)?, color: row.get(3)? })
            })?
            .collect()
    }

    pub fn quick_replies(&self) -> Result<Vec<QuickReply>> {
        self.connection
            .prepare_cached("SELECT id, shortcut, text FROM quick_replies ORDER BY shortcut COLLATE NOCASE")?
            .query_map([], |row| Ok(QuickReply { id: row.get(0)?, shortcut: row.get(1)?, text: row.get(2)? }))?
            .collect()
    }

    /// Keeps an answer; one with the same shortcut is replaced.
    pub fn keep_quick_reply(&mut self, reply: &QuickReply) -> Result<()> {
        self.connection.execute("DELETE FROM quick_replies WHERE shortcut = ?1", [&reply.shortcut])?;
        self.connection
            .execute("INSERT OR REPLACE INTO quick_replies VALUES (?1, ?2, ?3)", [&reply.id, &reply.shortcut, &reply.text])
            .map(drop)
    }

    pub fn delete_quick_reply(&mut self, id: &str) -> Result<()> {
        self.connection.execute("DELETE FROM quick_replies WHERE id = ?1", [id]).map(drop)
    }

    /// The colours chats have of their own, by the chat.
    pub fn looks(&self) -> Result<HashMap<i64, u32>> {
        let mut looks = self.connection.prepare("SELECT CAST(substr(name, 11) AS INTEGER), value FROM settings WHERE name LIKE 'chat.look.%'")?;
        let rows = looks.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
        let color = |text: &str| u32::from_str_radix(text.strip_prefix('#')?, 16).ok();
        rows.filter_map(|row| row.map(|(chat, text)| Some((chat, color(&text)?))).transpose()).collect()
    }

    /// Someone chose the colour of a chat for everyone in it; none is the
    /// usual one.
    pub fn set_look(&mut self, chat: &str, color: Option<u32>) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let Some(chat_id) = find_chat(&self.connection, &chat)? else { return Ok(()) };
        self.set_setting(&look_setting(chat_id), &color.map(|color| format!("#{color:06x}")).unwrap_or_default())
    }

    /// A message as one that answers it shows it, by its id on WhatsApp.
    pub fn quote_remote(&self, chat: &str, remote_id: &str) -> Result<Option<Quote>> {
        self.find_remote(chat, remote_id)?.map(|message_id| self.quote_of(message_id)).transpose()
    }

    pub fn set_community(&mut self, chat: &str, community: &str, announcements: bool) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let change = "UPDATE chats SET community = ?2, announcements = ?3 WHERE jid = ?1";
        self.connection.execute(change, params![chat, community, announcements]).map(drop)
    }
}

/// Where the colour of a chat is kept.
pub fn look_setting(chat_id: i64) -> String {
    format!("chat.look.{chat_id}")
}

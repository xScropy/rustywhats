//! Statuses: pictures, videos and short texts that last a day.

use rusqlite::{OptionalExtension, params};

use super::people::Person;
use super::sync::{canonical, chat_for, find_chat};
use super::{MESSAGE_COLUMNS, Message, NewMessage, Result, Status, Store, insert};

/// The hidden chat that holds them.
pub const CHAT: &str = "status@broadcast";
pub const LASTS: i64 = 24 * 60 * 60;

/// One person's statuses, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Author {
    pub person: Person,
    pub is_me: bool,
    pub muted: bool,
    pub items: Vec<Message>,
}

impl Author {
    /// The first one not seen yet, or the oldest.
    pub fn first_new(&self) -> usize {
        self.items.iter().position(|item| !seen(item)).unwrap_or(0)
    }

    pub fn has_new(&self) -> bool {
        !self.is_me && self.items.iter().any(|item| !seen(item))
    }
}

fn seen(item: &Message) -> bool {
    item.outgoing || item.status == Status::Read
}

/// Who may see a status, in WhatsApp's own three ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Contacts,
    ContactsExcept,
    Only,
}

impl Audience {
    fn column(self) -> &'static str {
        match self {
            Self::Contacts => "contacts",
            Self::ContactsExcept => "except",
            Self::Only => "only",
        }
    }

    fn from_column(text: &str) -> Self {
        match text {
            "contacts" => Self::Contacts,
            "except" => Self::ContactsExcept,
            _ => Self::Only,
        }
    }
}

impl Store {
    /// You first, then people with something new, then the rest; each part by
    /// the time of the latest status.
    pub fn statuses(&self, now: i64) -> Result<Vec<Author>> {
        let Some(chat_id) = find_chat(&self.connection, CHAT)? else { return Ok(Vec::new()) };
        let mut items: Vec<Message> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.chat_id = ?1 AND m.time > ?2 AND m.deleted = 0 ORDER BY m.time, m.id"
            ))?
            .query_map([chat_id, now - LASTS], Message::from_row)?
            .collect::<Result<_>>()?;
        self.add_reactions(&mut items)?;
        let mut authors: Vec<Author> = Vec::new();
        for item in items {
            match authors.iter_mut().find(|author| author.items[0].sender == item.sender) {
                Some(author) => author.items.push(item),
                None => {
                    let is_me = item.outgoing;
                    let person = if is_me { Person::default() } else { self.person(&item.sender)? };
                    let muted = self.setting(&muted_key(&item.sender))?.as_deref() == Some("1");
                    authors.push(Author { person, is_me, muted, items: vec![item] });
                }
            }
        }
        authors.sort_by_key(|author| {
            let latest = author.items.last().map_or(0, |item| item.time);
            (!author.is_me, author.muted, !author.has_new(), -latest)
        });
        Ok(authors)
    }

    pub fn status_chat(&mut self) -> Result<i64> {
        chat_for(&self.connection, CHAT, false)
    }

    /// Queues a status of yours for the people given.
    pub fn queue_status(&mut self, message: &NewMessage, audience: Audience, people: &[String]) -> Result<Option<i64>> {
        let transaction = self.connection.transaction()?;
        let id = insert(&transaction, message)?;
        if let Some(id) = id {
            transaction.execute(
                "INSERT INTO status_posts (message_id, audience, people) VALUES (?1, ?2, ?3)",
                params![id, audience.column(), people.join("\n")],
            )?;
            transaction.execute("INSERT INTO outbox (message_id) VALUES (?1)", [id])?;
        }
        transaction.commit()?;
        Ok(id)
    }

    pub fn status_audience(&self, message_id: i64) -> Result<Option<(Audience, Vec<String>)>> {
        self.connection
            .query_row("SELECT audience, people FROM status_posts WHERE message_id = ?1", [message_id], |row| {
                let people = row.get::<_, String>(1)?.lines().map(str::to_owned).collect();
                Ok((Audience::from_column(&row.get::<_, String>(0)?), people))
            })
            .optional()
    }

    /// Whether this id belongs to a status, for replies to one.
    pub fn is_status(&self, remote_id: &str) -> Result<bool> {
        let Some(chat_id) = find_chat(&self.connection, CHAT)? else { return Ok(false) };
        self.connection
            .prepare_cached("SELECT 1 FROM messages WHERE chat_id = ?1 AND remote_id = ?2")?
            .exists(params![chat_id, remote_id])
    }

    /// Notes that someone put a status of yours into their own.
    pub fn note_reshare(&mut self, remote_id: &str, person: &str, time: i64) -> Result<()> {
        let person = canonical(&self.connection, person)?;
        self.connection.execute(
            "INSERT OR IGNORE INTO reshares (chat_id, remote_id, person, time)
             SELECT m.chat_id, m.remote_id, ?3, ?4 FROM messages m JOIN chats c ON c.id = m.chat_id
             WHERE c.jid = ?1 AND m.remote_id = ?2 AND m.outgoing = 1",
            params![CHAT, remote_id, person, time],
        )?;
        Ok(())
    }

    pub fn mark_seen(&mut self, message_id: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE messages SET status = ?2 WHERE id = ?1 AND outgoing = 0",
            params![message_id, Status::Read as i64],
        )?;
        Ok(())
    }

    /// Deletes statuses older than a day and returns the files they leave.
    pub fn expire_statuses(&mut self, now: i64) -> Result<Vec<String>> {
        let transaction = self.connection.transaction()?;
        let mut files = Vec::new();
        if let Some(chat_id) = find_chat(&transaction, CHAT)? {
            let mut gone = transaction.prepare(
                "DELETE FROM messages WHERE chat_id = ?1 AND time <= ?2 RETURNING id, file",
            )?;
            let rows = gone.query_map([chat_id, now - LASTS], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                let (id, file) = row?;
                transaction.execute("DELETE FROM messages_search WHERE rowid = ?1", [id])?;
                files.extend(file);
            }
            for table in ["reactions", "receipts", "reshares"] {
                transaction.execute(
                    &format!(
                        "DELETE FROM {table} WHERE chat_id = ?1 AND remote_id NOT IN
                             (SELECT remote_id FROM messages WHERE chat_id = ?1)"
                    ),
                    [chat_id],
                )?;
            }
        }
        transaction.commit()?;
        Ok(files)
    }

    pub fn mute_statuses(&mut self, jid: &str, muted: bool) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.set_setting(&muted_key(&jid), if muted { "1" } else { "0" })
    }

    /// Everyone saved in the phone's address book whose number is known.
    pub fn saved_contacts(&self) -> Result<Vec<Person>> {
        let own = self.account()?;
        let mut people: Vec<Person> = self
            .connection
            .prepare_cached(
                "SELECT jid FROM contacts WHERE saved_name <> '' AND jid LIKE '%@s.whatsapp.net' ORDER BY saved_name",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|jid| self.person(&jid?))
            .collect::<Result<_>>()?;
        people.retain(|person| Some(&person.jid) != own.as_ref());
        Ok(people)
    }
}

fn muted_key(jid: &str) -> String {
    format!("status.muted.{jid}")
}

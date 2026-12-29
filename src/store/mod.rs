//! The local chat database. One thread owns a [`Store`]; see [`worker`].

pub mod calls;
pub mod chats;
pub mod changes;
pub mod demo;
pub mod details;
pub mod people;
pub mod folders;
pub mod groups;
pub mod labels;
pub mod later;
pub mod news;
pub mod passing;
pub mod receipts;
pub mod search;
pub mod shelves;
pub mod statuses;
pub mod stickers;
pub mod sync;
pub mod worker;

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::text::direction::normalize_for_search;
use self::labels::Label;
use self::passing::Poll;
use crate::text::parts;
use crate::text::mentions::{self, Mention, user_part};

pub type Result<T> = rusqlite::Result<T>;
pub use rusqlite::Error;

const MIGRATIONS: &[&str] = &[include_str!("schema.sql"), include_str!("schema_2.sql"), include_str!("schema_3.sql"), include_str!("schema_4.sql"), include_str!("schema_5.sql"), include_str!("schema_6.sql"), include_str!("schema_7.sql"), include_str!("schema_8.sql"), include_str!("schema_9.sql"), include_str!("schema_10.sql"), include_str!("schema_11.sql"), include_str!("schema_12.sql"), include_str!("schema_13.sql"), include_str!("schema_14.sql"), include_str!("schema_15.sql"), include_str!("schema_16.sql"), include_str!("schema_17.sql"), include_str!("schema_18.sql")];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i64)]
pub enum Status {
    Failed = -1,
    #[default]
    Waiting = 0,
    Sent = 1,
    Delivered = 2,
    Read = 3,
}

impl Status {
    fn from_column(value: i64) -> Self {
        match value {
            -1 => Self::Failed,
            1 => Self::Sent,
            2 => Self::Delivered,
            3 => Self::Read,
            _ => Self::Waiting,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i64)]
pub enum Kind {
    #[default]
    Text = 0,
    Photo = 1,
    Video = 2,
    Voice = 3,
    Audio = 4,
    File = 5,
    Sticker = 6,
    Contact = 7,
    Location = 8,
    Poll = 9,
    Other = 10,
    Event = 11,
}

impl Kind {
    fn from_column(value: i64) -> Self {
        use Kind::*;
        [Text, Photo, Video, Voice, Audio, File, Sticker, Contact, Location, Poll, Other, Event]
            .get(value as usize)
            .copied()
            .unwrap_or(Other)
    }

    /// Shown in place of content the app cannot display yet.
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "",
            Self::Photo => "Photo",
            Self::Video => "Video",
            Self::Voice => "Voice message",
            Self::Audio => "Audio",
            Self::File => "File",
            Self::Sticker => "Sticker",
            Self::Contact => "Contact",
            Self::Location => "Location",
            Self::Poll => "Poll",
            Self::Event => "Event",
            Self::Other => "Message type not supported yet",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chat {
    pub id: i64,
    pub jid: String,
    pub name: String,
    pub is_group: bool,
    pub pinned: bool,
    pub unread: u32,
    pub last_time: i64,
    pub last_text: String,
    pub last_outgoing: bool,
    pub archived: bool,
    pub muted_until: i64,
    pub favorite: bool,
    pub blocked: bool,
    /// Written but not sent.
    pub draft: String,
    pub labels: Vec<Label>,
    /// Of a group: the community it belongs to, and whether it is where
    /// that one's admins write to everybody.
    pub community: String,
    pub announcements: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: i64,
    pub chat_id: i64,
    pub sender: String,
    pub remote_id: String,
    pub time: i64,
    pub outgoing: bool,
    pub status: Status,
    pub text: String,
    pub kind: Kind,
    /// Name to show for the sender, in groups.
    pub sender_name: String,
    pub edited: bool,
    pub deleted: bool,
    pub forwarded: bool,
    pub mentions: Vec<Mention>,
    pub quote: Option<Quote>,
    /// The downloaded or attached file.
    pub file: Option<String>,
    pub has_thumb: bool,
    pub media: Media,
    /// When it disappears; 0 when it stays.
    pub expires: i64,
    pub starred: bool,
    /// When to be reminded of it; 0 for never.
    pub remind_at: i64,
    pub poll: Option<Poll>,
    pub labels: Vec<Label>,
    pub reactions: Vec<Reaction>,
}

/// What is known about media without downloading it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    pub seconds: u32,
    pub width: u32,
    pub height: u32,
    /// Loudness steps of a voice note, 0 to 100.
    pub waveform: Vec<u8>,
    /// A document's name.
    pub name: String,
    pub size: u64,
    /// The same for every copy of one sticker.
    pub hash: String,
    /// Of the page a link leads to.
    pub title: String,
    pub detail: String,
    /// Behind a text status, as 0xAARRGGBB.
    pub tint: u32,
    /// A contact, place or poll; see [`crate::text::parts`].
    pub extra: String,
    /// To be seen once; see [`passing`].
    pub once: u8,
    /// Seconds a new message stays; 0 for always. Only used when saving.
    pub lasts: u32,
}

/// The message a reply refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub remote_id: String,
    /// "me" for your own message.
    pub sender: String,
    pub sender_name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
}

/// A message as it arrives from, or leaves for, the network.
#[derive(Clone, Debug, Default)]
pub struct NewMessage {
    pub chat_id: i64,
    pub sender: String,
    pub remote_id: String,
    pub time: i64,
    pub outgoing: bool,
    pub status: Status,
    pub text: String,
    pub kind: Kind,
    pub payload: Option<Vec<u8>>,
    pub thumb: Option<Vec<u8>>,
    pub media: Media,
    pub file: Option<String>,
    pub quote: Option<Quote>,
    pub forwarded: bool,
    /// Addresses named in the text.
    pub mentions: Vec<String>,
    pub unread: bool,
}

/// Position of the oldest message loaded so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub time: i64,
    pub id: i64,
}

impl Message {
    pub fn cursor(&self) -> Cursor {
        Cursor { time: self.time, id: self.id }
    }

    fn from_row(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            chat_id: row.get(1)?,
            sender: row.get(2)?,
            remote_id: row.get(3)?,
            time: row.get(4)?,
            outgoing: row.get(5)?,
            status: Status::from_column(row.get(6)?),
            text: row.get(7)?,
            kind: Kind::from_column(row.get(8)?),
            sender_name: match row.get::<_, Option<String>>(9)? {
                Some(name) => name,
                None => sync::fallback_name(&row.get::<_, String>(2)?),
            },
            edited: row.get(10)?,
            deleted: row.get(11)?,
            forwarded: row.get(22)?,
            // Names are filled in once the page is read.
            mentions: row
                .get::<_, String>(25)?
                .lines()
                .map(|jid| Mention {
                    number: user_part(jid).to_owned(),
                    jid: jid.to_owned(),
                    name: String::new(),
                    is_me: false,
                })
                .collect(),
            quote: match row.get::<_, Option<String>>(12)? {
                Some(remote_id) => {
                    let sender: String = row.get(13)?;
                    let name: Option<String> = row.get(15)?;
                    Some(Quote {
                        remote_id,
                        sender_name: match sender.as_str() {
                            "me" => "You".into(),
                            _ => name.unwrap_or_else(|| sync::fallback_name(&sender)),
                        },
                        sender,
                        text: row.get(14)?,
                    })
                }
                None => None,
            },
            file: row.get(16)?,
            has_thumb: row.get(17)?,
            media: Media {
                seconds: row.get(18)?,
                width: row.get(19)?,
                height: row.get(20)?,
                waveform: row.get::<_, Option<Vec<u8>>>(21)?.unwrap_or_default(),
                name: row.get(23)?,
                size: row.get::<_, i64>(24)? as u64,
                hash: row.get(26)?,
                title: row.get(27)?,
                detail: row.get(28)?,
                tint: row.get(29)?,
                extra: row.get(30)?,
                once: row.get(31)?,
                lasts: 0,
            },
            expires: row.get(32)?,
            starred: row.get(33)?,
            remind_at: row.get(34)?,
            poll: None,
            labels: Vec::new(),
            reactions: Vec::new(),
        })
    }
}

const MESSAGE_COLUMNS: &str = "m.id, m.chat_id, m.sender, m.remote_id, m.time, m.outgoing, m.status, m.text, m.kind,
     (SELECT nullif(coalesce(nullif(c.saved_name, ''), c.push_name), '') FROM contacts c WHERE c.jid = m.sender),
     m.edited, m.deleted, m.quoted_id, m.quoted_sender, m.quoted_text,
     (SELECT nullif(coalesce(nullif(c.saved_name, ''), c.push_name), '') FROM contacts c WHERE c.jid = m.quoted_sender),
     m.file, m.thumb IS NOT NULL, m.seconds, m.width, m.height, m.waveform, m.forwarded, m.name, m.size, m.mentions, m.hash, m.title, m.detail, m.tint,
     m.extra, m.once, m.expires, m.starred,
     coalesce((SELECT r.time FROM reminders r WHERE r.message_id = m.id), 0)";

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut connection: Connection) -> Result<Self> {
        // FULL, not NORMAL: a message is acknowledged once this commits, so the
        // commit has to survive a power cut.
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -4096;
             PRAGMA temp_store = MEMORY;",
        )?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(sql)?;
            transaction.pragma_update(None, "user_version", index as i64 + 1)?;
            transaction.commit()?;
        }
        Ok(Self { connection })
    }

    /// Adds a chat or renames an existing one, and returns its id.
    pub fn upsert_chat(&mut self, jid: &str, name: &str, is_group: bool) -> Result<i64> {
        self.connection.query_row(
            "INSERT INTO chats (jid, name, is_group) VALUES (?1, ?2, ?3)
             ON CONFLICT (jid) DO UPDATE SET name = excluded.name RETURNING id",
            params![jid, name, is_group],
            |row| row.get(0),
        )
    }

    pub fn set_pinned(&mut self, chat_id: i64, pinned: bool) -> Result<()> {
        self.connection
            .execute("UPDATE chats SET pinned = ?2 WHERE id = ?1", params![chat_id, pinned])?;
        Ok(())
    }

    pub fn set_draft(&mut self, chat_id: i64, text: &str) -> Result<()> {
        self.connection.execute("UPDATE chats SET draft = ?2 WHERE id = ?1", params![chat_id, text])?;
        Ok(())
    }

    /// Chats in display order: pinned first, then most recent, and those put
    /// away last.
    pub fn chats(&self) -> Result<Vec<Chat>> {
        let mut labels = self.chat_labels()?;
        self.connection
            .prepare_cached(
                "SELECT id, jid, name, is_group, pinned, unread, last_time, last_text, last_outgoing,
                     archived, muted_until, draft,
                     EXISTS (SELECT 1 FROM favorite_chats f LEFT JOIN aliases a ON a.alias = f.jid
                             WHERE coalesce(a.jid, f.jid) = chats.jid),
                     EXISTS (SELECT 1 FROM blocked b LEFT JOIN aliases a ON a.alias = b.jid
                             WHERE coalesce(a.jid, b.jid) = chats.jid),
                     community, announcements
                 FROM chats WHERE jid NOT IN ('status@broadcast', 'stickers@mirsal')
                 ORDER BY archived, pinned DESC, last_time DESC",
            )?
            .query_map([], |row| {
                let jid: String = row.get(1)?;
                Ok(Chat {
                    id: row.get(0)?,
                    labels: labels.remove(&jid).unwrap_or_default(),
                    jid,
                    name: row.get(2)?,
                    is_group: row.get(3)?,
                    pinned: row.get(4)?,
                    unread: row.get(5)?,
                    last_time: row.get(6)?,
                    last_text: row.get(7)?,
                    last_outgoing: row.get(8)?,
                    archived: row.get(9)?,
                    muted_until: row.get(10)?,
                    draft: row.get(11)?,
                    favorite: row.get(12)?,
                    blocked: row.get(13)?,
                    community: row.get(14)?,
                    announcements: row.get(15)?,
                })
            })?
            .collect()
    }

    /// Saves a batch in one commit, skipping messages already stored, and
    /// returns how many were new. Either the whole batch is saved or none is.
    pub fn insert_messages(&mut self, batch: &[NewMessage]) -> Result<usize> {
        let transaction = self.connection.transaction()?;
        let mut added = 0;
        for message in batch {
            added += usize::from(insert(&transaction, message)?.is_some());
        }
        transaction.commit()?;
        Ok(added)
    }

    /// Saves an outgoing message together with its place in the send queue, so
    /// a crash can never leave one without the other.
    pub fn queue_outgoing(&mut self, message: &NewMessage) -> Result<Option<i64>> {
        let transaction = self.connection.transaction()?;
        let id = insert(&transaction, message)?;
        if let Some(id) = id {
            transaction.execute("INSERT INTO outbox (message_id) VALUES (?1)", [id])?;
        }
        transaction.commit()?;
        Ok(id)
    }

    /// Queued messages that are due, oldest first.
    pub fn due_outgoing(&self, now: i64, limit: u32) -> Result<Vec<Message>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM outbox o JOIN messages m ON m.id = o.message_id
                 WHERE o.next_try <= ?1 ORDER BY m.id LIMIT ?2"
            ))?
            .query_map(params![now, limit], Message::from_row)?
            .collect()
    }

    /// Schedules another attempt, waiting longer each time, up to five minutes.
    /// The first wait leaves the server time to acknowledge a message it has.
    pub fn retry_later(&mut self, message_id: i64, now: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE outbox SET next_try = ?2 + min(300, 15 << min(attempts, 8)), attempts = attempts + 1
             WHERE message_id = ?1",
            params![message_id, now],
        )?;
        Ok(())
    }

    /// Moves a message's status forward. Receipts can arrive out of order, so a
    /// late "delivered" never undoes "read".
    pub fn advance_status(&mut self, message_id: i64, status: Status) -> Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "UPDATE messages SET status = ?2 WHERE id = ?1 AND status < ?2",
            params![message_id, status as i64],
        )?;
        if status >= Status::Sent {
            transaction.execute("DELETE FROM outbox WHERE message_id = ?1", [message_id])?;
        }
        transaction.commit()
    }

    pub fn mark_read(&mut self, chat_id: i64) -> Result<()> {
        self.connection.execute("UPDATE chats SET unread = 0 WHERE id = ?1", [chat_id])?;
        Ok(())
    }

    /// Up to `limit` messages older than `before`, oldest first.
    pub fn page(&self, chat_id: i64, before: Option<Cursor>, limit: u32) -> Result<Vec<Message>> {
        let before = before.unwrap_or(Cursor { time: i64::MAX, id: i64::MAX });
        let mut page: Vec<Message> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.chat_id = ?1 AND (m.time, m.id) < (?2, ?3)
                 ORDER BY m.time DESC, m.id DESC LIMIT ?4"
            ))?
            .query_map(params![chat_id, before.time, before.id, limit], Message::from_row)?
            .collect::<Result<_>>()?;
        page.reverse();
        self.add_reactions(&mut page)?;
        Ok(page)
    }

    /// Up to `limit` messages newer than `after`, oldest first.
    pub fn page_after(&self, chat_id: i64, after: Cursor, limit: u32) -> Result<Vec<Message>> {
        let mut page: Vec<Message> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.chat_id = ?1 AND (m.time, m.id) > (?2, ?3)
                 ORDER BY m.time, m.id LIMIT ?4"
            ))?
            .query_map(params![chat_id, after.time, after.id, limit], Message::from_row)?
            .collect::<Result<_>>()?;
        self.add_reactions(&mut page)?;
        Ok(page)
    }

    fn name_mentions(&self, mentions: &mut [Mention]) -> Result<()> {
        if mentions.is_empty() {
            return Ok(());
        }
        let own = self.account()?;
        for mention in mentions {
            let person = self.person(&mention.jid)?;
            mention.is_me = own.as_ref() == Some(&person.jid);
            mention.name = person.name().trim_start_matches('+').to_owned();
            mention.jid = person.jid;
        }
        Ok(())
    }

    fn add_reactions(&self, page: &mut [Message]) -> Result<()> {
        for message in page {
            message.reactions = changes::reactions(&self.connection, message.chat_id, &message.remote_id)?;
            self.name_mentions(&mut message.mentions)?;
            message.labels = self.message_labels(message.chat_id, &message.remote_id)?;
            if message.kind == Kind::Event {
                message.poll = self.poll(message.chat_id, &message.remote_id, &parts::event_answers())?;
            }
            if message.kind == Kind::Poll {
                message.poll = self.poll(message.chat_id, &message.remote_id, &message.media.extra)?;
            }
            if let Some(quote) = &mut message.quote {
                quote.text = name_numbers(&self.connection, &quote.text)?;
            }
        }
        Ok(())
    }

    /// Messages containing every word of `query`, newest first. The last word
    /// may be unfinished.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<Message>> {
        let Some(expression) = search_expression(query) else {
            return Ok(Vec::new());
        };
        self.connection
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages_search s JOIN messages m ON m.id = s.rowid
                 WHERE messages_search MATCH ?1
                     AND m.chat_id NOT IN (SELECT id FROM chats WHERE jid IN ('status@broadcast', 'stickers@mirsal')) ORDER BY s.rowid DESC LIMIT ?2"
            ))?
            .query_map(params![expression, limit], Message::from_row)?
            .collect()
    }
}

fn insert(transaction: &Connection, message: &NewMessage) -> Result<Option<i64>> {
    let id: Option<i64> = transaction
        .prepare_cached(
            "INSERT INTO messages (chat_id, sender, remote_id, time, outgoing, status, text, kind, payload,
                 thumb, file, quoted_id, quoted_sender, quoted_text, seconds, width, height, waveform,
                 forwarded, name, size, mentions, hash, title, detail, tint, extra, once, expires)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29) ON CONFLICT DO NOTHING RETURNING id",
        )?
        .query_row(
            params![
                message.chat_id,
                message.sender,
                message.remote_id,
                message.time,
                message.outgoing,
                message.status as i64,
                message.text,
                message.kind as i64,
                message.payload,
                message.thumb,
                message.file,
                message.quote.as_ref().map(|quote| &quote.remote_id),
                message.quote.as_ref().map(|quote| &quote.sender),
                message.quote.as_ref().map(|quote| &quote.text),
                message.media.seconds,
                message.media.width,
                message.media.height,
                message.media.waveform,
                message.forwarded,
                message.media.name,
                message.media.size as i64,
                message.mentions.join("\n"),
                message.media.hash,
                message.media.title,
                message.media.detail,
                message.media.tint,
                message.media.extra,
                message.media.once,
                if message.media.lasts > 0 { message.time + i64::from(message.media.lasts) } else { 0 }
            ],
            |row| row.get(0),
        )
        .optional()?;
    let Some(id) = id else { return Ok(None) };
    transaction
        .prepare_cached("INSERT INTO messages_search (rowid, text) VALUES (?1, ?2)")?
        .execute(params![id, normalize_for_search(&format!("{} {}", message.text, message.media.name))])?;
    let named = name_numbers(transaction, &message.text)?;
    let shown = if named.is_empty() { &message.media.name } else { &named };
    // History arrives newest first, so only a newer message updates the preview.
    transaction
        .prepare_cached(
            "UPDATE chats SET last_time = ?2, last_text = ?3, last_outgoing = ?4
             WHERE id = ?1 AND last_time <= ?2",
        )?
        .execute(params![message.chat_id, message.time, preview_text(message.kind, shown), message.outgoing])?;
    if message.unread {
        transaction
            .prepare_cached("UPDATE chats SET unread = unread + 1 WHERE id = ?1")?
            .execute([message.chat_id])?;
    }
    Ok(Some(id))
}

/// The start of a message on one line, short enough for the chat list.
fn preview_text(kind: Kind, text: &str) -> String {
    let text = match (kind.label(), text) {
        ("", text) => text.to_owned(),
        (label, "") => label.to_owned(),
        (label, text) => format!("{label}: {text}"),
    };
    text.chars().take(120).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Puts names for "@number" where the person is known, for text whose list of
/// mentions is not at hand.
fn name_numbers(connection: &Connection, text: &str) -> Result<String> {
    let mut mentions = Vec::new();
    for number in mentions::numbers(text) {
        for server in ["s.whatsapp.net", "lid"] {
            let jid = sync::canonical(connection, &format!("{number}@{server}"))?;
            if let Some(name) = sync::known_name(connection, &jid)? {
                mentions.push(Mention { number: number.to_owned(), jid, name, is_me: false });
                break;
            }
        }
    }
    Ok(if mentions.is_empty() { text.to_owned() } else { mentions::plain(text, &mentions) })
}

/// Quotes each word, so nothing the user types is read as search syntax.
fn search_expression(query: &str) -> Option<String> {
    let folded = normalize_for_search(query);
    let words: Vec<String> = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| format!("\"{word}\""))
        .collect();
    (!words.is_empty()).then(|| words.join(" ") + "*")
}

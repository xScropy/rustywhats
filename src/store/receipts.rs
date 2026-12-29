//! Who has received and read your messages, and forwarding.

use rusqlite::{Connection, OptionalExtension, params};

use super::people::Person;
use super::sync::{canonical, find_chat};
use super::{Kind, NewMessage, Result, Status, Store, insert, preview_text};

/// Times at which one person received, read and played a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub delivered: i64,
    pub read: i64,
    pub played: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    pub person: Person,
    pub times: Times,
}

/// What one person did with a message: the emoji they reacted with, or the
/// words they answered a status with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub person: Person,
    pub text: String,
    pub time: i64,
    pub mine: bool,
}

/// Everything known about how a message has been received.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// Only your own messages say who has seen them.
    pub mine: bool,
    /// The latest first, like the two after it.
    pub reactions: Vec<Response>,
    /// Answers to a status, which arrive in each person's own chat.
    pub replies: Vec<Response>,
    /// People who put your status into theirs.
    pub reshares: Vec<Response>,
    pub read: Vec<Reader>,
    pub delivered: Vec<Reader>,
    pub waiting: Vec<Person>,
    /// Whether `waiting` is complete: the group's members are known.
    pub complete: bool,
}

impl Store {
    /// Notes one person's receipt for some of your messages, and moves a group
    /// message to "read" once every member has read it.
    pub fn note_receipts(&mut self, chat: &str, ids: &[String], person: &str, times: Times) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let chat = canonical(&transaction, chat)?;
        let person = canonical(&transaction, person)?;
        if let Some(chat_id) = find_chat(&transaction, &chat)? {
            for remote_id in ids {
                note(&transaction, chat_id, remote_id, &person, times)?;
            }
        }
        transaction.commit()
    }

    pub fn chat_id(&self, jid: &str) -> Result<Option<i64>> {
        find_chat(&self.connection, &canonical(&self.connection, jid)?)
    }

    /// Replaces the list of a group's members, leaving you out.
    pub fn set_members(&mut self, chat: &str, people: &[String], own: &[String]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        if let Some(chat_id) = find_chat(&transaction, chat)? {
            transaction.execute("DELETE FROM members WHERE chat_id = ?1", [chat_id])?;
            let own = own.iter().map(|jid| canonical(&transaction, jid)).collect::<Result<Vec<_>>>()?;
            for person in people {
                let person = canonical(&transaction, person)?;
                if !own.contains(&person) {
                    transaction
                        .prepare_cached("INSERT OR IGNORE INTO members (chat_id, person) VALUES (?1, ?2)")?
                        .execute(params![chat_id, person])?;
                }
            }
        }
        transaction.commit()
    }

    /// A group's members by name, without you.
    pub fn members(&self, chat_id: i64) -> Result<Vec<Person>> {
        let jids = members(&self.connection, chat_id)?;
        let mut people = jids.iter().map(|jid| self.person(jid)).collect::<Result<Vec<_>>>()?;
        // People known only by number come last.
        people.sort_by_cached_key(|person| (person.saved_name.is_empty() && person.push_name.is_empty(), person.name()));
        Ok(people)
    }

    pub fn info(&self, message_id: i64) -> Result<Info> {
        let (chat_id, remote_id, chat, is_group, own_sender): (i64, String, String, bool, String) =
            self.connection.query_row(
                "SELECT m.chat_id, m.remote_id, c.jid, c.is_group, m.sender
                 FROM messages m JOIN chats c ON c.id = m.chat_id WHERE m.id = ?1",
                [message_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )?;
        let mut info = Info { mine: own_sender == "me", complete: true, ..Default::default() };
        info.reactions = self.responses(
            "SELECT sender, 0, emoji, time FROM reactions
             WHERE chat_id = ?1 AND remote_id = ?2 AND emoji <> '' ORDER BY time DESC",
            chat_id,
            &remote_id,
        )?;
        if !info.mine {
            return Ok(info);
        }
        if chat == super::statuses::CHAT {
            info.replies = self.responses(
                "SELECT sender, kind, text, time FROM messages
                 WHERE quoted_sender = 'me' AND quoted_id = ?2 AND chat_id <> ?1 AND outgoing = 0 AND deleted = 0
                 ORDER BY time DESC, id DESC",
                chat_id,
                &remote_id,
            )?;
            info.reshares = self.responses(
                "SELECT person, 0, '', time FROM reshares WHERE chat_id = ?1 AND remote_id = ?2 ORDER BY time DESC",
                chat_id,
                &remote_id,
            )?;
        }
        let mut heard = Vec::new();
        let mut statement = self.connection.prepare_cached(
            "SELECT person, delivered, read, played FROM receipts
             WHERE chat_id = ?1 AND remote_id = ?2 ORDER BY max(read, played), delivered",
        )?;
        let rows = statement.query_map(params![chat_id, remote_id], |row| {
            let times = Times { delivered: row.get(1)?, read: row.get(2)?, played: row.get(3)? };
            Ok((row.get::<_, String>(0)?, times))
        })?;
        for row in rows {
            let (jid, times) = row?;
            let reader = Reader { person: self.person(&jid)?, times };
            if times.read > 0 || times.played > 0 { info.read.push(reader) } else { info.delivered.push(reader) }
            heard.push(jid);
        }
        let expected = match chat.as_str() {
            // Whoever has not looked at a status is nobody's business.
            super::statuses::CHAT => return Ok(info),
            _ if is_group => members(&self.connection, chat_id)?,
            _ => vec![chat],
        };
        info.complete = !expected.is_empty();
        for jid in expected {
            if !heard.contains(&jid) {
                info.waiting.push(self.person(&jid)?);
            }
        }
        Ok(info)
    }

    /// Reads rows of person, kind, text and time.
    fn responses(&self, sql: &str, chat_id: i64, remote_id: &str) -> Result<Vec<Response>> {
        let mut statement = self.connection.prepare_cached(sql)?;
        let rows = statement.query_map(params![chat_id, remote_id], |row| {
            let text = preview_text(Kind::from_column(row.get(1)?), &row.get::<_, String>(2)?);
            Ok((row.get::<_, String>(0)?, text, row.get(3)?))
        })?;
        rows.map(|row| {
            let (jid, text, time) = row?;
            let mine = jid == "me";
            let person = match mine {
                true => {
                    let own = self.account()?.unwrap_or(jid);
                    Person { jid: own, saved_name: "You".into(), ..Default::default() }
                }
                false => self.person(&jid)?,
            };
            Ok(Response { person, text, time, mine })
        })
        .collect()
    }

    /// Queues copies of a message for other chats, given as chat and the id
    /// each copy will have. Either all copies are queued or none.
    pub fn forward(&mut self, message_id: i64, to: &[(i64, String)], now: i64, payload: Option<Vec<u8>>, says_so: bool) -> Result<Vec<i64>> {
        let original = self.target(message_id)?;
        let (thumb, media) = (self.thumb(message_id)?, self.media(message_id)?);
        let transaction = self.connection.transaction()?;
        let mut queued = Vec::with_capacity(to.len());
        for (chat_id, remote_id) in to {
            let copy = NewMessage {
                chat_id: *chat_id,
                sender: "me".into(),
                remote_id: remote_id.clone(),
                time: now,
                outgoing: true,
                status: Status::Waiting,
                text: original.text.clone(),
                kind: original.kind,
                payload: payload.clone().or_else(|| original.payload.clone()),
                thumb: thumb.clone(),
                media: media.clone(),
                file: original.file.clone(),
                forwarded: says_so,
                mentions: original.mentions.clone(),
                ..Default::default()
            };
            if let Some(id) = insert(&transaction, &copy)? {
                transaction.execute("INSERT INTO outbox (message_id) VALUES (?1)", [id])?;
                queued.push(id);
            }
        }
        transaction.commit()?;
        Ok(queued)
    }
}

fn members(connection: &Connection, chat_id: i64) -> Result<Vec<String>> {
    connection
        .prepare_cached("SELECT person FROM members WHERE chat_id = ?1")?
        .query_map([chat_id], |row| row.get(0))?
        .collect()
}

fn note(connection: &Connection, chat_id: i64, remote_id: &str, person: &str, times: Times) -> Result<()> {
    let mine: Option<bool> = connection
        .prepare_cached("SELECT outgoing FROM messages WHERE chat_id = ?1 AND remote_id = ?2")?
        .query_row(params![chat_id, remote_id], |row| row.get(0))
        .optional()?;
    if mine != Some(true) {
        return Ok(());
    }
    // The first time counts: other devices of the same person repeat it.
    connection
        .prepare_cached(
            "INSERT INTO receipts (chat_id, remote_id, person, delivered, read, played)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT DO UPDATE SET
                 delivered = iif(delivered = 0, excluded.delivered, delivered),
                 read = iif(read = 0, excluded.read, read),
                 played = iif(played = 0, excluded.played, played)",
        )?
        .execute(params![chat_id, remote_id, person, times.delivered, times.read, times.played])?;
    connection
        .prepare_cached(
            "UPDATE messages SET status = ?3
             WHERE chat_id = ?1 AND remote_id = ?2 AND outgoing = 1 AND status BETWEEN 0 AND ?3 - 1
               AND EXISTS (SELECT 1 FROM members WHERE chat_id = ?1)
               AND NOT EXISTS (
                   SELECT 1 FROM members g WHERE g.chat_id = ?1 AND NOT EXISTS (
                       SELECT 1 FROM receipts r WHERE r.chat_id = ?1 AND r.remote_id = ?2
                         AND r.person = g.person AND max(r.read, r.played) > 0))",
        )?
        .execute(params![chat_id, remote_id, Status::Read as i64])?;
    Ok(())
}

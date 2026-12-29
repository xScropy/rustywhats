//! Messages to send at a chosen time.

use rusqlite::{OptionalExtension, params};

use super::sync::Incoming;
use crate::ui::clock;
use super::{Kind, NewMessage, Result, Status, Store, insert};

/// How late a message may leave without asking first.
pub const GRACE: i64 = 5 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum Plan {
    /// WhatsApp has not been asked to hold it yet.
    New = 0,
    /// RustyWhats sends it, so the computer has to be on.
    Here = 1,
    /// WhatsApp holds it and sends it by itself.
    WhatsApp = 2,
    /// Its time passed while RustyWhats was closed; the user decides.
    Missed = 3,
    /// WhatsApp was asked to hold it, but the answer never came.
    Unsure = 4,
}

impl Plan {
    fn from_column(value: i64) -> Self {
        match value {
            0 => Self::New,
            2 => Self::WhatsApp,
            3 => Self::Missed,
            4 => Self::Unsure,
            _ => Self::Here,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Later {
    pub id: i64,
    pub chat_id: i64,
    pub jid: String,
    pub chat: String,
    pub text: String,
    pub send_at: i64,
    pub plan: Plan,
    pub remote_id: String,
    pub reveal_id: String,
    /// Days after which it goes again; 0 for only once.
    pub repeat: i64,
}

const COLUMNS: &str = "s.id, s.chat_id, c.jid, c.name, s.text, s.send_at, s.state, s.remote_id, s.reveal_id, s.repeat
     FROM scheduled s JOIN chats c ON c.id = s.chat_id";

fn from_row(row: &rusqlite::Row) -> Result<Later> {
    Ok(Later {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        jid: row.get(2)?,
        chat: row.get(3)?,
        text: row.get(4)?,
        send_at: row.get(5)?,
        plan: Plan::from_column(row.get(6)?),
        remote_id: row.get(7)?,
        reveal_id: row.get(8)?,
        repeat: row.get(9)?,
    })
}

/// The first time after `now`, at the same time of day by the clock on the
/// wall.
fn next_time(send_at: i64, days: i64, now: i64) -> i64 {
    let minute = clock::local(send_at).minute_of_day();
    let passed = ((now - send_at) / (days * 86_400)).max(0);
    (passed..).map(|times| clock::at(send_at, times * days, minute)).find(|time| *time > now).unwrap_or(i64::MAX)
}

impl Store {
    pub fn schedule(&mut self, chat_id: i64, text: &str, send_at: i64) -> Result<i64> {
        self.schedule_again(chat_id, text, send_at, 0)
    }

    /// One that goes every so many days. WhatsApp holds a message only once,
    /// so those are sent from here.
    pub fn schedule_again(&mut self, chat_id: i64, text: &str, send_at: i64, repeat: i64) -> Result<i64> {
        let plan = if repeat > 0 { Plan::Here } else { Plan::New };
        self.connection.query_row(
            "INSERT INTO scheduled (chat_id, text, send_at, state, repeat) VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
            params![chat_id, text, send_at, plan as i64, repeat],
            |row| row.get(0),
        )
    }

    /// All of them, the next one first.
    pub fn scheduled(&self) -> Result<Vec<Later>> {
        self.connection
            .prepare_cached(&format!("SELECT {COLUMNS} ORDER BY s.send_at, s.id"))?
            .query_map([], from_row)?
            .collect()
    }

    pub fn scheduled_one(&self, id: i64) -> Result<Option<Later>> {
        self.connection
            .query_row(&format!("SELECT {COLUMNS} WHERE s.id = ?1"), [id], from_row)
            .optional()
    }

    pub fn set_plan(&mut self, id: i64, plan: Plan) -> Result<()> {
        self.connection.execute("UPDATE scheduled SET state = ?2 WHERE id = ?1", params![id, plan as i64])?;
        Ok(())
    }

    pub fn set_send_time(&mut self, id: i64, send_at: i64) -> Result<()> {
        self.connection.execute("UPDATE scheduled SET send_at = ?2 WHERE id = ?1", params![id, send_at])?;
        Ok(())
    }

    /// Notes the ids WhatsApp will use, before it is asked to hold the
    /// message: after a crash it then counts as unsure and is never sent twice.
    pub fn hand_over(&mut self, id: i64, remote_id: &str, reveal_id: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE scheduled SET remote_id = ?2, reveal_id = ?3, state = ?4 WHERE id = ?1",
            params![id, remote_id, reveal_id, Plan::Unsure as i64],
        )?;
        Ok(())
    }

    pub fn unschedule(&mut self, id: i64) -> Result<()> {
        self.connection.execute("DELETE FROM scheduled WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Marks those that RustyWhats should have sent while it was closed.
    /// Returns whether there were any.
    /// A repeated one is not asked about: it goes on at its next time.
    pub fn find_missed(&mut self, now: i64) -> Result<bool> {
        let late = self.scheduled()?.into_iter().filter(|one| one.repeat > 0 && one.send_at < now - GRACE);
        for one in late.collect::<Vec<_>>() {
            self.set_send_time(one.id, next_time(one.send_at, one.repeat, now))?;
        }
        let missed = self.connection.execute(
            "UPDATE scheduled SET state = ?2 WHERE state IN (?3, ?4) AND send_at < ?1",
            params![now - GRACE, Plan::Missed as i64, Plan::New as i64, Plan::Here as i64],
        )?;
        Ok(missed > 0)
    }

    /// Those RustyWhats should send now.
    pub fn due_here(&self, now: i64) -> Result<Vec<Later>> {
        self.connection
            .prepare_cached(&format!("SELECT {COLUMNS} WHERE s.state = ?2 AND s.send_at <= ?1 ORDER BY s.send_at"))?
            .query_map([now, Plan::Here as i64], from_row)?
            .collect()
    }

    /// Moves a scheduled message to the send queue. Both happen or neither
    /// does, so it can be neither lost nor sent twice.
    pub fn release(&mut self, id: i64, remote_id: &str, now: i64) -> Result<bool> {
        let transaction = self.connection.transaction()?;
        let found: Option<(i64, String, i64, i64)> = transaction
            .query_row("SELECT chat_id, text, send_at, repeat FROM scheduled WHERE id = ?1", [id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        let Some((chat_id, text, send_at, repeat)) = found else { return Ok(false) };
        if repeat > 0 {
            let next = next_time(send_at, repeat, now);
            transaction.execute("UPDATE scheduled SET send_at = ?2 WHERE id = ?1", params![id, next])?;
        } else {
            transaction.execute("DELETE FROM scheduled WHERE id = ?1", [id])?;
        }
        let message = NewMessage {
            chat_id,
            sender: "me".into(),
            remote_id: remote_id.into(),
            time: now,
            outgoing: true,
            text,
            ..Default::default()
        };
        if let Some(message_id) = insert(&transaction, &message)? {
            transaction.execute("INSERT INTO outbox (message_id) VALUES (?1)", [message_id])?;
        }
        transaction.commit()?;
        Ok(true)
    }

    /// WhatsApp has sent a message it was holding: it joins the chat.
    pub fn was_posted(&mut self, reveal_id: &str) -> Result<bool> {
        let transaction = self.connection.transaction()?;
        let found: Option<(i64, String, i64, String)> = transaction
            .query_row(
                "DELETE FROM scheduled WHERE reveal_id = ?1 AND reveal_id <> ''
                 RETURNING chat_id, text, send_at, remote_id",
                [reveal_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((chat_id, text, time, remote_id)) = found else { return Ok(false) };
        let message = NewMessage {
            chat_id,
            sender: "me".into(),
            remote_id,
            time,
            outgoing: true,
            status: Status::Sent,
            text,
            kind: Kind::Text,
            ..Default::default()
        };
        insert(&transaction, &message)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Keeps a scheduled message that arrived locked. Its `payload` is the
    /// whole message.
    pub fn keep_sealed(&mut self, reveal_id: &str, message: &Incoming, key: Option<&[u8]>) -> Result<()> {
        self.connection.execute(
            "INSERT OR REPLACE INTO sealed (reveal_id, chat, sender, push_name, remote_id, outgoing, payload, key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                reveal_id,
                message.chat,
                message.sender,
                message.push_name,
                message.remote_id,
                message.outgoing,
                message.payload,
                key
            ],
        )?;
        Ok(())
    }

    pub fn sealed(&self, reveal_id: &str) -> Result<Option<(Incoming, Option<Vec<u8>>)>> {
        self.connection
            .query_row(
                "SELECT chat, sender, push_name, remote_id, outgoing, payload, key FROM sealed WHERE reveal_id = ?1",
                [reveal_id],
                |row| {
                    let chat: String = row.get(0)?;
                    let outgoing: bool = row.get(4)?;
                    let message = Incoming {
                        is_group: chat.ends_with("@g.us"),
                        chat,
                        sender: row.get(1)?,
                        push_name: row.get(2)?,
                        remote_id: row.get(3)?,
                        time: 0,
                        outgoing,
                        status: if outgoing { Status::Sent } else { Status::Delivered },
                        kind: Kind::Text,
                        text: String::new(),
                        payload: row.get(5)?,
                        thumb: None,
                        media: Default::default(),
                        quote: None,
                        forwarded: false,
                        mentions: Vec::new(),
                        unread: !outgoing,
                    };
                    Ok((message, row.get(6)?))
                },
            )
            .optional()
    }

    pub fn drop_sealed(&mut self, reveal_id: &str) -> Result<()> {
        self.connection.execute("DELETE FROM sealed WHERE reveal_id = ?1", [reveal_id])?;
        Ok(())
    }
}

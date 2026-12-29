//! Messages that do not stay: those that disappear after a time, and those
//! to be seen once. Also the votes in a poll.

use rusqlite::{OptionalExtension, params};

use super::sync::{canonical, find_chat};
use super::{Result, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Poll {
    pub options: Vec<PollOption>,
    /// How many may be chosen; 0 for any number.
    pub most: u32,
    pub voters: u32,
    /// The place of the right answer, in a quiz.
    pub right: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollOption {
    pub text: String,
    pub votes: u32,
    pub mine: bool,
}

/// What [`Store::purge`] took away.
pub struct Purged {
    pub count: usize,
    pub files: Vec<String>,
}

/// To be seen once, already seen, or only on the phone.
pub const ONCE: u8 = 1;
pub const ONCE_SEEN: u8 = 2;
pub const ONCE_ON_PHONE: u8 = 3;

impl Store {
    /// New messages in this chat disappear after so many seconds, or stay.
    pub fn set_lasts(&mut self, chat: &str, seconds: u32) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        self.connection.execute("UPDATE chats SET lasts = ?2 WHERE jid = ?1", params![chat, seconds])?;
        Ok(())
    }

    pub fn lasts(&self, chat_id: i64) -> Result<u32> {
        self.connection.query_row("SELECT lasts FROM chats WHERE id = ?1", [chat_id], |row| row.get(0))
    }

    /// Deletes messages whose time is over and returns the files they leave.
    /// A star does not keep them: that is for their sender to decide.
    pub fn purge(&mut self, now: i64) -> Result<Purged> {
        let gone: Vec<(i64, Option<String>)> = self
            .connection
            .prepare_cached("SELECT id, file FROM messages WHERE expires > 0 AND expires <= ?1 LIMIT 500")?
            .query_map([now], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        let count = gone.len();
        let mut files = Vec::new();
        for (id, file) in gone {
            self.delete_message(id)?;
            files.extend(file);
        }
        // The same sticker may still be shown elsewhere.
        files.retain(|file| {
            let used = self.connection.query_row("SELECT 1 FROM messages WHERE file = ?1 LIMIT 1", [file], |_| Ok(()));
            used.optional().is_ok_and(|used| used.is_none())
        });
        Ok(Purged { count, files })
    }

    /// Notes that a message to be seen once has been: nothing of it is kept.
    pub fn seen_once(&mut self, message_id: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE messages SET once = ?2, payload = NULL, thumb = NULL, file = NULL, text = '' WHERE id = ?1",
            params![message_id, ONCE_SEEN],
        )?;
        self.connection.execute("DELETE FROM messages_search WHERE rowid = ?1", [message_id])?;
        Ok(())
    }

    /// Records someone's vote; it replaces their earlier one.
    pub fn vote(&mut self, chat: &str, remote_id: &str, voter: &str, choices: &[usize], time: i64) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let voter = canonical(&self.connection, voter)?;
        let Some(chat_id) = find_chat(&self.connection, &chat)? else { return Ok(()) };
        let choices = choices.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
        self.connection.execute(
            "INSERT INTO poll_votes (chat_id, remote_id, voter, choices, time) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET choices = excluded.choices, time = excluded.time WHERE excluded.time >= time",
            params![chat_id, remote_id, voter, choices, time],
        )?;
        Ok(())
    }

    pub(super) fn poll(&self, chat_id: i64, remote_id: &str, extra: &str) -> Result<Option<Poll>> {
        let Some((most, options)) = crate::text::parts::poll(extra) else { return Ok(None) };
        let option = |text| PollOption { text, votes: 0, mine: false };
        let mut poll = Poll { options: options.into_iter().map(option).collect(), most, voters: 0, right: crate::text::parts::quiz(extra) };
        let mut votes = self
            .connection
            .prepare_cached("SELECT voter, choices FROM poll_votes WHERE chat_id = ?1 AND remote_id = ?2 AND choices <> ''")?;
        for vote in votes.query_map(params![chat_id, remote_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))? {
            let (voter, choices) = vote?;
            poll.voters += 1;
            for choice in choices.split(',').filter_map(|choice| choice.parse::<usize>().ok()) {
                if let Some(option) = poll.options.get_mut(choice) {
                    option.votes += 1;
                    option.mine |= voter == "me";
                }
            }
        }
        Ok(Some(poll))
    }

    /// A stored message by its id on WhatsApp.
    pub fn find_remote(&self, chat: &str, remote_id: &str) -> Result<Option<i64>> {
        let chat = canonical(&self.connection, chat)?;
        self.connection
            .query_row(
                "SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id WHERE c.jid = ?1 AND m.remote_id = ?2 LIMIT 1",
                params![chat, remote_id],
                |row| row.get(0),
            )
            .optional()
    }
}

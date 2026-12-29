//! What the column beside a chat tells about it.

use rusqlite::params;

use super::people::Person;
use super::{Kind, Result, Store};
use crate::text::links::first_web;

/// A person or group, and how much of each type was shared there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub person: Person,
    pub photos: u32,
    pub videos: u32,
    pub files: u32,
    pub sounds: u32,
    pub voice: u32,
    pub links: u32,
    pub stickers: u32,
    pub starred: u32,
    /// Groups you are both in, as far as their members are known.
    pub groups: Vec<(i64, String)>,
    /// What you wrote about them.
    pub note: String,
}

impl Store {
    pub fn details(&self, chat_id: i64) -> Result<Details> {
        let jid = self.chat_jid(chat_id)?;
        let mut details = Details { person: self.person(&jid)?, note: self.note(&jid)?, ..Default::default() };
        let mut kinds = self.connection.prepare_cached(
            "SELECT kind, count(*) FROM messages
             WHERE chat_id = ?1 AND kind <> 0 AND deleted = 0 AND once = 0 GROUP BY kind",
        )?;
        let mut rows = kinds.query([chat_id])?;
        while let Some(row) = rows.next()? {
            let count = match Kind::from_column(row.get(0)?) {
                Kind::Photo => &mut details.photos,
                Kind::Video => &mut details.videos,
                Kind::File => &mut details.files,
                Kind::Audio => &mut details.sounds,
                Kind::Voice => &mut details.voice,
                Kind::Sticker => &mut details.stickers,
                _ => continue,
            };
            *count = row.get(1)?;
        }
        // The same condition as in the index, or it would not be used.
        let mut links = self.connection.prepare_cached(
            "SELECT text FROM messages
             WHERE chat_id = ?1 AND kind = 0 AND instr(text, '.') > 0 AND deleted = 0 AND once = 0",
        )?;
        let mut rows = links.query([chat_id])?;
        while let Some(row) = rows.next()? {
            details.links += u32::from(first_web(row.get_ref(0)?.as_str()?).is_some());
        }
        details.starred = self
            .connection
            .prepare_cached("SELECT count(*) FROM messages WHERE starred = 1 AND chat_id = ?1 AND deleted = 0")?
            .query_row([chat_id], |row| row.get(0))?;
        details.groups = self
            .connection
            .prepare_cached(
                "SELECT c.id, c.name FROM members g JOIN chats c ON c.id = g.chat_id
                 WHERE g.person = ?1 AND c.is_group = 1 ORDER BY c.last_time DESC",
            )?
            .query_map(params![jid], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        Ok(details)
    }
}

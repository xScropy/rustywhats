//! Stickers offered for sending again: favourites, the ones you just used,
//! and the rest that are here.

use rusqlite::{OptionalExtension, params};

use super::sync::chat_for;
use super::{Kind, NewMessage, Result, Store, insert};

/// A hidden chat for favourites that were chosen on the phone and never came
/// with a message.
/// Named so before the program had its present name; stored that way.
pub const CHAT: &str = "stickers@mirsal";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Favorites,
    /// Sent by you, the latest first.
    Recent,
    /// Kept on this computer.
    Saved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sticker {
    /// A message that carries it, one with its file if there is one.
    pub message_id: i64,
    pub hash: String,
    pub favorite: bool,
    /// Has a sound of its own.
    pub speaks: bool,
    pub file: Option<String>,
    pub section: Section,
}

/// The message to use for a hash, given as `h`.
const CARRIER: &str = "coalesce(
    (SELECT id FROM messages WHERE kind = 6 AND hash = h AND deleted = 0 AND file IS NOT NULL ORDER BY time DESC LIMIT 1),
    (SELECT id FROM messages WHERE kind = 6 AND hash = h AND deleted = 0 ORDER BY time DESC LIMIT 1))";

impl Store {
    /// Up to `limit` for each part. A favourite can also be among the recent
    /// ones, but nothing already shown is repeated among the saved.
    pub fn stickers(&self, limit: u32) -> Result<Vec<Sticker>> {
        let mut found: Vec<Sticker> = Vec::new();
        let parts = [
            (Section::Favorites, "SELECT hash AS h FROM favorite_stickers ORDER BY place IS NULL, place, added DESC", limit),
            (
                Section::Recent,
                "SELECT hash AS h FROM messages WHERE kind = 6 AND hash <> '' AND deleted = 0 AND outgoing = 1
                 GROUP BY hash ORDER BY max(time) DESC",
                limit.min(24),
            ),
            (
                Section::Saved,
                "SELECT hash AS h FROM messages WHERE kind = 6 AND hash <> '' AND deleted = 0 AND file IS NOT NULL
                 GROUP BY hash ORDER BY max(time) DESC",
                limit,
            ),
        ];
        for (section, hashes, limit) in parts {
            let mut statement =
                self.connection.prepare_cached(&format!(
                    "SELECT h, m.id, m.seconds > 0, m.file FROM (SELECT h, {CARRIER} AS carrier FROM ({hashes} LIMIT ?1))
                     JOIN messages m ON m.id = carrier"
                ))?;
            let rows = statement.query_map([limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?;
            for row in rows {
                let (hash, message_id, speaks, file) = row?;
                if section == Section::Saved && found.iter().any(|sticker| sticker.hash == hash) {
                    continue;
                }
                let favorite = found.iter().any(|other| other.section == Section::Favorites && other.hash == hash);
                let favorite = favorite || section == Section::Favorites;
                found.push(Sticker { message_id, hash, favorite, speaks, file, section });
            }
        }
        Ok(found)
    }

    /// Adds a sticker to the favourites or takes it out; returns which.
    pub fn toggle_favorite(&mut self, hash: &str, now: i64) -> Result<bool> {
        let removed = self.connection.execute("DELETE FROM favorite_stickers WHERE hash = ?1", [hash])?;
        if removed == 0 {
            self.connection
                .execute("INSERT INTO favorite_stickers (hash, added) VALUES (?1, ?2)", params![hash, now])?;
        }
        Ok(removed == 0)
    }

    /// Puts a favourite first, or moves it `by` places. From then on the order
    /// shown is yours, whatever dates the phone sends.
    pub fn move_favorite(&mut self, hash: &str, by: Option<i32>) -> Result<()> {
        let mut order: Vec<String> = self
            .stickers(u32::MAX)?
            .into_iter()
            .filter(|sticker| sticker.section == Section::Favorites)
            .map(|sticker| sticker.hash)
            .collect();
        let Some(from) = order.iter().position(|other| other == hash) else { return Ok(()) };
        let to = by.map_or(0, |by| (from as i64 + i64::from(by)).clamp(0, order.len() as i64 - 1) as usize);
        let moved = order.remove(from);
        order.insert(to, moved);
        let transaction = self.connection.transaction()?;
        for (place, hash) in order.iter().enumerate() {
            transaction
                .prepare_cached("UPDATE favorite_stickers SET place = ?2 WHERE hash = ?1")?
                .execute(params![hash, place as i64])?;
        }
        transaction.commit()
    }

    /// Favourites from the phone whose picture is not here yet.
    pub fn favorites_to_fetch(&self) -> Result<Vec<i64>> {
        self.connection
            .prepare(
                "SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id JOIN favorite_stickers f ON f.hash = m.hash
                 WHERE c.jid = ?1 AND m.file IS NULL ORDER BY f.place IS NULL, f.place, f.added DESC",
            )?
            .query_map([CHAT], |row| row.get(0))?
            .collect()
    }

    /// The newest message in a real chat with the same sticker. The phone can
    /// upload that one again, which it cannot do for a favourite by itself.
    pub fn sent_copy(&self, message_id: i64) -> Result<Option<i64>> {
        self.connection
            .query_row(
                "SELECT m.id FROM messages m JOIN chats c ON c.id = m.chat_id
                 WHERE m.kind = 6 AND m.deleted = 0 AND c.jid NOT IN (?2, 'status@broadcast')
                   AND m.hash = (SELECT hash FROM messages WHERE id = ?1) AND m.payload IS NOT NULL
                 ORDER BY m.time DESC LIMIT 1",
                params![message_id, CHAT],
                |row| row.get(0),
            )
            .optional()
    }

    /// The emoji you react with, the most used first. Lately used ones count,
    /// not those of years ago.
    pub fn favorite_emoji(&self, limit: usize) -> Result<Vec<String>> {
        let mut used: Vec<(String, u32)> = Vec::new();
        let mut statement = self.connection.prepare_cached(
            "SELECT emoji FROM reactions WHERE sender = 'me' AND emoji <> '' ORDER BY time DESC LIMIT 400",
        )?;
        for emoji in statement.query_map([], |row| row.get::<_, String>(0))? {
            let emoji = emoji?;
            // Phones differ in an invisible sign after some of them.
            let bare = |text: &str| text.replace('\u{FE0F}', "");
            match used.iter_mut().find(|(other, _)| bare(other) == bare(&emoji)) {
                Some((_, count)) => *count += 1,
                None => used.push((emoji, 1)),
            }
        }
        used.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        // Without that sign Windows draws the plain heart in one colour.
        let coloured = |emoji: String| if emoji == "\u{2764}" { "\u{2764}\u{FE0F}".to_owned() } else { emoji };
        Ok(used.into_iter().take(limit).map(|(emoji, _)| coloured(emoji)).collect())
    }

    /// A favourite chosen, or with no `payload` dropped, on the phone.
    pub fn sync_favorite(&mut self, hash: &str, time: i64, payload: Option<&[u8]>) -> Result<()> {
        let transaction = self.connection.transaction()?;
        match payload {
            None => {
                transaction.execute("DELETE FROM favorite_stickers WHERE hash = ?1", [hash])?;
            }
            Some(payload) => {
                transaction.execute(
                    "INSERT INTO favorite_stickers (hash, added) VALUES (?1, ?2)
                     ON CONFLICT (hash) DO UPDATE SET added = excluded.added",
                    params![hash, time],
                )?;
                let known = transaction
                    .query_row(
                        "SELECT 1 FROM messages WHERE kind = 6 AND hash = ?1 AND file IS NOT NULL LIMIT 1",
                        [hash],
                        |_| Ok(()),
                    )
                    .optional()?;
                if known.is_none() {
                    let mut message = NewMessage {
                        chat_id: chat_for(&transaction, CHAT, false)?,
                        sender: "phone".into(),
                        remote_id: hash.into(),
                        time,
                        kind: Kind::Sticker,
                        payload: Some(payload.to_vec()),
                        ..Default::default()
                    };
                    message.media.hash = hash.into();
                    insert(&transaction, &message)?;
                }
            }
        }
        transaction.commit()
    }
}

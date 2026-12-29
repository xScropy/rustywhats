//! What the network layer stores: contacts, history, messages and receipts.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Kind, Media, NewMessage, Quote, Result, Status, Store, insert};

/// A message identified by WhatsApp addresses instead of local ids.
#[derive(Clone, Debug)]
pub struct Incoming {
    pub chat: String,
    pub is_group: bool,
    /// Ignored for outgoing messages.
    pub sender: String,
    pub push_name: String,
    pub remote_id: String,
    pub time: i64,
    pub outgoing: bool,
    pub status: Status,
    pub kind: Kind,
    pub text: String,
    pub payload: Option<Vec<u8>>,
    pub thumb: Option<Vec<u8>>,
    pub media: Media,
    /// Reply target; its sender is an address, or "me".
    pub quote: Option<Quote>,
    pub forwarded: bool,
    pub mentions: Vec<String>,
    pub unread: bool,
}

/// Chat settings; `None` leaves a value unchanged.
#[derive(Clone, Debug, Default)]
pub struct ChatState {
    pub name: Option<String>,
    pub archived: Option<bool>,
    pub pinned: Option<bool>,
    pub muted_until: Option<i64>,
    pub unread: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    pub sender: String,
    pub remote_id: String,
}

impl Store {
    /// Records that two addresses are the same person, joining their chats.
    pub fn learn_aliases(&mut self, pairs: &[(String, String)]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (alias, jid) in pairs {
            learn_alias(&transaction, alias, jid)?;
        }
        transaction.commit()
    }

    pub fn set_contact(&mut self, jid: &str, saved: Option<&str>, push: Option<&str>) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let jid = canonical(&transaction, jid)?;
        set_contact(&transaction, &jid, saved, push)?;
        transaction.commit()
    }

    /// Saves one batch in a single commit and returns how many were new.
    pub fn save_incoming(&mut self, batch: &[Incoming]) -> Result<usize> {
        let transaction = self.connection.transaction()?;
        let mut added = 0;
        for message in batch {
            added += usize::from(save(&transaction, message)?);
        }
        transaction.commit()?;
        Ok(added)
    }

    /// Saves part of a chat's history with its settings, all or nothing.
    pub fn save_history(
        &mut self,
        jid: &str,
        is_group: bool,
        state: &ChatState,
        messages: &[Incoming],
    ) -> Result<usize> {
        let transaction = self.connection.transaction()?;
        let jid = canonical(&transaction, jid)?;
        let chat_id = chat_for(&transaction, &jid, is_group)?;
        let mut added = 0;
        for message in messages {
            added += usize::from(save(&transaction, message)?);
        }
        apply_state(&transaction, chat_id, state)?;
        transaction.commit()?;
        Ok(added)
    }

    /// Changes a chat's settings if the chat exists.
    pub fn set_chat_state(&mut self, jid: &str, state: &ChatState) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let jid = canonical(&transaction, jid)?;
        if let Some(chat_id) = find_chat(&transaction, &jid)? {
            apply_state(&transaction, chat_id, state)?;
        }
        transaction.commit()
    }

    /// Moves your own messages forward and returns the ones that changed.
    pub fn advance_remote(&mut self, chat: &str, ids: &[String], status: Status) -> Result<Vec<i64>> {
        let transaction = self.connection.transaction()?;
        let jid = canonical(&transaction, chat)?;
        let mut changed = Vec::new();
        if let Some(chat_id) = find_chat(&transaction, &jid)? {
            for remote_id in ids {
                let id: Option<i64> = transaction
                    .prepare_cached(
                        "UPDATE messages SET status = ?3
                         WHERE chat_id = ?1 AND remote_id = ?2 AND outgoing = 1 AND status < ?3
                         RETURNING id",
                    )?
                    .query_row(params![chat_id, remote_id, status as i64], |row| row.get(0))
                    .optional()?;
                if let Some(id) = id {
                    transaction.execute("DELETE FROM outbox WHERE message_id = ?1", [id])?;
                    changed.push(id);
                }
            }
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// The server's answer to one of your messages: accepted or refused.
    pub fn acknowledge(&mut self, remote_id: &str, accepted: bool) -> Result<Option<i64>> {
        let id: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM messages WHERE remote_id = ?1 AND outgoing = 1 AND status = 0")?
            .query_row([remote_id], |row| row.get(0))
            .optional()?;
        if let Some(id) = id {
            if accepted {
                self.advance_status(id, Status::Sent)?;
            } else {
                self.mark_failed(id)?;
            }
        }
        Ok(id)
    }

    /// Makes every queued message due, for when the connection returns.
    pub fn retry_now(&mut self) -> Result<()> {
        self.connection.execute("UPDATE outbox SET next_try = 0", [])?;
        Ok(())
    }

    pub fn keep_history_part(&mut self, data: &[u8]) -> Result<()> {
        self.connection.execute("INSERT INTO history_parts (data) VALUES (?1)", [data])?;
        Ok(())
    }

    pub fn next_history_part(&self) -> Result<Option<(i64, Vec<u8>)>> {
        self.connection
            .query_row("SELECT id, data FROM history_parts ORDER BY id LIMIT 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
    }

    pub fn finish_history_part(&mut self, id: i64) -> Result<()> {
        self.connection.execute("DELETE FROM history_parts WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Notes which account is linked. Chats of another account are removed, so
    /// two accounts never mix; returns whether that happened.
    pub fn use_account(&mut self, account: &str) -> Result<bool> {
        let known: Option<String> = self
            .connection
            .query_row("SELECT value FROM settings WHERE name = 'account'", [], |row| row.get(0))
            .optional()?;
        let other = known.is_some_and(|known| known != account);
        if other {
            self.clear()?;
        }
        self.connection.execute(
            "INSERT OR REPLACE INTO settings (name, value) VALUES ('account', ?1)",
            [account],
        )?;
        Ok(other)
    }

    /// Gives up on a queued message the server refused.
    pub fn mark_failed(&mut self, message_id: i64) -> Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM outbox WHERE message_id = ?1", [message_id])?;
        transaction.execute(
            "UPDATE messages SET status = ?2 WHERE id = ?1 AND status = ?3",
            params![message_id, Status::Failed as i64, Status::Waiting as i64],
        )?;
        transaction.commit()
    }

    /// Clears a chat's unread count and returns what was unread, so the
    /// senders can be told.
    pub fn take_unread(&mut self, chat_id: i64) -> Result<Vec<Unread>> {
        let transaction = self.connection.transaction()?;
        let unread = transaction
            .prepare_cached(
                "SELECT sender, remote_id FROM messages WHERE chat_id = ?1 AND outgoing = 0
                 ORDER BY time DESC, id DESC
                 LIMIT (SELECT unread FROM chats WHERE id = ?1)",
            )?
            .query_map([chat_id], |row| Ok(Unread { sender: row.get(0)?, remote_id: row.get(1)? }))?
            .collect::<Result<_>>()?;
        transaction.execute("UPDATE chats SET unread = 0 WHERE id = ?1", [chat_id])?;
        transaction.commit()?;
        Ok(unread)
    }

    pub fn chat_jid(&self, chat_id: i64) -> Result<String> {
        self.connection.query_row("SELECT jid FROM chats WHERE id = ?1", [chat_id], |row| row.get(0))
    }

    /// Groups still waiting for a name.
    pub fn unnamed_groups(&self) -> Result<Vec<String>> {
        self.connection
            .prepare("SELECT jid FROM chats WHERE is_group = 1 AND name = ?1")?
            .query_map([UNNAMED_GROUP], |row| row.get(0))?
            .collect()
    }

    /// Removes every chat, for when the account is unlinked.
    pub fn clear(&mut self) -> Result<()> {
        self.connection.execute_batch(
            "BEGIN;
             DELETE FROM outbox; DELETE FROM messages; DELETE FROM chats;
             DELETE FROM contacts; DELETE FROM aliases; DELETE FROM history_parts;
             DELETE FROM reactions; DELETE FROM pictures;
             DELETE FROM receipts; DELETE FROM members; DELETE FROM reshares;
             DELETE FROM scheduled; DELETE FROM sealed; DELETE FROM calls;
             DELETE FROM pins; DELETE FROM poll_votes; DELETE FROM blocked; DELETE FROM favorite_chats;
             DELETE FROM folder_chats; DELETE FROM reminders; DELETE FROM notes;
             DELETE FROM labels; DELETE FROM labelled;
             DELETE FROM settings WHERE name LIKE 'chat.look.%';
             DELETE FROM settings WHERE name = 'chats_loaded';
             INSERT INTO messages_search (messages_search) VALUES ('delete-all');
             COMMIT;",
        )
    }
}

const UNNAMED_GROUP: &str = "Group";

fn save(connection: &Connection, message: &Incoming) -> Result<bool> {
    let chat = canonical(connection, &message.chat)?;
    let chat_id = chat_for(connection, &chat, message.is_group)?;
    let sender = match message.outgoing {
        true => "me".to_owned(),
        false => canonical(connection, &message.sender)?,
    };
    if !message.outgoing && !message.push_name.is_empty() {
        set_contact(connection, &sender, None, Some(&message.push_name))?;
    }
    let new = NewMessage {
        chat_id,
        sender,
        remote_id: message.remote_id.clone(),
        time: message.time,
        outgoing: message.outgoing,
        status: message.status,
        kind: message.kind,
        text: message.text.clone(),
        payload: message.payload.clone(),
        thumb: message.thumb.clone(),
        media: message.media.clone(),
        file: None,
        quote: match &message.quote {
            Some(quote) => Some(Quote { sender: canonical(connection, &quote.sender)?, ..quote.clone() }),
            None => None,
        },
        forwarded: message.forwarded,
        mentions: message.mentions.clone(),
        unread: message.unread,
    };
    Ok(insert(connection, &new)?.is_some())
}

pub(super) fn canonical(connection: &Connection, jid: &str) -> Result<String> {
    let known: Option<String> = connection
        .prepare_cached("SELECT jid FROM aliases WHERE alias = ?1")?
        .query_row([jid], |row| row.get(0))
        .optional()?;
    Ok(known.unwrap_or_else(|| jid.to_owned()))
}

pub(super) fn find_chat(connection: &Connection, jid: &str) -> Result<Option<i64>> {
    connection
        .prepare_cached("SELECT id FROM chats WHERE jid = ?1")?
        .query_row([jid], |row| row.get(0))
        .optional()
}

pub(super) fn chat_for(connection: &Connection, jid: &str, is_group: bool) -> Result<i64> {
    if let Some(id) = find_chat(connection, jid)? {
        return Ok(id);
    }
    let name = if is_group { UNNAMED_GROUP.to_owned() } else { contact_name(connection, jid)? };
    connection
        .prepare_cached("INSERT INTO chats (jid, name, is_group) VALUES (?1, ?2, ?3) RETURNING id")?
        .query_row(params![jid, name, is_group], |row| row.get(0))
}

pub(super) fn known_name(connection: &Connection, jid: &str) -> Result<Option<String>> {
    let name: Option<String> = connection
        .prepare_cached(
            "SELECT coalesce(nullif(saved_name, ''), push_name) FROM contacts WHERE jid = ?1",
        )?
        .query_row([jid], |row| row.get(0))
        .optional()?;
    Ok(name.filter(|name| !name.is_empty()))
}

fn contact_name(connection: &Connection, jid: &str) -> Result<String> {
    Ok(known_name(connection, jid)?.unwrap_or_else(|| fallback_name(jid)))
}

/// A readable stand-in for someone whose name is unknown.
pub(super) fn fallback_name(jid: &str) -> String {
    match jid.split_once('@') {
        Some((number, "s.whatsapp.net")) => format!("+{number}"),
        _ => "Unknown contact".to_owned(),
    }
}

fn set_contact(connection: &Connection, jid: &str, saved: Option<&str>, push: Option<&str>) -> Result<()> {
    let changed = connection
        .prepare_cached(
            "INSERT INTO contacts (jid, saved_name, push_name)
             VALUES (?1, coalesce(?2, ''), coalesce(?3, ''))
             ON CONFLICT (jid) DO UPDATE SET
                 saved_name = coalesce(?2, saved_name), push_name = coalesce(?3, push_name)
             WHERE saved_name IS NOT coalesce(?2, saved_name)
                OR push_name IS NOT coalesce(?3, push_name)",
        )?
        .execute(params![jid, saved, push])?;
    if changed > 0 {
        connection
            .prepare_cached("UPDATE chats SET name = ?2 WHERE jid = ?1 AND is_group = 0")?
            .execute(params![jid, contact_name(connection, jid)?])?;
    }
    Ok(())
}

fn learn_alias(connection: &Connection, alias: &str, jid: &str) -> Result<()> {
    if alias == jid || canonical(connection, alias)? == jid {
        return Ok(());
    }
    connection
        .prepare_cached("INSERT OR REPLACE INTO aliases (alias, jid) VALUES (?1, ?2)")?
        .execute([alias, jid])?;

    let names: Option<(String, String)> = connection
        .prepare_cached("DELETE FROM contacts WHERE jid = ?1 RETURNING saved_name, push_name")?
        .query_row([alias], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    if let Some((saved, push)) = names {
        let given = |name: String| Some(name).filter(|name| !name.is_empty());
        set_contact(connection, jid, given(saved).as_deref(), given(push).as_deref())?;
    }
    connection
        .prepare_cached("UPDATE OR IGNORE messages SET quoted_sender = ?2 WHERE quoted_sender = ?1")?
        .execute([alias, jid])?;
    connection
        .prepare_cached("UPDATE OR IGNORE reactions SET sender = ?2 WHERE sender = ?1")?
        .execute([alias, jid])?;
    for table in ["receipts", "members", "reshares"] {
        connection
            .prepare_cached(&format!("UPDATE OR IGNORE {table} SET person = ?2 WHERE person = ?1"))?
            .execute([alias, jid])?;
        // What is left was already noted under the number.
        connection.prepare_cached(&format!("DELETE FROM {table} WHERE person = ?1"))?.execute([alias])?;
    }
    connection.prepare_cached("UPDATE OR IGNORE notes SET jid = ?2 WHERE jid = ?1")?.execute([alias, jid])?;
    connection.prepare_cached("UPDATE OR IGNORE labelled SET chat = ?2 WHERE chat = ?1")?.execute([alias, jid])?;
    connection.prepare_cached("UPDATE OR IGNORE pictures SET jid = ?2 WHERE jid = ?1")?.execute([alias, jid])?;
    // Ignored rows already exist under the other address and go with the chat.
    connection
        .prepare_cached("UPDATE OR IGNORE messages SET sender = ?2 WHERE sender = ?1")?
        .execute([alias, jid])?;

    let Some(old) = find_chat(connection, alias)? else { return Ok(()) };
    let Some(kept) = find_chat(connection, jid)? else {
        connection.execute(
            "UPDATE chats SET jid = ?2, name = ?3 WHERE id = ?1",
            params![old, jid, contact_name(connection, jid)?],
        )?;
        return Ok(());
    };
    connection.execute("UPDATE OR IGNORE messages SET chat_id = ?2 WHERE chat_id = ?1", [old, kept])?;
    connection.execute("UPDATE OR IGNORE reactions SET chat_id = ?2 WHERE chat_id = ?1", [old, kept])?;
    for table in ["receipts", "pins", "poll_votes", "folder_chats"] {
        connection.execute(&format!("UPDATE OR IGNORE {table} SET chat_id = ?2 WHERE chat_id = ?1"), [old, kept])?;
    }
    connection.execute(
        "UPDATE chats SET unread = unread + (SELECT unread FROM chats WHERE id = ?1),
             pinned = max(pinned, (SELECT pinned FROM chats WHERE id = ?1))
         WHERE id = ?2",
        [old, kept],
    )?;
    connection.execute(
        "UPDATE chats SET (last_time, last_text, last_outgoing) =
             (SELECT last_time, last_text, last_outgoing FROM chats WHERE id = ?1)
         WHERE id = ?2 AND last_time < (SELECT last_time FROM chats WHERE id = ?1)",
        [old, kept],
    )?;
    connection.execute(
        "DELETE FROM messages_search WHERE rowid IN (SELECT id FROM messages WHERE chat_id = ?1)",
        [old],
    )?;
    connection.execute("DELETE FROM chats WHERE id = ?1", [old])?;
    Ok(())
}

fn apply_state(connection: &Connection, chat_id: i64, state: &ChatState) -> Result<()> {
    connection
        .prepare_cached(
            "UPDATE chats SET name = coalesce(?2, name), archived = coalesce(?3, archived),
                 pinned = coalesce(?4, pinned), muted_until = coalesce(?5, muted_until),
                 unread = coalesce(?6, unread)
             WHERE id = ?1",
        )?
        .execute(params![
            chat_id,
            state.name.as_deref().filter(|name| !name.is_empty()),
            state.archived,
            state.pinned,
            state.muted_until,
            state.unread
        ])?;
    Ok(())
}

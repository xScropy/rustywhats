//! Contacts, their profiles and pictures.

use rusqlite::{OptionalExtension, Row, params};

use super::sync::{canonical, chat_for, fallback_name, find_chat};
use super::{Result, Store};
use crate::text::direction::normalize_for_search;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub jid: String,
    /// The name in your address book.
    pub saved_name: String,
    /// The name they chose.
    pub push_name: String,
    /// Without the "@".
    pub username: String,
    pub about: String,
}

impl Person {
    fn from_row(row: &Row) -> Result<Self> {
        Ok(Self {
            jid: row.get(0)?,
            saved_name: row.get(1)?,
            push_name: row.get(2)?,
            username: row.get(3)?,
            about: row.get(4)?,
        })
    }

    pub fn name(&self) -> String {
        [&self.saved_name, &self.push_name]
            .into_iter()
            .find(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| if self.username.is_empty() { fallback_name(&self.jid) } else { format!("@{}", self.username) })
    }

    /// The phone number, when WhatsApp has disclosed it.
    pub fn number(&self) -> Option<String> {
        let number = self.jid.strip_suffix("@s.whatsapp.net")?;
        Some(format!("+{number}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub picture_id: String,
    pub checked: i64,
    pub data: Option<Vec<u8>>,
}

const PERSON: &str = "SELECT jid, saved_name, push_name, username, about FROM contacts";

impl Store {
    pub fn person(&self, jid: &str) -> Result<Person> {
        let jid = canonical(&self.connection, jid)?;
        let found = self
            .connection
            .prepare_cached(&format!("{PERSON} WHERE jid = ?1"))?
            .query_row([&jid], Person::from_row)
            .optional()?;
        Ok(found.unwrap_or(Person { jid, ..Default::default() }))
    }

    /// Whoever a call is with, which may be a whole group.
    pub fn caller(&self, jid: &str) -> Result<Person> {
        let person = self.person(jid)?;
        if !person.jid.ends_with("@g.us") {
            return Ok(person);
        }
        let name = self.connection.query_row("SELECT name FROM chats WHERE jid = ?1", [&person.jid], |row| row.get(0));
        Ok(Person { saved_name: name.optional()?.unwrap_or_else(|| "Group".into()), ..person })
    }

    /// People whose name, username or number contains `query`.
    pub fn find_people(&self, query: &str, limit: usize) -> Result<Vec<Person>> {
        let wanted = normalize_for_search(query.trim().trim_start_matches('@'));
        let digits: String = wanted.chars().filter(char::is_ascii_digit).collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut people = Vec::new();
        let mut statement = self.connection.prepare_cached(&format!("{PERSON} ORDER BY saved_name = '', saved_name"))?;
        for person in statement.query_map([], Person::from_row)? {
            let person = person?;
            let named = [&person.saved_name, &person.push_name, &person.username]
                .into_iter()
                .any(|name| normalize_for_search(name).contains(&wanted));
            let numbered = digits.len() >= 4 && person.number().is_some_and(|number| number.contains(&digits));
            if named || numbered {
                people.push(person);
                if people.len() == limit {
                    break;
                }
            }
        }
        Ok(people)
    }

    pub fn set_profile(&mut self, jid: &str, username: Option<&str>, about: Option<&str>) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.connection.execute(
            "INSERT INTO contacts (jid, username, about) VALUES (?1, coalesce(?2, ''), coalesce(?3, ''))
             ON CONFLICT (jid) DO UPDATE SET
                 username = coalesce(?2, username), about = coalesce(?3, about)",
            params![jid, username, about],
        )?;
        Ok(())
    }

    /// The chat with this person, created if there is none yet.
    pub fn open_person(&mut self, jid: &str) -> Result<i64> {
        let jid = canonical(&self.connection, jid)?;
        if let Some(id) = find_chat(&self.connection, &jid)? {
            return Ok(id);
        }
        let id = chat_for(&self.connection, &jid, false)?;
        // What you chose for every new chat.
        self.connection.execute(
            "UPDATE chats SET lasts = coalesce((SELECT CAST(value AS INTEGER) FROM settings WHERE name = 'account.lasts'), 0) WHERE id = ?1",
            [id],
        )?;
        Ok(id)
    }

    /// The linked account's own address.
    pub fn account(&self) -> Result<Option<String>> {
        self.connection
            .query_row("SELECT value FROM settings WHERE name = 'account'", [], |row| row.get(0))
            .optional()
    }

    pub fn picture(&self, jid: &str) -> Result<Option<Picture>> {
        let jid = canonical(&self.connection, jid)?;
        self.connection
            .prepare_cached("SELECT picture_id, checked, data FROM pictures WHERE jid = ?1")?
            .query_row([jid], |row| {
                Ok(Picture { picture_id: row.get(0)?, checked: row.get(1)?, data: row.get(2)? })
            })
            .optional()
    }

    pub fn set_picture(&mut self, jid: &str, picture: &Picture) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.connection.execute(
            "INSERT OR REPLACE INTO pictures (jid, picture_id, checked, data) VALUES (?1, ?2, ?3, ?4)",
            params![jid, picture.picture_id, picture.checked, picture.data],
        )?;
        Ok(())
    }

    /// Notes that a stored picture was checked and is still current.
    pub fn confirm_picture(&mut self, jid: &str, now: i64) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.connection.execute("UPDATE pictures SET checked = ?2 WHERE jid = ?1", params![jid, now])?;
        Ok(())
    }

    /// Makes a picture due for another look, because its owner changed it.
    pub fn expire_picture(&mut self, jid: &str) -> Result<()> {
        let jid = canonical(&self.connection, jid)?;
        self.connection
            .execute("UPDATE pictures SET checked = 0, picture_id = '' WHERE jid = ?1", [jid])?;
        Ok(())
    }
}

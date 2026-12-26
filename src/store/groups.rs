//! Who is in a group, and what you may do there.

use rusqlite::params;

use super::people::Person;
use super::sync::{canonical, find_chat};
use super::{Result, Store};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member {
    pub person: Person,
    pub admin: bool,
}

/// What you may do in a group. Nothing until it is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights {
    pub known: bool,
    pub admin: bool,
    pub rename: bool,
    pub add: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    /// Without you: admins first, then by name.
    pub members: Vec<Member>,
    pub rights: Rights,
}

impl Rights {
    fn to_column(self) -> i64 {
        [self.known, self.admin, self.rename, self.add].iter().enumerate().map(|(bit, on)| i64::from(*on) << bit).sum()
    }

    fn from_column(value: i64) -> Self {
        let on = |bit: i64| value >> bit & 1 == 1;
        Self { known: on(0), admin: on(1), rename: on(2), add: on(3) }
    }
}

impl Store {
    /// Notes who among a group's members is an admin, and what you may do.
    pub fn set_admins(&mut self, chat: &str, admins: &[String], rights: Rights) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let chat = canonical(&transaction, chat)?;
        if let Some(chat_id) = find_chat(&transaction, &chat)? {
            transaction.execute("UPDATE members SET admin = 0 WHERE chat_id = ?1", [chat_id])?;
            for admin in admins {
                let admin = canonical(&transaction, admin)?;
                transaction.execute("UPDATE members SET admin = 1 WHERE chat_id = ?1 AND person = ?2", params![chat_id, admin])?;
            }
            transaction.execute("UPDATE chats SET rights = ?2 WHERE id = ?1", params![chat_id, rights.to_column()])?;
        }
        transaction.commit()
    }

    pub fn group(&self, chat_id: i64) -> Result<Group> {
        let rights = self.connection.query_row("SELECT rights FROM chats WHERE id = ?1", [chat_id], |row| row.get(0))?;
        let mut admins = self.connection.prepare_cached("SELECT person FROM members WHERE chat_id = ?1 AND admin = 1")?;
        let admins: Vec<String> = admins.query_map([chat_id], |row| row.get(0))?.collect::<Result<_>>()?;
        let member = |person: Person| Member { admin: admins.contains(&person.jid), person };
        let mut members: Vec<Member> = self.members(chat_id)?.into_iter().map(member).collect();
        // Names stay in order within each part.
        members.sort_by_key(|member| !member.admin);
        Ok(Group { members, rights: Rights::from_column(rights) })
    }
}

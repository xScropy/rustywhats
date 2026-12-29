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

/// What a group's admins decide for everyone in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Only admins write.
    Announce,
    /// Only admins change name, picture and description.
    Locked,
    AllAdd,
    AllLink,
    /// Joining by link waits for an admin.
    Approval,
    /// Whoever comes sees recent messages.
    History,
}

impl Rule {
    pub const ALL: [Self; 6] = [Self::Announce, Self::Locked, Self::AllAdd, Self::AllLink, Self::Approval, Self::History];
}

/// Which rules are on, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules(i64);

impl Rules {
    pub fn has(self, rule: Rule) -> bool {
        self.0 >> rule as i64 & 1 == 1
    }

    pub fn set(&mut self, rule: Rule, on: bool) {
        self.0 = self.0 & !(1 << rule as i64) | i64::from(on) << rule as i64;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    /// Without you: admins first, then by name.
    pub members: Vec<Member>,
    pub rights: Rights,
    pub rules: Rules,
    pub description: String,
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

    pub fn set_about(&mut self, chat: &str, description: &str, rules: Rules) -> Result<()> {
        let chat = canonical(&self.connection, chat)?;
        let change = "UPDATE chats SET description = ?2, rules = ?3 WHERE jid = ?1";
        self.connection.execute(change, params![chat, description, rules.0]).map(drop)
    }

    pub fn group(&self, chat_id: i64) -> Result<Group> {
        let (rights, rules, description) = self.connection.query_row(
            "SELECT rights, rules, description FROM chats WHERE id = ?1",
            [chat_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let mut admins = self.connection.prepare_cached("SELECT person FROM members WHERE chat_id = ?1 AND admin = 1")?;
        let admins: Vec<String> = admins.query_map([chat_id], |row| row.get(0))?.collect::<Result<_>>()?;
        let member = |person: Person| Member { admin: admins.contains(&person.jid), person };
        let mut members: Vec<Member> = self.members(chat_id)?.into_iter().map(member).collect();
        // Names stay in order within each part.
        members.sort_by_key(|member| !member.admin);
        Ok(Group { members, rights: Rights::from_column(rights), rules: Rules(rules), description })
    }
}

//! The accounts on this computer. Each has its own folder with its own
//! database and session, and only one is open at a time.

use std::path::{Path, PathBuf};

const INDEX: &str = "accounts.txt";
/// The first account lives in the data folder itself.
const FIRST: &str = ".";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    folder: String,
    /// Empty until a phone has been linked.
    pub jid: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Accounts {
    root: PathBuf,
    list: Vec<Account>,
    open: usize,
}

impl Accounts {
    /// Reads the index. Without one, or with a damaged one, the folders
    /// themselves say which accounts there are.
    pub fn load(root: PathBuf) -> Self {
        let text = std::fs::read_to_string(root.join(INDEX)).unwrap_or_default();
        let mut accounts = Self { root, list: Vec::new(), open: 0 };
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            let [mark, folder, jid, name] = parts[..] else { continue };
            if !is_ours(folder) || accounts.list.iter().any(|known| known.folder == folder) {
                continue;
            }
            if mark == "*" {
                accounts.open = accounts.list.len();
            }
            accounts.list.push(Account { folder: folder.into(), jid: jid.into(), name: name.into() });
        }
        let found = std::fs::read_dir(accounts.root.join("accounts")).into_iter().flatten().flatten();
        let mut folders = vec![FIRST.to_owned()];
        folders.extend(found.filter(|entry| entry.path().join("chats.db").exists()).filter_map(|entry| {
            Some(format!("accounts/{}", entry.file_name().to_str()?)).filter(|folder| is_ours(folder))
        }));
        for folder in folders {
            if !accounts.list.iter().any(|known| known.folder == folder) {
                accounts.list.push(Account { folder, jid: String::new(), name: String::new() });
            }
        }
        accounts
    }

    pub fn list(&self) -> &[Account] {
        &self.list
    }

    pub fn open_index(&self) -> usize {
        self.open
    }

    /// The open account's folder.
    pub fn folder(&self) -> PathBuf {
        self.path(&self.list[self.open])
    }

    fn path(&self, account: &Account) -> PathBuf {
        if account.folder == FIRST { self.root.clone() } else { self.root.join(&account.folder) }
    }

    /// Notes who the open account belongs to; returns whether that is news.
    pub fn note_open(&mut self, jid: &str, name: &str) -> bool {
        let clean = |text: &str| -> String { text.chars().filter(|c| !c.is_control()).collect() };
        let (jid, name) = (clean(jid), clean(name));
        let account = &mut self.list[self.open];
        if account.jid == jid && account.name == name {
            return false;
        }
        (account.jid, account.name) = (jid, name);
        true
    }

    /// Makes room for another account and opens it.
    pub fn add(&mut self) {
        // One still waiting for its phone serves as well as a new one.
        if let Some(empty) = self.list.iter().position(|account| account.jid.is_empty()) {
            self.open = empty;
            return;
        }
        let taken = |folder: &str| {
            self.list.iter().any(|account| account.folder == folder) || self.root.join(folder).exists()
        };
        let folder = (2..).map(|number| format!("accounts/{number}")).find(|folder| !taken(folder));
        self.list.push(Account { folder: folder.unwrap_or_default(), jid: String::new(), name: String::new() });
        self.open = self.list.len() - 1;
    }

    pub fn switch_to(&mut self, index: usize) {
        if index < self.list.len() {
            self.open = index;
        }
    }

    /// Takes accounts nobody is linked to off the list, except the open one,
    /// and removes the folders made for them.
    pub fn tidy(&mut self) {
        let open = self.list[self.open].folder.clone();
        for account in std::mem::take(&mut self.list) {
            if account.jid.is_empty() && account.folder != FIRST && account.folder != open {
                // Only ever a folder this list made itself.
                let _ = std::fs::remove_dir_all(self.path(&account));
            } else {
                self.list.push(account);
            }
        }
        self.open = self.list.iter().position(|account| account.folder == open).unwrap_or(0);
    }

    pub fn save(&self) -> std::io::Result<()> {
        let line = |(index, account): (usize, &Account)| {
            let mark = if index == self.open { "*" } else { "" };
            format!("{mark}\t{}\t{}\t{}\n", account.folder, account.jid, account.name)
        };
        let text: String = self.list.iter().enumerate().map(line).collect();
        // Replaced in one step, so a power cut leaves the old list or the new.
        let part = self.root.join(format!("{INDEX}.new"));
        std::fs::write(&part, text)?;
        std::fs::rename(part, self.root.join(INDEX))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Whether the index names a folder this program makes, and nothing else.
fn is_ours(folder: &str) -> bool {
    folder == FIRST
        || folder.strip_prefix("accounts/").is_some_and(|number| {
            !number.is_empty() && number.len() < 9 && number.bytes().all(|digit| digit.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rustywhats-accounts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn the_first_account_stays_where_it_was() {
        let root = root("first");
        let mut accounts = Accounts::load(root.clone());
        assert_eq!((accounts.list().len(), accounts.folder()), (1, root.clone()));
        assert!(accounts.note_open("1@s.whatsapp.net", "سارة\tأ\n"));
        assert!(!accounts.note_open("1@s.whatsapp.net", "سارةأ"));
        accounts.add();
        assert_eq!(accounts.folder(), root.join("accounts/2"));
        std::fs::create_dir_all(accounts.folder()).unwrap();
        accounts.note_open("2@s.whatsapp.net", "Omar");
        accounts.save().unwrap();
        let again = Accounts::load(root.clone());
        assert_eq!((again.list(), again.open_index()), (accounts.list(), 1));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_account_never_linked_leaves_nothing_behind() {
        let root = root("tidy");
        let mut accounts = Accounts::load(root.clone());
        accounts.note_open("1@s.whatsapp.net", "A");
        accounts.add();
        let empty = accounts.folder();
        std::fs::create_dir_all(&empty).unwrap();
        accounts.add();
        assert_eq!((accounts.folder(), accounts.list().len()), (empty.clone(), 2), "the empty one is used again");
        accounts.switch_to(0);
        accounts.tidy();
        assert!(!empty.exists() && root.exists());
        assert_eq!((accounts.list().len(), accounts.folder()), (1, root.clone()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_damaged_index_loses_no_account_and_reaches_no_other_folder() {
        let root = root("damaged");
        std::fs::create_dir_all(root.join("accounts/7")).unwrap();
        std::fs::write(root.join("accounts/7/chats.db"), "").unwrap();
        std::fs::write(root.join(INDEX), "*\t../..\tx\ty\n*\taccounts/../..\tx\ty\n*\tC:/\tx\ty\nrubbish\n").unwrap();
        let accounts = Accounts::load(root.clone());
        let folders: Vec<&str> = accounts.list().iter().map(|account| account.folder.as_str()).collect();
        assert_eq!((folders, accounts.folder()), (vec![".", "accounts/7"], root.clone()));
        std::fs::remove_dir_all(root).unwrap();
    }
}

//! Which chats the list shows.

use crate::store::Chat;
use crate::store::folders::Folder;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unread,
    Groups,
    Favorites,
    Archived,
    Folder(i64),
    /// Chats with this label.
    Label(i64),
}

impl Filter {
    pub fn shows(self, chat: &Chat, folders: &[Folder]) -> bool {
        match self {
            Self::Folder(id) => folders.iter().any(|folder| folder.id == id && folder.holds(chat)),
            Self::Archived => chat.archived,
            _ if chat.archived => false,
            Self::All => true,
            Self::Unread => chat.unread > 0,
            Self::Groups => chat.is_group,
            Self::Favorites => chat.favorite,
            Self::Label(key) => chat.labels.iter().any(|label| label.key == key),
        }
    }

    /// Said when it shows nothing.
    pub fn when_empty(self) -> &'static str {
        match self {
            Self::All => "No chats yet",
            Self::Unread => "No unread chats",
            Self::Groups => "No groups",
            Self::Favorites => "No favourites. Right-click a chat to add it",
            Self::Archived => "No archived chats",
            Self::Label(_) => "No chat has this label",
            Self::Folder(_) => "Right-click a chat, or this folder, to fill it",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archived_chat_is_only_in_its_own_place() {
        const ALL: [Filter; 5] = [Filter::All, Filter::Unread, Filter::Groups, Filter::Favorites, Filter::Archived];
        let chat = Chat { id: 7, archived: true, unread: 2, is_group: true, favorite: true, ..Default::default() };
        let shown = |chat: &Chat| ALL.into_iter().filter(|filter| filter.shows(chat, &[])).collect::<Vec<_>>();
        assert_eq!(shown(&chat), [Filter::Archived]);
        assert_eq!(shown(&Chat { archived: false, ..chat.clone() }).len(), 4);
        let folders = [Folder { id: 1, name: "شغل".into(), chats: vec![7], ..Default::default() }];
        assert!(Filter::Folder(1).shows(&chat, &folders) && !Filter::Folder(2).shows(&chat, &folders));
    }
}

//! What a right click offers, on a message, a chat or anything else.

use windows::Win32::Foundation::HWND;

use super::super::menu::{self, Line, Look, Pick};
use super::super::text::icon;
use super::actions::{Choice, EDITABLE, offered_name};
use super::clock;
use super::folders::Naming;
use crate::link::GroupChange;
use crate::store::chats::ChatChange;
use crate::store::groups::Member;
use crate::store::{Chat, Kind, Message, Status};
use crate::text::parts;

/// One thing to choose; `offered` says whether it applies here.
pub(super) struct Offer {
    offered: bool,
    line: Line,
    choice: Choice,
}

fn offer(offered: bool, icon: &'static str, text: impl Into<String>, choice: Choice) -> Offer {
    Offer { offered, line: Line { icon, text: text.into(), danger: false, apart: false }, choice }
}

impl Offer {
    /// Starts a new part of the menu.
    fn apart(mut self) -> Self {
        self.line.apart = true;
        self
    }

    fn danger(mut self) -> Self {
        self.line.danger = true;
        self
    }
}

/// Shows the offers at the mouse and waits for a choice.
fn run(hwnd: HWND, look: &Look, offers: Vec<Offer>) -> Option<Choice> {
    // A line that is left out must not take the gap before it along.
    let mut apart = false;
    let mut lines = Vec::new();
    let mut choices = Vec::new();
    for Offer { offered, mut line, choice } in offers {
        apart |= line.apart;
        if offered {
            line.apart = std::mem::take(&mut apart);
            lines.push(line);
            choices.push(choice);
        }
    }
    match menu::run(hwnd, look, lines, &[])? {
        Pick::Line(at) => choices.into_iter().nth(at),
        Pick::Emoji(_) => None,
    }
}

pub(super) struct ChatMenu {
    pub chat: Chat,
    /// Changes need the connection.
    pub online: bool,
}

impl ChatMenu {
    pub(super) fn run(self, hwnd: HWND, look: &Look) -> Option<Choice> {
        use ChatChange::{Archived, Blocked, Favorite, MutedUntil, Pinned, Unread};
        let chat = &self.chat;
        let is_muted = chat.muted_until > clock::now();
        let change = |change| Choice::Chat(chat.id, change);
        let on = self.online;
        let offers = vec![
            offer(on && chat.unread == 0, icon::UNREAD, "Mark as unread", change(Unread(true))),
            offer(on && chat.unread > 0, icon::DONE, "Mark as read", Choice::ReadChat(chat.id)),
            offer(on && !chat.pinned && !chat.archived, icon::PIN, "Pin to the top", change(Pinned(true))),
            offer(on && chat.pinned, icon::UNPIN, "Unpin", change(Pinned(false))),
            offer(on && !is_muted, icon::QUIET, "Mute…", Choice::AskMute(chat.id)),
            offer(on && is_muted, icon::BELL, "Unmute", change(MutedUntil(0))),
            offer(on && !chat.favorite, icon::STAR, "Add to favourites", change(Favorite(true))),
            offer(on && chat.favorite, icon::STAR_FULL, "Remove from favourites", change(Favorite(false))),
            offer(true, icon::FOLDER, "Folders…", Choice::AskFolders(chat.id)),
            offer(on && !chat.archived, icon::ARCHIVE, "Archive", change(Archived(true))),
            offer(on && chat.archived, icon::ARCHIVE, "Take out of the archive", change(Archived(false))),
            offer(true, icon::DETAILS, "Details", Choice::Details(chat.id)).apart(),
            offer(on && !chat.is_group && !chat.blocked, icon::BLOCK, "Block…", Choice::AskBlock(chat.id, chat.name.clone())).danger(),
            offer(on && chat.blocked, icon::BLOCK, "Unblock", change(Blocked(false))),
        ];
        run(hwnd, look, offers)
    }
}

pub(super) struct Menu {
    message_id: i64,
    has_text: bool,
    editable: bool,
    mine: bool,
    deleted: bool,
    /// Something this app holds enough of to send again.
    can_forward: bool,
    /// The name to offer when saving its file.
    file_name: Option<String>,
    is_sticker: bool,
    starred: bool,
    /// Taken by WhatsApp, so it can be pinned and starred.
    is_sent: bool,
    remind_at: i64,
    pub pinned: bool,
    /// The part of its text that is marked.
    pub marked: Option<String>,
    /// The quick reactions over the lines.
    pub quick: Vec<String>,
}

impl Menu {
    pub(super) fn of(message: &Message, now: i64) -> Self {
        Self {
            message_id: message.id,
            has_text: !message.text.is_empty(),
            editable: message.outgoing
                && message.kind == Kind::Text
                && !message.deleted
                && message.status >= Status::Sent
                && now - message.time < EDITABLE,
            mine: message.outgoing && message.status >= Status::Sent && !message.deleted,
            deleted: message.deleted,
            can_forward: !message.deleted && message.kind != Kind::Other && message.media.once == 0,
            is_sticker: message.kind == Kind::Sticker && !message.media.hash.is_empty(),
            file_name: if message.deleted || message.media.once > 0 { None } else { offered_name(message) },
            starred: message.starred,
            is_sent: !message.deleted && (!message.outgoing || message.status >= Status::Sent),
            remind_at: message.remind_at,
            pinned: false,
            marked: None,
            quick: Vec::new(),
        }
    }

    pub(super) fn can_forward(&self) -> bool {
        self.can_forward
    }

    pub(super) fn is_editable(&self) -> bool {
        self.editable
    }

    pub(super) fn run(self, hwnd: HWND, look: &Look) -> Option<Choice> {
        let id = self.message_id;
        let marked = self.marked.clone().unwrap_or_default();
        let has_marked = self.marked.is_some();
        let offers = vec![
            offer(has_marked, icon::COPY, "Copy selected text", Choice::CopyText(marked.clone())),
            offer(has_marked && !self.deleted, icon::QUOTE, "Quote selected text", Choice::Quote(id, marked)),
            offer(!self.deleted, icon::REPLY, "Reply", Choice::Reply(id)).apart(),
            offer(self.can_forward, icon::FORWARD, "Forward…", Choice::Forward(id)),
            offer(self.has_text && !has_marked, icon::COPY, "Copy", Choice::Copy(id)),
            offer(self.editable, icon::EDIT, "Edit", Choice::Edit(id)),
            offer(self.file_name.is_some(), icon::SAVE, "Save as…", Choice::AskSaveAs(id, self.file_name.clone().unwrap_or_default())),
            offer(self.is_sent && !self.starred, icon::STAR, "Star", Choice::Star(id, true)).apart(),
            offer(self.is_sent && self.starred, icon::STAR_FULL, "Remove star", Choice::Star(id, false)),
            offer(self.is_sent && !self.pinned, icon::PIN, "Pin…", Choice::AskPin(id)),
            offer(self.is_sent && self.pinned, icon::UNPIN, "Unpin", Choice::Pin(id, 0)),
            offer(self.remind_at == 0 && !self.deleted, icon::CLOCK, "Remind me…", Choice::AskRemind(id)),
            offer(self.remind_at > 0, icon::CLOCK, "Cancel the reminder", Choice::Remind(id, 0)),
            offer(self.is_sticker, icon::HEART, "Add to or remove from favourites", Choice::FavoriteSticker(id)),
            offer(self.mine, icon::DETAILS, "Who has seen it", Choice::Info(id)),
            offer(true, icon::SELECT, "Select", Choice::Choose(id)).apart(),
            offer(true, icon::DELETE, "Delete on this computer", Choice::DeleteHere(id)).danger(),
            offer(self.mine, icon::DELETE, "Delete for everyone…", Choice::AskRevoke(id)).danger(),
        ];
        let (mut lines, mut choices, mut apart) = (Vec::new(), Vec::new(), false);
        for Offer { offered, mut line, choice } in offers {
            apart |= line.apart;
            if offered {
                line.apart = std::mem::take(&mut apart);
                lines.push(line);
                choices.push(choice);
            }
        }
        let quick = if self.deleted { &[][..] } else { &self.quick };
        match menu::run(hwnd, look, lines, quick)? {
            Pick::Line(at) => choices.into_iter().nth(at),
            Pick::Emoji(at) => Some(quick.get(at).map_or(Choice::React(id), |emoji| Choice::Quick(id, emoji.clone()))),
        }
    }
}

pub(super) fn tray(hwnd: HWND, look: &Look) -> Option<Choice> {
    let quit = offer(true, icon::CLOSE, "Quit", Choice::Quit).apart();
    run(hwnd, look, vec![offer(true, icon::CHATS, "Open RustyWhats", Choice::Open), quit])
}

pub(super) fn contacts(hwnd: HWND, look: &Look, cards: Vec<parts::Card>) -> Option<Choice> {
    let line = |card: parts::Card| offer(true, icon::PERSON, format!("{}  {}", card.name, card.number), Choice::Person(card.jid));
    run(hwnd, look, cards.into_iter().map(line).collect())
}

pub(super) fn sticker(hwnd: HWND, look: &Look, hash: String, favorite: bool) -> Option<Choice> {
    let place = |by| Choice::MoveSticker(hash.clone(), by);
    let offers = vec![
        offer(favorite, icon::UP, "Move to the front", place(None)),
        offer(favorite, icon::LEFT, "Move one back", place(Some(-1))),
        offer(favorite, icon::RIGHT, "Move one on", place(Some(1))),
        offer(favorite, icon::HEART, "Remove from favourites", Choice::ToggleSticker(hash.clone())).danger().apart(),
        offer(!favorite, icon::HEART, "Add to favourites", Choice::ToggleSticker(hash.clone())),
    ];
    run(hwnd, look, offers)
}

pub(super) fn delete(hwnd: HWND, look: &Look, messages: Vec<i64>, all_mine: bool) -> Option<Choice> {
    let count = messages.len();
    let here = Choice::DeleteAll { messages: messages.clone(), for_everyone: false };
    let offers = vec![
        offer(true, icon::DELETE, format!("Delete {count} on this computer"), here).danger(),
        offer(all_mine, icon::DELETE, format!("Delete {count} for everyone"), Choice::DeleteAll { messages, for_everyone: true }).danger(),
    ];
    run(hwnd, look, offers)
}

pub(super) fn remind(hwnd: HWND, look: &Look, message_id: i64) -> Option<Choice> {
    let now = clock::now();
    let at = |time| Choice::Remind(message_id, time);
    let evening = clock::at(now, 0, 20 * 60);
    let offers = vec![
        offer(true, icon::CLOCK, "In an hour", at(now + 3_600)),
        offer(true, icon::CLOCK, "In 3 hours", at(now + 3 * 3_600)),
        offer(evening > now + 3_600, icon::CLOCK, "This evening at 8", at(evening)),
        offer(true, icon::CLOCK, "Tomorrow at 9 AM", at(clock::at(now, 1, 9 * 60))),
        offer(true, icon::CLOCK, "In a week at 9 AM", at(clock::at(now, 7, 9 * 60))),
    ];
    run(hwnd, look, offers)
}

pub(super) fn folders(hwnd: HWND, look: &Look, chat_id: i64, folders: Vec<(i64, String, bool)>) -> Option<Choice> {
    let line = |(folder, name, is_in): (i64, String, bool)| {
        let symbol = if is_in { icon::DONE } else { icon::FOLDER };
        offer(true, symbol, name, Choice::PutInFolder { folder, chat_id, on: !is_in })
    };
    let mut offers: Vec<Offer> = folders.into_iter().map(line).collect();
    offers.push(offer(true, icon::ADD, "New folder…", Choice::NameFolder(Naming::New { chat_id })).apart());
    run(hwnd, look, offers)
}

pub(super) fn folder(hwnd: HWND, look: &Look, id: i64) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::EDIT, "Rename the folder", Choice::NameFolder(Naming::Folder(id))),
        offer(true, icon::DELETE, "Delete the folder, not its chats", Choice::DeleteFolder(id)).danger(),
    ];
    run(hwnd, look, offers)
}

pub(super) fn photos(hwnd: HWND, look: &Look, photos: &[usize]) -> Option<Choice> {
    let line = |(at, index): (usize, &usize)| offer(true, icon::PHOTO, format!("Change photo {}", at + 1), Choice::EditPhoto(*index));
    run(hwnd, look, photos.iter().enumerate().map(line).collect())
}

pub(super) fn attach(hwnd: HWND, look: &Look) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::PHOTO, "Photos, videos and files", Choice::PickFiles),
        offer(true, icon::POLL, "Poll", Choice::Poll),
    ];
    run(hwnd, look, offers)
}

pub(super) fn member(hwnd: HWND, look: &Look, chat_id: i64, member: Member, admin: bool) -> Option<Choice> {
    let jid = member.person.jid;
    let change = |change| Choice::Group(chat_id, change);
    let offers = vec![
        offer(true, icon::CHATS, "Send a message", Choice::Person(jid.clone())),
        offer(admin && !member.admin, icon::ADMIN, "Make an admin", change(GroupChange::Admin(jid.clone(), true))).apart(),
        offer(admin && member.admin, icon::ADMIN, "No longer an admin", change(GroupChange::Admin(jid.clone(), false))),
        offer(admin, icon::EXIT, "Remove from the group", change(GroupChange::Remove(jid))).danger(),
    ];
    run(hwnd, look, offers)
}

pub(super) fn mute(hwnd: HWND, look: &Look, chat_id: i64) -> Option<Choice> {
    let now = clock::now();
    let until = |time| Choice::Chat(chat_id, ChatChange::MutedUntil(time));
    let offers = vec![
        offer(true, icon::QUIET, "For 8 hours", until(now + 8 * 3_600)),
        offer(true, icon::QUIET, "For a week", until(now + 7 * 86_400)),
        offer(true, icon::QUIET, "Always", until(i64::MAX)),
    ];
    run(hwnd, look, offers)
}

pub(super) fn pin(hwnd: HWND, look: &Look, message_id: i64) -> Option<Choice> {
    let days = |days: u32| Choice::Pin(message_id, days * 86_400);
    let offers = vec![
        offer(true, icon::PIN, "For everyone, 24 hours", days(1)),
        offer(true, icon::PIN, "For everyone, 7 days", days(7)),
        offer(true, icon::PIN, "For everyone, 30 days", days(30)),
    ];
    run(hwnd, look, offers)
}

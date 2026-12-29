//! What a right click offers, on a message, a chat or anything else.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{WM_COPY, WM_CUT, WM_PASTE};

use super::super::menu::{self, Line, Look, Pick};
use super::super::rail::Place;
use super::super::text::icon;
use super::actions::{Choice, EDITABLE, offered_name};
use super::clock;
use super::folders::Naming;
use super::searching::{TIMES, TYPES};
use crate::store::folders::{Folder, Reason};
use crate::link::{CommunityChange, GroupChange, LOOKS};
use crate::store::labels::{Label, LabelChange, Labelled, QuickReply};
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
            offer(true, icon::COLUMN, "Open beside the other chat", Choice::Beside(chat.id)),
            offer(true, icon::FLOAT, "Open in its own window", Choice::Window(chat.id)),
            offer(true, icon::FOLDER, "Folders…", Choice::AskFolders(chat.id)).apart(),
            offer(true, icon::LABEL, "Labels…", Choice::AskLabels(Labelled::Chat(chat.id))),
            offer(on && !chat.archived, icon::ARCHIVE, "Archive", change(Archived(true))),
            offer(on && chat.archived, icon::ARCHIVE, "Take out of the archive", change(Archived(false))),
            offer(true, icon::DETAILS, "Details", Choice::Details(chat.id)).apart(),
            offer(on, icon::CLOCK, "Disappearing messages…", Choice::AskLasts(chat.id)),
            offer(true, icon::PHOTO, "Picture behind this chat…", Choice::AskBackground(chat.id)),
            offer(true, icon::EDIT, "Colour of this chat…", Choice::AskLook(chat.id)),
            offer(on, icon::CLEAR, "Clear the chat…", Choice::AskEmpty { chat_id: chat.id, name: chat.name.clone(), whole: false }).danger().apart(),
            offer(on, icon::DELETE, "Delete the chat…", Choice::AskEmpty { chat_id: chat.id, name: chat.name.clone(), whole: true }).danger(),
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
    has_reactions: bool,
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
    /// In a group, a message of someone else.
    pub can_report: bool,
    /// Admins wrote it to a whole community.
    pub can_comment: bool,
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
            has_reactions: !message.reactions.is_empty() && !message.deleted,
            deleted: message.deleted,
            can_forward: !message.deleted && message.kind != Kind::Other && message.media.once == 0,
            is_sticker: message.kind == Kind::Sticker && !message.media.hash.is_empty(),
            file_name: if message.deleted || message.media.once > 0 { None } else { offered_name(message) },
            starred: message.starred,
            is_sent: !message.deleted && (!message.outgoing || message.status >= Status::Sent),
            remind_at: message.remind_at,
            pinned: false,
            can_report: false,
            can_comment: false,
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
        let info = match (self.mine, self.has_reactions) {
            (true, true) => "Who has seen it and reacted",
            (true, false) => "Who has seen it",
            _ => "Who reacted",
        };
        let offers = vec![
            offer(has_marked, icon::COPY, "Copy selected text", Choice::CopyText(marked.clone())),
            offer(has_marked && !self.deleted, icon::QUOTE, "Quote selected text", Choice::Quote(id, marked)),
            offer(!self.deleted, icon::REPLY, "Reply", Choice::Reply(id)).apart(),
            offer(self.can_comment, icon::UNREAD, "Comment…", Choice::NameFolder(Naming::Comment(id))),
            offer(self.can_forward, icon::FORWARD, "Forward…", Choice::Forward(id)),
            offer(self.has_text && !has_marked, icon::COPY, "Copy", Choice::Copy(id)),
            offer(self.editable, icon::EDIT, "Edit", Choice::Edit(id)),
            offer(self.file_name.is_some(), icon::SAVE, "Save as…", Choice::AskSaveAs(id, self.file_name.clone().unwrap_or_default())),
            offer(self.is_sent && !self.starred, icon::STAR, "Star", Choice::Star(id, true)).apart(),
            offer(self.is_sent && self.starred, icon::STAR_FULL, "Remove star", Choice::Star(id, false)),
            offer(self.is_sent && !self.pinned, icon::PIN, "Pin…", Choice::AskPin(id)),
            offer(self.is_sent && self.pinned, icon::UNPIN, "Unpin", Choice::Pin(id, 0)),
            offer(self.is_sent, icon::LABEL, "Labels…", Choice::AskLabels(Labelled::Message(id))),
            offer(self.has_text && !self.deleted, icon::QUOTE, "Keep as a quick reply…", Choice::KeepAnswer(id)),
            offer(self.remind_at == 0 && !self.deleted, icon::CLOCK, "Remind me…", Choice::AskRemind(id)),
            offer(self.remind_at > 0, icon::CLOCK, "Cancel the reminder", Choice::Remind(id, 0)),
            offer(self.is_sticker, icon::HEART, "Add to or remove from favourites", Choice::FavoriteSticker(id)),
            offer(self.mine || self.has_reactions, icon::DETAILS, info, Choice::Info(id)),
            offer(self.can_report, icon::ADMIN, "Show it to the group's admins", Choice::Report(id)),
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

/// What the button over the folders opens.
pub(super) fn places(hwnd: HWND, look: &Look, own: Option<String>, new_statuses: bool, moving: usize) -> Option<Choice> {
    let transfers = if moving > 0 { format!("Downloads and uploads  ·  {moving} now") } else { "Downloads and uploads".into() };
    let statuses = if new_statuses { "Statuses  ·  new" } else { "Statuses" };
    let offers = vec![
        offer(own.is_some(), icon::PERSON, own.unwrap_or_default(), Choice::Go(Place::Me)),
        offer(true, icon::PEOPLE, "New group…", Choice::NewGroup).apart(),
        offer(true, icon::LINK, "Join a group by its link…", Choice::NameFolder(Naming::Invite)),
        offer(true, icon::PEOPLE, "Communities", Choice::Go(Place::Communities)),
        offer(true, icon::STATUSES, statuses, Choice::Go(Place::Statuses)).apart(),
        offer(true, icon::PHONE, "Calls", Choice::Go(Place::Calls)),
        offer(true, icon::STAR, "Starred messages", Choice::Go(Place::Starred)),
        offer(true, icon::LABEL, "Labels…", Choice::AllLabels),
        offer(true, icon::DOWNLOAD, transfers, Choice::Go(Place::Transfers)),
        offer(true, icon::SETTINGS, "Settings", Choice::Go(Place::Settings)).apart(),
    ];
    run(hwnd, look, offers)
}

/// Every folder, to rename or delete, and a new one.
pub(super) fn edit_folders(hwnd: HWND, look: &Look, folders: Vec<(i64, String)>) -> Option<Choice> {
    let new = offer(true, icon::ADD, "New folder…", Choice::NameFolder(Naming::New { chat_id: None })).apart();
    let line = |(id, name): (i64, String)| offer(true, icon::FOLDER, name, Choice::EditFolder(id));
    run(hwnd, look, folders.into_iter().map(line).chain([new]).collect())
}

pub(super) fn groups(hwnd: HWND, look: &Look, groups: Vec<(i64, String)>) -> Option<Choice> {
    let line = |(id, name): (i64, String)| offer(true, icon::PEOPLE, name, Choice::OpenChat(id));
    run(hwnd, look, groups.into_iter().take(20).map(line).collect())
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
    offers.push(offer(true, icon::ADD, "New folder…", Choice::NameFolder(Naming::New { chat_id: Some(chat_id) })).apart());
    run(hwnd, look, offers)
}

/// Symbols a folder may have.
const SYMBOLS: [(&str, &str); 14] = [
    (icon::FOLDER, "Folder"),
    ("\u{E821}", "Work"),
    ("\u{E80F}", "Home"),
    ("\u{E7BE}", "Study"),
    ("\u{E7BF}", "Shopping"),
    ("\u{E7FC}", "Games"),
    ("\u{E8D6}", "Music"),
    ("\u{E709}", "Travel"),
    ("\u{E8C7}", "Money"),
    ("\u{E95E}", "Health"),
    (icon::PEOPLE, "People"),
    (icon::HEART, "Heart"),
    (icon::STAR, "Star"),
    ("\u{E7C1}", "Flag"),
];

pub(super) fn symbols(hwnd: HWND, look: &Look, id: i64) -> Option<Choice> {
    let line = |(symbol, name): (&'static str, &str)| offer(true, symbol, name, Choice::FolderIcon(id, symbol));
    run(hwnd, look, SYMBOLS.into_iter().map(line).collect())
}

/// What comes into a folder by itself.
pub(super) fn reasons(hwnd: HWND, look: &Look, folder: &Folder) -> Option<Choice> {
    let line = |(reason, text): (Reason, &str)| {
        let symbol = if folder.rules.has(reason) { icon::DONE } else { icon::ADD };
        offer(true, symbol, text, Choice::FolderRules(folder.id, folder.rules.turned(reason), folder.word.clone()))
    };
    let all = [
        (Reason::Groups, "All groups"),
        (Reason::People, "All people"),
        (Reason::Unread, "Everything unread"),
        (Reason::Favorites, "All favourites"),
    ];
    let word = match folder.word.as_str() {
        "" => "Chats with a word in their name…".to_owned(),
        word => format!("Chats with “{word}” in their name…"),
    };
    let word = offer(true, icon::LETTERS, word, Choice::NameFolder(Naming::Word(folder.id))).apart();
    run(hwnd, look, all.into_iter().map(line).chain([word]).collect())
}

pub(super) fn wanted_type(hwnd: HWND, look: &Look) -> Option<Choice> {
    run(hwnd, look, TYPES.into_iter().map(|(kind, name, symbol)| offer(true, symbol, name, Choice::WantType(kind))).collect())
}

pub(super) fn wanted_time(hwnd: HWND, look: &Look) -> Option<Choice> {
    run(hwnd, look, TIMES.into_iter().map(|(days, name)| offer(true, icon::DAY, name, Choice::WantTime(days))).collect())
}

pub(super) fn wanted_writer(hwnd: HWND, look: &Look, people: Vec<(String, String)>) -> Option<Choice> {
    let mut offers = vec![
        offer(true, icon::PEOPLE, "Anyone", Choice::WantWriter(None)),
        offer(true, icon::PERSON, "You", Choice::WantWriter(Some("me".into()))),
    ];
    let mut apart = true;
    for (jid, name) in people {
        let one = offer(true, icon::PERSON, name, Choice::WantWriter(Some(jid)));
        offers.push(if std::mem::take(&mut apart) { one.apart() } else { one });
    }
    run(hwnd, look, offers)
}

pub(super) fn folder(hwnd: HWND, look: &Look, id: i64) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::EDIT, "Rename the folder", Choice::NameFolder(Naming::Folder(id))),
        offer(true, icon::EMOJI, "Its symbol…", Choice::AskSymbol(id)),
        offer(true, icon::ADD, "What comes in by itself…", Choice::AskReasons(id)),
        offer(true, icon::DELETE, "Delete the folder, not its chats", Choice::DeleteFolder(id)).danger(),
    ];
    run(hwnd, look, offers)
}

pub(super) fn photos(hwnd: HWND, look: &Look, photos: &[usize]) -> Option<Choice> {
    let line = |(at, index): (usize, &usize)| offer(true, icon::PHOTO, format!("Change number {}", at + 1), Choice::EditPhoto(*index));
    run(hwnd, look, photos.iter().enumerate().map(line).collect())
}

/// Better spellings, and what can be done with the text.
pub(super) fn text_box(hwnd: HWND, look: &Look, word: Option<(String, i32, i32)>) -> Option<Choice> {
    let mut offers = Vec::new();
    if let Some((word, from, to)) = word {
        for better in crate::spelling::better(&word) {
            offers.push(offer(true, icon::DONE, better.clone(), Choice::Respell { from, to, text: better }));
        }
    }
    offers.push(offer(true, icon::CUT, "Cut", Choice::EditText(WM_CUT)).apart());
    offers.push(offer(true, icon::COPY, "Copy", Choice::EditText(WM_COPY)));
    offers.push(offer(true, icon::PASTE, "Paste", Choice::EditText(WM_PASTE)));
    run(hwnd, look, offers)
}

pub(super) fn attach(hwnd: HWND, look: &Look, chat_id: i64, has_answers: bool) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::PHOTO, "Photos, videos and files", Choice::PickFiles),
        offer(true, icon::SCREEN, "Part of the screen", Choice::CutScreen),
        offer(true, icon::PERSON, "Contacts…", Choice::ShareContacts).apart(),
        offer(true, icon::PLACE, "Where I am now", Choice::FindPlace),
        offer(true, icon::LINK, "A place from a map link…", Choice::NameFolder(Naming::Place { chat_id })),
        offer(true, icon::POLL, "Poll or quiz", Choice::Poll),
        offer(true, icon::DAY, "Event", Choice::Event),
        offer(has_answers, icon::QUOTE, "Quick replies…", Choice::Answers),
        offer(true, icon::PEOPLE, "Send what I wrote to several people…", Choice::SendToSeveral).apart(),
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

pub(super) fn fonts(hwnd: HWND, look: &Look, fonts: Vec<String>) -> Option<Choice> {
    let line = |font: String| offer(true, icon::LETTERS, font.clone(), Choice::Font(font));
    run(hwnd, look, fonts.into_iter().map(line).collect())
}

pub(super) fn background(hwnd: HWND, look: &Look, chat_id: i64) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::PHOTO, "Choose a picture…", Choice::PickBackground(chat_id)),
        offer(true, icon::CLOSE, "No picture", Choice::Background(chat_id, None)),
    ];
    run(hwnd, look, offers)
}

/// Which labels something has; choosing one puts it on or takes it off.
pub(super) fn labels(hwnd: HWND, look: &Look, what: Labelled, labels: Vec<(Label, bool)>) -> Option<Choice> {
    let line = |(label, has): (Label, bool)| {
        let symbol = if has { icon::DONE } else { icon::LABEL };
        offer(true, symbol, label.name, Choice::Label(LabelChange::Put { id: label.id, what, on: !has }))
    };
    let new = offer(true, icon::ADD, "New label…", Choice::NameFolder(Naming::Label(what))).apart();
    run(hwnd, look, labels.into_iter().take(25).map(line).chain([new]).collect())
}

pub(super) fn all_labels(hwnd: HWND, look: &Look, labels: Vec<Label>) -> Option<Choice> {
    let line = |label: Label| offer(true, icon::LABEL, label.name.clone(), Choice::OneLabel(label));
    let new = offer(true, icon::ADD, "New label…", Choice::NameFolder(Naming::Label(Labelled::Nothing))).apart();
    run(hwnd, look, labels.into_iter().take(25).map(line).chain([new]).collect())
}

pub(super) fn label(hwnd: HWND, look: &Look, label: Label) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::CHATS, "Show its chats", Choice::ShowLabel { key: label.key, messages: false }),
        offer(true, icon::SELECT, "Show its messages", Choice::ShowLabel { key: label.key, messages: true }),
        offer(true, icon::EDIT, "Rename…", Choice::NameFolder(Naming::Relabel(label.id.clone()))).apart(),
        offer(true, icon::DELETE, "Delete the label, on your phone too", Choice::Label(LabelChange::Delete { id: label.id })).danger(),
    ];
    run(hwnd, look, offers)
}

/// Answers kept ready, to write one or to delete one.
pub(super) fn answers(hwnd: HWND, look: &Look, replies: Vec<QuickReply>, delete: bool) -> Option<Choice> {
    let line = |reply: QuickReply| {
        let words: String = reply.text.chars().take(40).map(|c| if c == '\n' { ' ' } else { c }).collect();
        let choice = if delete { Choice::DeleteAnswer(reply.id) } else { Choice::Write(reply.text) };
        offer(true, if delete { icon::DELETE } else { icon::QUOTE }, format!("/{}  ·  {words}", reply.shortcut), choice)
    };
    let mut offers: Vec<Offer> = replies.into_iter().take(25).map(line).collect();
    offers.push(offer(!delete, icon::DELETE, "Delete one…", Choice::ForgetAnswers).apart());
    run(hwnd, look, offers)
}

const COLORS: [(&str, u32); 8] = [
    ("Blue", 0x2878C8),
    ("Purple", 0x7848B8),
    ("Pink", 0xC84888),
    ("Red", 0xC04040),
    ("Orange", 0xD07020),
    ("Gold", 0xB89010),
    ("Teal", 0x108888),
    ("Grey", 0x607080),
];

/// The colour of one chat, here or for everyone in it.
pub(super) fn chat_look(hwnd: HWND, look: &Look, chat_id: i64, online: bool) -> Option<Choice> {
    let mut offers: Vec<Offer> =
        COLORS.into_iter().map(|(name, color)| offer(true, icon::EDIT, name, Choice::ChatColor(chat_id, Some(color)))).collect();
    offers.push(offer(true, icon::CLOSE, "The usual colour", Choice::ChatColor(chat_id, None)));
    let mut apart = true;
    for (at, (_, name, _)) in LOOKS.iter().enumerate() {
        let one = offer(online, icon::PEOPLE, format!("For everyone in the chat: {name}"), Choice::SharedLook(chat_id, Some(at)));
        offers.push(if std::mem::take(&mut apart) { one.apart() } else { one });
    }
    offers.push(offer(online, icon::CLOSE, "For everyone in the chat: the usual one", Choice::SharedLook(chat_id, None)));
    run(hwnd, look, offers)
}

pub(super) fn new_call(hwnd: HWND, look: &Look) -> Option<Choice> {
    let offers = vec![
        offer(true, icon::PHONE, "Voice call with several people…", Choice::CallSeveral { video: false }),
        offer(true, icon::VIDEO, "Video call with several people…", Choice::CallSeveral { video: true }),
        offer(true, icon::LINK, "Make a link for a voice call", Choice::NewCallLink { video: false }).apart(),
        offer(true, icon::LINK, "Make a link for a video call", Choice::NewCallLink { video: true }),
        offer(true, icon::EXIT, "Join a call by its link…", Choice::NameFolder(Naming::CallLink)),
    ];
    run(hwnd, look, offers)
}

pub(super) fn groups_to_add(hwnd: HWND, look: &Look, community: &str, groups: Vec<(String, String)>) -> Option<Choice> {
    let line = |(group, name): (String, String)| {
        offer(true, icon::PEOPLE, name, Choice::Community(CommunityChange::Add { community: community.to_owned(), group }))
    };
    run(hwnd, look, groups.into_iter().take(25).map(line).collect())
}

/// How long messages stay; for one chat.
pub(super) fn lasts(hwnd: HWND, look: &Look, chat_id: i64) -> Option<Choice> {
    let after = |seconds| Choice::Chat(chat_id, ChatChange::Lasts(seconds));
    let offers = vec![
        offer(true, icon::CLOCK, "New messages go after 24 hours", after(86_400)),
        offer(true, icon::CLOCK, "After 7 days", after(604_800)),
        offer(true, icon::CLOCK, "After 90 days", after(7_776_000)),
        offer(true, icon::CLOSE, "New messages stay", after(0)).apart(),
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

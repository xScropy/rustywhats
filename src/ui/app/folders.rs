//! Folders of chats, reminders, and going round the chats with the keys.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::filters::Filter;
use super::{App, Event, clock};
use crate::store::Store;
use crate::store::labels::Labelled;
use crate::store::folders::Reminder;

/// Whose name is being written over the chat list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Naming {
    /// A new folder, with this chat in it.
    New { chat_id: Option<i64> },
    Folder(i64),
    /// A new group of these people.
    Group(Vec<String>),
    /// Not a name but the link that invites to a group.
    Invite,
    /// A word that brings chats into a folder by their name.
    Word(i64),
    /// What you want to remember about someone.
    Note { jid: String },
    /// A map link, or two numbers, for this chat.
    Place { chat_id: i64 },
    /// A new label, put on this at once.
    Label(Labelled),
    /// Another name for the label with this id.
    Relabel(String),
    /// What is written after "/" to get these words.
    Shortcut(String),
    /// Not a name but a comment on this message.
    Comment(i64),
    Community,
    /// Not a name but the link of a call.
    CallLink,
}

impl Naming {
    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::New { .. } | Self::Folder(_) => "Write the folder's name, then press Enter",
            Self::Group(_) => "Write the group's name, then press Enter",
            Self::Word(_) => "Chats whose name has this word; then press Enter",
            Self::Note { .. } => "Write what to remember, then press Enter",
            Self::Place { .. } => "Paste a map link, then press Enter",
            Self::Label(_) | Self::Relabel(_) => "Write the label's name, then press Enter",
            Self::Shortcut(_) => "Write a short word for it, then press Enter",
            Self::Comment(_) => "Write your comment, then press Enter",
            Self::Community => "Write the community's name, then press Enter",
            Self::CallLink => "Paste the call link, then press Enter",
            Self::Invite => "Paste the invite link, then press Enter",
        }
    }

    fn longest(&self) -> usize {
        match self {
            Self::New { .. } | Self::Folder(_) => 24,
            Self::Group(_) | Self::Community | Self::Label(_) | Self::Relabel(_) => 100,
            Self::Shortcut(_) => 24,
            Self::Comment(_) => 4_000,
            Self::Word(_) => 40,
            Self::CallLink | Self::Invite | Self::Place { .. } | Self::Note { .. } => 600,
        }
    }
}

impl App {
    /// Changes something about folders and shows how they are then.
    pub(super) fn change_folders(&self, change: impl FnOnce(&mut Store) -> crate::store::Result<()> + Send + 'static) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(change(store).and_then(|()| store.folders()).map(Event::Folders)));
    }

    pub(super) fn name_folder(&mut self, naming: Naming) -> Result<()> {
        let name = match naming.clone() {
            Naming::Word(id) => self.folders.iter().find(|folder| folder.id == id).map(|folder| folder.word.clone()).unwrap_or_default(),
            Naming::Note { .. } => self.details.as_ref().map(|(_, details)| details.note.clone()).unwrap_or_default(),
            Naming::Relabel(id) => self.labels.iter().find(|label| label.id == id).map(|label| label.name.clone()).unwrap_or_default(),
            Naming::New { .. } | Naming::Group(_) | Naming::Invite | Naming::Place { .. } | Naming::Label(_) | Naming::Shortcut(_) | Naming::Comment(_) | Naming::Community | Naming::CallLink => String::new(),
            Naming::Folder(id) => self.folders.iter().find(|folder| folder.id == id).map(|folder| folder.name.clone()).unwrap_or_default(),
        };
        self.close_pages();
        self.naming = Some(naming);
        self.field.clear()?;
        self.field.insert(&name);
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    /// Enter keeps the name, unless there is none.
    pub(super) fn folder_named(&mut self, keep: bool) -> Result<()> {
        let text = self.field.text()?.replace('\n', " ");
        if let Some(naming) = self.naming.take().filter(|_| keep) {
            let name: String = text.trim().chars().take(naming.longest()).collect();
            // These two are taken away by leaving nothing.
            if !name.is_empty() || matches!(naming, Naming::Word(_) | Naming::Note { .. }) {
                self.named(naming, name);
            }
        }
        self.field.clear()?;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
        Ok(())
    }

    /// A folder on the strip was taken hold of.
    pub(super) fn drag_folder(&mut self, y: f32) -> bool {
        let Some((id, from)) = self.held_folder else { return false };
        if (y - from).abs() < 12.0 {
            return true;
        }
        let to = self.shown_rail().folder_place(y, self.areas().rail);
        if let Some(at) = self.folders.iter().position(|folder| folder.id == id).filter(|at| *at != to) {
            let folder = self.folders.remove(at);
            self.folders.insert(to, folder);
            self.redraw();
        }
        true
    }

    pub(super) fn drop_folder(&mut self) -> bool {
        let held = self.held_folder.take();
        if held.is_some() {
            let ids: Vec<i64> = self.folders.iter().map(|folder| folder.id).collect();
            self.change_folders(move |store| store.order_folders(&ids));
        }
        held.is_some()
    }

    /// The chat above or below the open one in the list.
    pub(super) fn next_chat(&mut self, by: isize) {
        let shown: Vec<i64> = self.sidebar.chats().collect();
        let open = self.conversation.chat_id;
        let at = shown.iter().position(|id| Some(*id) == open);
        let next = match at {
            Some(at) => at as isize + by,
            None => 0,
        };
        if let Some(chat_id) = usize::try_from(next).ok().and_then(|next| shown.get(next)) {
            self.close_pages();
            self.open_chat(*chat_id, None);
            self.focus_composer();
        }
    }

    pub(super) fn remind(&mut self, message_id: i64, time: i64) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.remind(message_id, time).map(|()| Event::Update(crate::link::Update::Changed)));
        });
        if time > 0 {
            let (at, today) = (clock::local(time), clock::local(clock::now()));
            self.notice = Some(format!("RustyWhats will remind you: {}, {}.", at.day(today), at.time()));
        }
    }

    pub(super) fn reminded(&mut self, due: Vec<Reminder>) {
        let Some(last) = due.last() else { return };
        let title = format!("Reminder  ·  {}", last.chat);
        let text = match due.len() {
            1 => last.text.clone(),
            count => format!("{}\nand {} more", last.text, count - 1),
        };
        self.alert_chat = Some(last.chat_id);
        self.alert_at = Some(last.at);
        self.notice = Some(format!("{title}: {}", last.text.replace('\n', " ")));
        if let Some(tray) = &mut self.tray {
            tray.notify(&title, &text, None);
        }
    }

    /// Leaves a folder that is gone.
    pub(super) fn folders_loaded(&mut self, folders: Vec<crate::store::folders::Folder>) {
        self.folders = folders;
        if let Filter::Folder(id) = self.filter
            && !self.folders.iter().any(|folder| folder.id == id)
        {
            self.filter = Filter::All;
        }
        if self.query.is_empty() {
            self.show_chats(true);
        }
        self.place_boxes();
    }
}

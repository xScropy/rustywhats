//! Folders of chats, reminders, and going round the chats with the keys.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::filters::Filter;
use super::{App, Event, clock};
use crate::store::Store;
use crate::store::folders::Reminder;

/// Whose name is being written over the chat list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Naming {
    /// A new folder with this chat in it.
    New { chat_id: i64 },
    Folder(i64),
}

impl App {
    /// Changes something about folders and shows how they are then.
    pub(super) fn change_folders(&self, change: impl FnOnce(&mut Store) -> crate::store::Result<()> + Send + 'static) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(change(store).and_then(|()| store.folders()).map(Event::Folders)));
    }

    pub(super) fn name_folder(&mut self, naming: Naming) -> Result<()> {
        let name = match naming {
            Naming::New { .. } => String::new(),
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
        let name: String = self.field.text()?.replace('\n', " ").trim().chars().take(24).collect();
        if let Some(naming) = self.naming.take().filter(|_| keep && !name.is_empty()) {
            self.change_folders(move |store| match naming {
                Naming::New { chat_id } => {
                    let id = store.add_folder(&name)?;
                    store.put_in_folder(id, chat_id, true)
                }
                Naming::Folder(id) => store.rename_folder(id, &name),
            });
        }
        self.field.clear()?;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
        Ok(())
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

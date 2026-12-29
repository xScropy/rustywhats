//! Making and joining groups, and the page about one.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::forward::ForwardPage;
use super::super::group_about::{AboutPage, Field, Press};
use super::super::images::{FACE, Prepared};
use super::actions::{Modal, open_address};
use super::folders::Naming;
use super::{App, Event};
use crate::link::{Command, CommunityChange, GroupChange, Invite};
use crate::store::labels::LabelChange;
use crate::store::people::Person;
use crate::text::links::{call_link, invite_code};
use crate::text::parts;

impl App {
    pub(super) fn open_about(&mut self) {
        let Some(page) = &self.group else { return };
        let chat_id = page.chat_id;
        self.about = Some(AboutPage::new(chat_id, page.title.clone(), page.group.clone()));
        if page.group.rights.admin {
            self.tell(Command::Requests { chat_id });
        }
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn close_about(&mut self) -> Result<()> {
        self.about = None;
        self.field.clear()?;
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    pub(super) fn press_about(&mut self, press: Press) -> Result<()> {
        let Some(page) = &mut self.about else { return Ok(()) };
        let chat_id = page.chat_id;
        let change = match press {
            Press::Close => return self.close_about(),
            Press::Edit(field) => {
                page.editing = Some(field);
                let text = if field == Field::Description { page.group.description.clone() } else { String::new() };
                self.field.clear()?;
                self.field.insert(&text);
                self.place_boxes();
                unsafe {
                    let _ = SetFocus(Some(self.field.hwnd));
                }
                self.redraw();
                return Ok(());
            }
            Press::ChangePicture => {
                self.modal = Some(Modal::PickGroupPicture(chat_id));
                return Ok(());
            }
            Press::Lasts => {
                self.modal = Some(Modal::Lasts(chat_id));
                return Ok(());
            }
            Press::RemovePicture => GroupChange::Picture(None),
            Press::Rule(rule, on) => {
                // Shown at once; what WhatsApp says afterwards decides.
                page.group.rules.set(rule, on);
                GroupChange::Rule(rule, on)
            }
            Press::ResetLink => GroupChange::ResetLink,
            Press::Answer(person, let_in) => {
                page.requests.retain(|one| one.jid != person);
                GroupChange::Answer(person, let_in)
            }
        };
        self.change_group(chat_id, change);
        self.redraw();
        Ok(())
    }

    /// Enter in the box of the page.
    pub(super) fn save_about(&mut self) -> Result<()> {
        let text = self.field.text()?.trim().to_owned();
        let Some(page) = &mut self.about else { return Ok(()) };
        let chat_id = page.chat_id;
        let change = match page.editing.take() {
            Some(Field::Description) if text != page.group.description => {
                page.group.description = text.clone();
                Some(GroupChange::Describe(text))
            }
            Some(Field::Label) => Some(GroupChange::Label(text.replace('\n', " "))),
            _ => None,
        };
        if let Some(change) = change {
            self.change_group(chat_id, change);
        }
        self.field.clear()?;
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    pub(super) fn requests_arrived(&mut self, chat_id: i64, people: Vec<Person>) {
        if let Some(page) = self.about.as_mut().filter(|page| page.chat_id == chat_id) {
            page.requests = people;
        }
    }

    pub(super) fn group_picture_picked(&self, chat_id: i64, path: std::path::PathBuf) {
        let (notifier, decoder) = (self.notifier.clone(), self.decoder.clone());
        std::thread::spawn(move || {
            let data = std::sync::Arc::new(std::fs::read(path).unwrap_or_default());
            decoder.prepare(data, FACE, true, move |picture| notifier.send(Event::GroupPicture { chat_id, picture }));
        });
    }

    pub(super) fn group_picture_ready(&mut self, chat_id: i64, picture: Option<Prepared>) {
        match picture {
            Some(picture) => self.change_group(chat_id, GroupChange::Picture(Some(picture.jpeg))),
            None => self.notice = Some("This file could not be opened as a photo.".into()),
        }
    }

    /// First who will be in it, then its name.
    pub(super) fn new_group(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.saved_contacts().map(Event::PeopleForGroup)));
    }

    pub(super) fn people_for_group(&mut self, people: Vec<Person>) -> Result<()> {
        if people.is_empty() {
            self.notice = Some("Your contacts have not arrived from your phone yet.".into());
            return Ok(());
        }
        self.close_pages();
        self.forward = Some(ForwardPage::to_new_group(people));
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        Ok(())
    }

    /// Opens a link, or asks about the group it invites to.
    pub(super) fn open_link(&mut self, address: &str) {
        if let Some((address, video)) = call_link(address).filter(|_| self.backend.is_some()) {
            return self.look_at_call(address, video);
        }
        match invite_code(address) {
            Some(code) => self.look_at_invite(code),
            None => open_address(address),
        }
    }

    pub(super) fn look_at_invite(&mut self, code: String) {
        self.notice = Some("Looking at the invite…".into());
        self.tell(Command::Invite { code });
        self.redraw();
    }

    pub(super) fn invite_arrived(&mut self, invite: Invite) {
        self.notice = None;
        self.ask(Modal::ConfirmJoin(invite));
    }

    /// Asks something that no click led to.
    pub(super) fn ask(&mut self, question: Modal) {
        self.modal = Some(question);
        // Asked on a turn of its own, like every question.
        unsafe {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    pub(super) fn named(&mut self, naming: Naming, text: String) {
        match naming {
            Naming::Group(people) => {
                self.notice = Some("Making the group…".into());
                self.tell(Command::NewGroup { name: text, people });
            }
            Naming::Invite => match invite_code(&text) {
                Some(code) => self.look_at_invite(code),
                None => self.notice = Some("This is not an invite link of WhatsApp.".into()),
            },
            Naming::CallLink => match call_link(&text) {
                Some((address, video)) => self.look_at_call(address, video),
                None => self.notice = Some("This is not a call link of WhatsApp.".into()),
            },
            Naming::Place { chat_id } => match parts::read_place(&text) {
                Some((latitude, longitude)) => self.send_place(chat_id, latitude, longitude),
                None => self.notice = Some("No place was found in it. Short links must be opened first: copy the long one from the browser.".into()),
            },
            Naming::Label(on) => self.change_label(LabelChange::New { name: text, on }),
            Naming::Relabel(id) => self.change_label(LabelChange::Rename { id, name: text }),
            Naming::Shortcut(words) => self.keep_answer(text, words),
            Naming::Comment(message_id) => self.tell(Command::Comment { message_id, text }),
            Naming::Community => self.change_community(CommunityChange::New(text)),
            Naming::Note { jid } => self.set_note(jid, text),
            Naming::Word(id) => {
                let rules = self.folders.iter().find(|folder| folder.id == id).map(|folder| folder.rules).unwrap_or_default();
                self.change_folders(move |store| store.set_folder_rules(id, rules, &text));
            }
            Naming::New { chat_id } => self.change_folders(move |store| {
                let id = store.add_folder(&text)?;
                chat_id.map_or(Ok(()), |chat_id| store.put_in_folder(id, chat_id, true))
            }),
            Naming::Folder(id) => self.change_folders(move |store| store.rename_folder(id, &text)),
        }
    }
}

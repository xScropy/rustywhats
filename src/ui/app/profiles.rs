//! Profiles, and starting chats with people found by name, number or username.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::images::Prepared;
use super::super::profile::{Field, Press, ProfilePage};
use super::super::sidebar::Open;
use super::actions::Modal;
use super::{App, Event};
use crate::link::{AccountChange, Command};
use crate::store::people::Person;
use crate::store::shelves::Shelf;

impl App {
    /// Shows the profile stored here at once, and asks WhatsApp for the rest.
    pub(super) fn show_profile(&mut self, jid: String, title: Option<String>) {
        let is_group = jid.ends_with("@g.us");
        if is_group && let Some(chat) = self.chats.iter().find(|chat| chat.jid == jid) {
            let (chat_id, title) = (chat.id, chat.name.clone());
            self.open_group(chat_id, jid.clone(), title);
            return self.tell(Command::Profile { jid });
        }
        let (notifier, owner) = (self.notifier.clone(), jid.clone());
        self.worker.run(move |store| {
            let page = store.person(&owner).map(|person| {
                let title = title.unwrap_or_else(|| person.name());
                Event::Profile { person, title, is_group, own: false }
            });
            notifier.finish(page);
        });
        self.tell(Command::Profile { jid });
    }

    pub(super) fn show_own_profile(&mut self) {
        let Some(jid) = self.own.as_ref().map(|person| person.jid.clone()) else { return };
        if let Some(person) = self.own.clone() {
            let title = person.name();
            self.open_profile(person, title, false, true);
        }
        self.tell(Command::Profile { jid });
    }

    pub(super) fn open_profile(&mut self, person: Person, title: String, is_group: bool, own: bool) {
        self.emoji = None;
        self.close_pages();
        let chat_id = self.chats.iter().find(|chat| chat.jid == person.jid).map(|chat| chat.id);
        self.profile = Some(ProfilePage { person, title, is_group, own, chat_id, picture: None, editing: None });
        self.place_boxes();
        self.redraw();
    }

    /// Fresher details arrived for a profile that may be open.
    pub(super) fn profile_received(&mut self, person: Person, picture: Option<String>, own: bool) {
        if own {
            self.own = Some(person.clone());
        }
        if let Some(page) = self.group.as_mut().filter(|page| page.jid == person.jid) {
            page.picture = picture.clone().or(page.picture.take());
        }
        if let Some(page) = &mut self.profile
            && page.person.jid == person.jid
        {
            if !page.is_group {
                page.title = person.name();
                page.person = person;
            }
            page.picture = picture.or(page.picture.take());
        }
        self.redraw();
    }

    pub(super) fn close_profile(&mut self) {
        self.profile = None;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn press_profile(&mut self, press: Press) -> Result<()> {
        let Some(page) = &mut self.profile else { return Ok(()) };
        match press {
            Press::Close => self.close_profile(),
            Press::Message => {
                let jid = page.person.jid.clone();
                self.profile = None;
                self.open_person(jid);
            }
            Press::Edit(field) => {
                page.editing = Some(field);
                let text = match field {
                    Field::Name => page.person.push_name.clone(),
                    Field::About => page.person.about.clone(),
                    Field::Note => String::new(),
                    Field::Saved if page.person.saved_name.is_empty() => page.person.push_name.clone(),
                    Field::Saved => page.person.saved_name.clone(),
                };
                self.field.clear()?;
                self.field.insert(&text);
                self.place_boxes();
                unsafe {
                    let _ = SetFocus(Some(self.field.hwnd));
                }
            }
            Press::Shared => {
                if let Some(chat_id) = page.chat_id {
                    let title = page.title.clone();
                    self.open_gallery(chat_id, title, Shelf::Pictures);
                }
            }
            Press::ChangePicture => self.modal = Some(Modal::PickOwnPicture),
            Press::RemovePicture => self.modal = Some(Modal::ConfirmRemovePicture),
            Press::EnlargePicture => {
                self.viewer = page.picture.clone();
                self.place_boxes();
            }
        }
        self.redraw();
        Ok(())
    }

    /// Enter in the profile's text box.
    pub(super) fn save_field(&mut self) -> Result<()> {
        let text = self.field.text()?.replace('\n', " ").trim().to_owned();
        let Some(page) = &mut self.profile else { return Ok(()) };
        let command = match page.editing.take() {
            Some(Field::Name) if text.is_empty() => {
                self.notice = Some("Your name cannot be empty.".into());
                None
            }
            Some(Field::Name) => Some(Command::SetName(text)),
            Some(Field::About) => Some(Command::SetAbout(text)),
            Some(Field::Note) => Some(Command::Account(AccountChange::Note(text))),
            Some(Field::Saved) if text.is_empty() => None,
            Some(Field::Saved) => {
                page.person.saved_name = text.clone();
                page.title = text.clone();
                Some(Command::SaveContact { jid: page.person.jid.clone(), name: text })
            }
            None => None,
        };
        if let Some(command) = command {
            self.tell(command);
        }
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    pub(super) fn stop_editing(&mut self) {
        if let Some(page) = &mut self.profile {
            page.editing = None;
        }
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn own_picture_ready(&mut self, picture: Option<Prepared>) {
        match picture {
            Some(picture) => self.tell(Command::SetPicture(picture.jpeg)),
            None => self.notice = Some("This file could not be opened as a photo.".into()),
        }
    }

    pub(super) fn open_person(&mut self, jid: String) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let opened = store.open_person(&jid).and_then(|chat_id| {
                notifier.send(Event::Chats(store.chats()?));
                Ok(Event::OpenChat { chat_id })
            });
            notifier.finish(opened);
        });
    }

    /// A click in the list on the left.
    pub(super) fn open_row(&mut self, open: Open) {
        self.close_pages();
        match open {
            Open::Chat { chat_id, at } => {
                if at.is_some() || self.conversation.chat_id != Some(chat_id) {
                    self.open_chat(chat_id, at);
                }
            }
            Open::Person { jid } => self.open_person(jid),
            Open::Find { query } => {
                self.notice = Some(format!("Looking for {query} on WhatsApp…"));
                self.tell(Command::Find { query });
            }
        }
        self.place_boxes();
    }
}

/// Whether typed text could be a username or a phone number to look up.
pub(super) fn can_be_found(query: &str) -> bool {
    if let Some(name) = query.strip_prefix('@') {
        return name.chars().take_while(|c| !c.is_whitespace()).count() >= 3;
    }
    let digits = query.chars().filter(char::is_ascii_digit).count();
    (8..=15).contains(&digits) && query.chars().all(|c| c.is_ascii_digit() || " +-()".contains(c))
}

#[cfg(test)]
mod tests {
    use super::can_be_found;

    #[test]
    fn usernames_and_full_numbers_can_be_looked_up() {
        for query in ["@sara", "@sara.a 1234", "+966 50 000 0000", "966500000000"] {
            assert!(can_be_found(query), "{query}");
        }
        for query in ["sara", "@ab", "@", "1234", "budget 2026", "50 ريال 12345678"] {
            assert!(!can_be_found(query), "{query}");
        }
    }
}

//! Forwarding messages, and showing who has seen them.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::forward::{ForwardPage, Press};
use super::super::info::InfoPage;
use super::folders::Naming;
use super::{App, Event};
use crate::link::{Command, GroupChange, Update};
use crate::store::{Status, Store};
use crate::ui::clock;

impl App {
    pub(super) fn start_forward(&mut self, message_id: i64) -> Result<()> {
        self.open_forward(ForwardPage::new(vec![message_id]))
    }

    pub(super) fn open_forward(&mut self, page: ForwardPage) -> Result<()> {
        self.find = None;
        self.field.clear()?;
        self.forward = Some(page);
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    pub(super) fn close_page(&mut self) {
        self.forward = None;
        self.info = None;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn press_forward(&mut self, press: Press) {
        let Some(page) = &mut self.forward else { return };
        match press {
            Press::Close => {
                let of_people = page.is_of_people() && page.group.is_none() && !page.for_new && page.share_with.is_none() && page.call.is_none();
                self.close_page();
                if of_people {
                    self.back_to_status();
                }
            }
            Press::Plain => {
                page.plain = !page.plain;
                self.redraw();
            }
            Press::All => {
                page.toggle_all();
                self.redraw();
            }
            Press::Send if page.is_of_people() => {
                let people = page.chosen_people().unwrap_or_default();
                if let Some(chat_id) = page.share_with {
                    self.close_page();
                    let notifier = self.notifier.clone();
                    self.worker.run(move |store| {
                        let people = people.iter().map(|jid| store.person(jid)).collect::<crate::store::Result<_>>();
                        notifier.finish(people.map(|people| Event::Share { chat_id, people }));
                    });
                    return;
                }
                if let Some(with) = page.call {
                    self.close_page();
                    self.call_people(people, with);
                    return;
                }
                if page.for_new {
                    self.close_page();
                    if let Err(error) = self.name_folder(Naming::Group(people)) {
                        self.notice = Some(error.message());
                    }
                    return;
                }
                if let Some(chat_id) = page.group {
                    self.close_page();
                    if !people.is_empty() {
                        self.change_group(chat_id, GroupChange::Add(people));
                    }
                    return;
                }
                self.people_chosen(people);
                self.close_page();
                self.back_to_status();
            }
            Press::Chat(chat_id) => {
                let most = page.most();
                if !page.toggle(chat_id) {
                    self.notice = Some(format!("You can choose {most} chats at a time."));
                }
                self.redraw();
            }
            Press::Send if page.words.is_some() => {
                let (words, chats) = (page.words.take().unwrap_or_default(), std::mem::take(&mut page.chosen));
                self.close_page();
                if let Err(error) = self.send_words(words, &chats) {
                    self.notice = Some(error.message());
                }
            }
            Press::Send => {
                let (messages, plain) = (std::mem::take(&mut page.messages), page.plain);
                let chats = std::mem::take(&mut page.chosen);
                self.notice = Some(match chats.len() {
                    1 => "Forwarding to 1 chat.".into(),
                    count => format!("Forwarding to {count} chats."),
                });
                self.send_forward(messages, chats, plain);
                self.close_page();
            }
        }
    }

    fn send_forward(&self, messages: Vec<i64>, chats: Vec<i64>, plain: bool) {
        if self.backend.is_some() {
            return self.tell(Command::Forward { messages, chats, plain });
        }
        // Demo mode has nobody to send to, so the copies count as sent.
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let copy = |store: &mut Store| {
                let now = clock::now();
                for message_id in messages {
                    let to: Vec<_> = chats.iter().map(|chat| (*chat, format!("copy-{message_id}-{chat}-{now}"))).collect();
                    for id in store.forward(message_id, &to, now, None, !plain)? {
                        store.advance_status(id, Status::Sent)?;
                    }
                }
                Ok(Event::Update(Update::Changed))
            };
            notifier.finish(copy(store));
        });
    }

    /// Shows what is known at once and asks for the group's members.
    pub(super) fn show_info(&mut self, message_id: i64) {
        self.load_info(message_id, true);
        if let Some(chat_id) = self.conversation.chat_id.filter(|_| self.statuses_page.is_none()) {
            self.tell(Command::Members { chat_id });
        }
    }

    fn load_info(&self, message_id: i64, open: bool) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.info(message_id).map(|info| Event::Info { message_id, info, open }));
        });
    }

    /// Receipts keep arriving while the page is open.
    pub(super) fn refresh_info(&self) {
        if let Some(page) = &self.info {
            self.load_info(page.message_id, false);
        }
    }

    pub(super) fn info_received(&mut self, message_id: i64, info: crate::store::receipts::Info, open: bool) {
        if let Some(page) = &mut self.info
            && page.message_id == message_id
        {
            page.info = info;
        } else if open
            && let Some(message) = self
                .conversation
                .message(message_id)
                .or_else(|| self.statuses.iter().flat_map(|author| &author.items).find(|item| item.id == message_id))
        {
            let text = match super::shown_text(message) {
                "" => message.kind.label().to_owned(),
                text => text.to_owned(),
            };
            // A status is seen by many, like a message in a group.
            let known = self.chats.iter().find(|chat| chat.id == message.chat_id);
            let is_group = known.is_none_or(|chat| chat.is_group);
            self.emoji = None;
            self.info = Some(InfoPage::new(message_id, text, message.time, is_group, info));
            self.place_boxes();
        }
        self.redraw();
    }
}

//! The page of a group, making polls, and saving someone's name.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::forward::ForwardPage;
use super::super::group::{GroupPage, Press};
use super::super::poll::{self, PollPage};
use super::actions::{Modal, copy_text};
use super::{App, Event, clock};
use crate::link::{Command, GroupChange};
use crate::store::groups::Group;
use crate::store::people::Person;
use crate::store::shelves::Shelf;
use crate::store::{Kind, Media, NewMessage};
use crate::text::parts;

impl App {
    pub(super) fn open_group(&mut self, chat_id: i64, jid: String, title: String) {
        self.emoji = None;
        self.close_pages();
        self.group = Some(GroupPage::new(chat_id, jid, title));
        self.load_group();
        self.tell(Command::Members { chat_id });
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn load_group(&self) {
        let Some(chat_id) = self.group.as_ref().map(|page| page.chat_id) else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.group(chat_id).map(|group| Event::Group { chat_id, group })));
    }

    pub(super) fn group_loaded(&mut self, chat_id: i64, mut group: Group) {
        if self.backend.is_none() {
            group.rights = super::super::group::ALL_RIGHTS;
        }
        let name = self.chats.iter().find(|chat| chat.id == chat_id).map(|chat| chat.name.clone());
        if let Some(page) = self.about.as_mut().filter(|page| page.chat_id == chat_id && page.editing.is_none()) {
            page.group = group.clone();
        }
        if let Some(page) = self.group.as_mut().filter(|page| page.chat_id == chat_id) {
            page.group = group;
            page.title = name.unwrap_or(std::mem::take(&mut page.title));
        }
    }

    pub(super) fn press_group(&mut self, press: Press) -> Result<()> {
        let Some(page) = &mut self.group else { return Ok(()) };
        let chat_id = page.chat_id;
        match press {
            Press::Close => {
                self.group = None;
                self.focus_composer();
            }
            Press::Picture => self.viewer = page.picture.clone(),
            Press::Shared => {
                let title = page.title.clone();
                self.open_gallery(chat_id, title, Shelf::Pictures);
            }
            Press::Add => {
                let notifier = self.notifier.clone();
                self.worker.run(move |store| notifier.finish(store.saved_contacts().map(|people| Event::NewMembers { chat_id, people })));
            }
            Press::Rename => {
                page.naming = true;
                let title = page.title.clone();
                self.field.clear()?;
                self.field.insert(&title);
                self.place_boxes();
                unsafe {
                    let _ = SetFocus(Some(self.field.hwnd));
                }
            }
            Press::About => {
                self.open_about();
                return Ok(());
            }
            Press::Link => self.change_group(chat_id, GroupChange::Link),
            Press::Leave => self.modal = Some(Modal::ConfirmLeave { chat_id, name: page.title.clone() }),
            Press::Member(at) => {
                if let Some(jid) = page.group.members.get(at).map(|member| member.person.jid.clone()) {
                    self.show_profile(jid, None);
                    return Ok(());
                }
            }
        }
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    /// The menu of a member under the mouse.
    pub(super) fn member_menu(&mut self, press: Option<Press>) {
        let (Some(page), Some(Press::Member(at))) = (&self.group, press) else { return };
        if let Some(member) = page.group.members.get(at) {
            let (chat_id, member, admin) = (page.chat_id, member.clone(), page.group.rights.admin);
            self.modal = Some(Modal::Member { chat_id, member, admin });
        }
    }

    pub(super) fn change_group(&mut self, chat_id: i64, change: GroupChange) {
        self.tell(Command::Group { chat_id, change });
    }

    pub(super) fn save_group_name(&mut self) -> Result<()> {
        let name = self.field.text()?.replace('\n', " ").trim().to_owned();
        let Some(page) = &mut self.group else { return Ok(()) };
        page.naming = false;
        if !name.is_empty() && name != page.title {
            let chat_id = page.chat_id;
            self.change_group(chat_id, GroupChange::Rename(name));
        }
        self.field.clear()?;
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    /// Your contacts who are not in the group yet, to choose from.
    pub(super) fn choose_members(&mut self, chat_id: i64, mut people: Vec<Person>) -> Result<()> {
        let Some(page) = self.group.as_ref().filter(|page| page.chat_id == chat_id) else { return Ok(()) };
        people.retain(|person| !page.group.members.iter().any(|member| member.person.jid == person.jid));
        if people.is_empty() {
            self.notice = Some("All your contacts are in this group, or have not arrived from your phone yet.".into());
            return Ok(());
        }
        self.forward = Some(ForwardPage::to_group(people, chat_id));
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        Ok(())
    }

    pub(super) fn copy_link(&mut self, link: &str) -> Result<()> {
        copy_text(self.hwnd, link)?;
        self.notice = Some("The invite link is copied. Anyone who has it can join.".into());
        Ok(())
    }

    pub(super) fn open_poll(&mut self) -> Result<()> {
        let Some(chat_id) = self.conversation.chat_id else { return Ok(()) };
        self.emoji = None;
        self.poll = Some(PollPage::new(chat_id));
        self.write_line(0)
    }

    /// Moves the box to another line of the poll.
    fn write_line(&mut self, at: usize) -> Result<()> {
        let Some(page) = &mut self.poll else { return Ok(()) };
        page.at = at;
        let text = page.lines[at].clone();
        self.field.clear()?;
        self.field.insert(&text);
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    /// Enter in the poll's box: on to the next line.
    pub(super) fn next_line(&mut self) -> Result<()> {
        let Some(page) = &mut self.poll else { return Ok(()) };
        page.next();
        let at = page.at;
        self.write_line(at)
    }

    pub(super) fn poll_written(&mut self) -> Result<()> {
        let text = self.field.text()?;
        if let Some(page) = &mut self.poll {
            let (before, was_ready) = (page.lines.len(), page.ready().is_ok());
            page.write(&text);
            if before != page.lines.len() || was_ready != page.ready().is_ok() {
                self.place_boxes();
                self.redraw();
            }
        }
        Ok(())
    }

    pub(super) fn press_poll(&mut self, press: poll::Press) -> Result<()> {
        let Some(page) = &mut self.poll else { return Ok(()) };
        match press {
            poll::Press::Close => self.close_poll()?,
            poll::Press::Line(at) => return self.write_line(at),
            // A quiz has one right answer, so only one can be chosen.
            poll::Press::Many => (page.many, page.right) = (!page.many, None),
            poll::Press::Quiz => {
                (page.many, page.right) = (false, if page.right.is_some() { None } else { Some(0) });
                self.place_boxes();
            }
            poll::Press::Right(line) => page.right = Some(line),
            poll::Press::Send => {
                let (chat_id, most, right) = (page.chat_id, u32::from(!page.many), page.right_place());
                match page.ready() {
                    Err(reason) => self.notice = Some(reason.into()),
                    Ok((question, answers)) => {
                        self.close_poll()?;
                        self.send_poll(chat_id, question, answers, most, right);
                        self.show_newest(chat_id)?;
                    }
                }
            }
        }
        self.redraw();
        Ok(())
    }

    fn send_poll(&mut self, chat_id: i64, question: String, answers: Vec<String>, most: u32, right: Option<usize>) {
        if self.backend.is_some() {
            return self.tell(Command::Poll { chat_id, question, answers, most, right });
        }
        let extra = right.map_or_else(|| parts::poll_text(most, &answers), |right| parts::quiz_text(right, &answers));
        let media = Media { extra, ..Default::default() };
        let remote_id = format!("poll-{}", clock::now());
        self.store_locally(NewMessage { chat_id, kind: Kind::Poll, text: question, remote_id, media, ..Default::default() }, None);
    }

    pub(super) fn close_poll(&mut self) -> Result<()> {
        self.poll = None;
        self.field.clear()?;
        self.place_boxes();
        self.focus_composer();
        Ok(())
    }
}

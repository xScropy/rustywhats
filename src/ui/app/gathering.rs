//! Events, communities, and comments in them.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::Result;

use super::super::community::{self, CommunityPage};
use super::super::event::{self, EventPage};
use super::actions::Modal;
use super::folders::Naming;
use super::{App, clock};
use crate::link::{Command, Community, CommunityChange, NewEvent, Update};
use crate::store::{Kind, Media, NewMessage};
use crate::text::parts;

impl App {
    pub(super) fn open_event(&mut self) -> Result<()> {
        let Some(chat_id) = self.conversation.chat_id else { return Ok(()) };
        self.emoji = None;
        self.event = Some(EventPage::new(chat_id, clock::now()));
        self.write_event_line(0)
    }

    fn write_event_line(&mut self, at: usize) -> Result<()> {
        let Some(page) = &mut self.event else { return Ok(()) };
        page.at = at;
        let text = page.lines[at].clone();
        self.field.clear()?;
        self.field.set_cue(event::HINTS[at], self.theme.muted);
        self.field.insert(&text);
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    /// Enter in its box: on to the next line.
    pub(super) fn next_event_line(&mut self) -> Result<()> {
        let at = self.event.as_ref().map_or(0, |page| (page.at + 1) % page.lines.len());
        self.write_event_line(at)
    }

    pub(super) fn event_written(&mut self) -> Result<()> {
        let text = self.field.text()?.replace('\n', " ");
        if let Some(page) = &mut self.event {
            let was_empty = page.lines[page.at].trim().is_empty();
            page.lines[page.at] = text;
            if was_empty != page.lines[page.at].trim().is_empty() {
                self.redraw();
            }
        }
        Ok(())
    }

    pub(super) fn press_event(&mut self, press: event::Press) -> Result<()> {
        let Some(page) = &mut self.event else { return Ok(()) };
        match press {
            event::Press::Close => self.close_event()?,
            event::Press::Line(at) => return self.write_event_line(at),
            event::Press::Step(row, by) => page.step(row, by),
            event::Press::Send => match page.ready(clock::now()) {
                Err(reason) => self.notice = Some(reason.into()),
                Ok(event) => {
                    let chat_id = page.chat_id;
                    self.close_event()?;
                    self.send_event(chat_id, event);
                    self.show_newest(chat_id)?;
                }
            },
        }
        self.redraw();
        Ok(())
    }

    fn send_event(&mut self, chat_id: i64, event: NewEvent) {
        if self.backend.is_some() {
            return self.tell(Command::Event { chat_id, event });
        }
        let media = Media { extra: parts::event_text(event.start, event.end, false), ..Default::default() };
        let text = parts::event_words(&event.name, &event.place, &event.about);
        let remote_id = format!("event-{}", clock::now());
        self.store_locally(NewMessage { chat_id, kind: Kind::Event, text, remote_id, media, ..Default::default() }, None);
    }

    pub(super) fn close_event(&mut self) -> Result<()> {
        self.event = None;
        self.field.clear()?;
        self.field.set_cue("", self.theme.muted);
        self.place_boxes();
        self.focus_composer();
        Ok(())
    }

    pub(super) fn open_communities(&mut self) {
        // Without a connection there is nobody to ask.
        let all = if self.backend.is_none() { Some(Vec::new()) } else { None };
        self.community = Some(CommunityPage::of(all));
        self.tell(Command::Communities);
    }

    pub(super) fn communities_arrived(&mut self, all: Vec<Community>) {
        if let Some(page) = &mut self.community {
            page.all = Some(all);
            self.redraw();
        }
    }

    pub(super) fn change_community(&mut self, change: CommunityChange) {
        if self.community.is_none() && !matches!(change, CommunityChange::Join { .. }) {
            self.close_pages();
            self.community = Some(CommunityPage::default());
            self.place_boxes();
        }
        self.tell(Command::Community(change));
    }

    pub(super) fn press_community(&mut self, press: community::Press) -> Result<()> {
        let Some(page) = &self.community else { return Ok(()) };
        let community = |at: usize| page.all.as_ref().and_then(|all| all.get(at));
        match press {
            community::Press::Close => {
                self.community = None;
                self.place_boxes();
                self.focus_composer();
            }
            community::Press::New => return self.name_folder(Naming::Community),
            community::Press::Add(at) => {
                let Some(community) = community(at).map(|one| one.jid.clone()) else { return Ok(()) };
                let free = self.chats.iter().filter(|chat| chat.is_group && chat.community.is_empty() && !chat.archived);
                let groups: Vec<_> = free.map(|chat| (chat.jid.clone(), chat.name.clone())).collect();
                if groups.is_empty() {
                    self.notice = Some("All your groups are in a community already.".into());
                } else {
                    self.modal = Some(Modal::GroupsToAdd { community, groups });
                }
            }
            community::Press::Group(at, part) => {
                let Some(one) = community(at) else { return Ok(()) };
                let (community, group, joined) = (one.jid.clone(), one.parts[part].jid.clone(), one.parts[part].joined);
                if joined {
                    self.community = None;
                    self.receive_update(Update::Joined { jid: group });
                } else {
                    self.notice = Some("Joining the group…".into());
                    self.change_community(CommunityChange::Join { community, group });
                }
            }
            community::Press::Remove(at, part) => {
                let Some(one) = community(at) else { return Ok(()) };
                let (group, name) = (one.parts[part].jid.clone(), one.parts[part].name.clone());
                self.modal = Some(Modal::ConfirmRemovePart { community: one.jid.clone(), group, name });
            }
        }
        self.redraw();
        Ok(())
    }
}

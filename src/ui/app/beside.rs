//! The column of details beside the open chat.

use windows::core::Result;

use super::super::canvas::{Canvas, Rect};
use super::super::details::{Press, Shown};
use super::super::settings::Switch;
use super::actions::{Modal, copy_text};
use super::folders::Naming;
use super::{App, Areas, Event, clock};
use crate::store::Chat;
use crate::store::chats::ChatChange;

/// What must be left for the chat itself and the column together.
pub(super) const ROOM: f32 = 690.0;

impl App {
    pub(super) fn open_chat_entry(&self) -> Option<&Chat> {
        let open = self.conversation.chat_id?;
        self.chats.iter().find(|chat| chat.id == open)
    }

    fn shown_details(&self) -> Option<Shown<'_>> {
        let chat = self.open_chat_entry()?;
        let details = self.details.as_ref().filter(|(of, _)| *of == chat.id).map(|(_, details)| &**details);
        Some(Shown {
            chat,
            muted: chat.muted_until > clock::now(),
            below: self.header_line(chat),
            members: &self.members,
            details,
        })
    }

    /// Reads the numbers of the open chat, if they are on screen.
    pub(super) fn load_details(&self) {
        let is_shown = self.areas().details.width > 0.0 && !self.has_side_pane();
        let Some(chat_id) = self.conversation.chat_id.filter(|_| is_shown) else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.details(chat_id).map(|details| Event::Details { chat_id, details: Box::new(details) }));
        });
    }

    pub(super) fn paint_details(&self, canvas: &Canvas, areas: Areas) -> Result<()> {
        let (area, Some(shown)) = (areas.details, self.shown_details()) else { return Ok(()) };
        if area.width == 0.0 {
            return Ok(());
        }
        let scroll = shown.limit(self.details_scroll, area);
        shown.paint(scroll, canvas, &self.engine, &self.images, &self.theme, area)
    }

    pub(super) fn scroll_details(&mut self, delta: f32, area: Rect) {
        let Some(shown) = self.shown_details() else { return };
        self.details_scroll = shown.limit(self.details_scroll + delta, area);
    }

    /// Shows or hides the column. Without room for it, the page comes instead.
    pub(super) fn toggle_details(&mut self, room: f32) {
        if self.has_side_pane() {
            // The button first gives the place back.
            self.close_side_pane();
            return self.load_details();
        }
        if room < ROOM {
            return self.show_open_profile();
        }
        let change = self.settings.flip(Switch::Details);
        self.keep_setting(change);
        self.place_boxes();
        self.load_details();
        self.redraw();
    }

    pub(super) fn show_open_profile(&mut self) {
        if let Some((jid, name)) = self.open_chat_entry().map(|chat| (chat.jid.clone(), chat.name.clone())) {
            self.show_profile(jid, Some(name));
        }
    }

    pub(super) fn click_details(&mut self, x: f32, y: f32, area: Rect) -> Result<()> {
        let Some(shown) = self.shown_details() else { return Ok(()) };
        let Some(press) = shown.hit(x, y, shown.limit(self.details_scroll, area), area) else { return Ok(()) };
        let (chat_id, name, blocked, muted) = (shown.chat.id, shown.chat.name.clone(), shown.chat.blocked, shown.muted);
        match press {
            Press::Close => self.toggle_details(f32::MAX),
            Press::Write => self.focus_composer(),
            Press::Mute if muted => self.choose(super::actions::Choice::Chat(chat_id, ChatChange::MutedUntil(0)))?,
            Press::Mute => self.modal = Some(Modal::Mute(chat_id)),
            Press::Search => return self.open_find(),
            Press::Profile => self.show_open_profile(),
            Press::Copy(text) => {
                copy_text(self.hwnd, &text)?;
                self.notice = Some("Copied.".into());
            }
            Press::Shelf(shelf) => self.open_gallery(chat_id, name, shelf),
            Press::Groups => {
                let groups = self.details.as_ref().map(|(_, details)| details.groups.clone());
                self.modal = groups.map(Modal::Groups);
            }
            Press::Note => {
                if let Some(jid) = self.open_chat_entry().map(|chat| chat.jid.clone()) {
                    return self.name_folder(Naming::Note { jid });
                }
            }
            Press::Block if blocked => self.choose(super::actions::Choice::Chat(chat_id, ChatChange::Blocked(false)))?,
            Press::Block => self.modal = Some(Modal::ConfirmBlock { chat_id, name }),
            Press::Leave => self.modal = Some(Modal::ConfirmLeave { chat_id, name }),
            Press::Member(jid) => self.show_profile(jid, None),
        }
        self.redraw();
        Ok(())
    }
}

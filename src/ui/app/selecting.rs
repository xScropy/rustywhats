//! Choosing several messages, to do one thing with all of them.

use windows::core::Result;

use super::super::canvas::{Canvas, Rect};
use super::super::forward::ForwardPage;
use super::super::text::{Style, icon};
use super::actions::{Modal, copy_text};
use super::{App, Areas};
use crate::link::Command;
use crate::store::{Message, Status};
use crate::text::mentions;

/// As many as can be handled at once.
const MOST: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Press {
    Close,
    Delete,
    Star,
    Copy,
    Forward,
}

const BUTTONS: [(Press, &str); 5] = [
    (Press::Close, icon::CLOSE),
    (Press::Delete, icon::DELETE),
    (Press::Star, icon::STAR),
    (Press::Copy, icon::COPY),
    (Press::Forward, icon::FORWARD),
];

fn button(header: Rect, at: usize) -> Rect {
    Rect { x: header.x + header.width - 58.0 - 48.0 * at as f32, y: 11.0, width: 42.0, height: 42.0 }
}

impl App {
    pub(super) fn is_choosing(&self) -> bool {
        !self.conversation.chosen.is_empty()
    }

    pub(super) fn choose_message(&mut self, message_id: i64) {
        let chosen = &mut self.conversation.chosen;
        match chosen.iter().position(|id| *id == message_id) {
            Some(at) => {
                chosen.remove(at);
            }
            None if chosen.len() < MOST => chosen.push(message_id),
            None => self.notice = Some(format!("You can choose up to {MOST} messages.")),
        }
        self.find = None;
        self.conversation.unmark();
        self.conversation.set_hover(None);
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn stop_choosing(&mut self) {
        self.conversation.chosen.clear();
        self.redraw();
    }

    /// The chosen messages, oldest first.
    fn chosen(&self) -> Vec<&Message> {
        let mut chosen: Vec<_> = self.conversation.chosen.iter().filter_map(|id| self.conversation.message(*id)).collect();
        chosen.sort_by_key(|message| (message.time, message.id));
        chosen
    }

    pub(super) fn click_choosing(&mut self, x: f32, y: f32, areas: Areas) -> Result<()> {
        if areas.messages.contains(x, y) {
            if let Some(message_id) = self.conversation.message_at(y) {
                self.choose_message(message_id);
            }
            return Ok(());
        }
        let press = BUTTONS.into_iter().enumerate().find(|(at, _)| button(areas.header, *at).contains(x, y));
        let Some((_, (press, _))) = press else { return Ok(()) };
        let chosen = self.chosen();
        let ids: Vec<i64> = chosen.iter().map(|message| message.id).collect();
        match press {
            Press::Close => {}
            Press::Delete => {
                let all_mine = chosen.iter().all(|message| message.outgoing && message.status >= Status::Sent && !message.deleted);
                // The choice stays until the question is answered.
                self.modal = Some(Modal::DeleteChosen { messages: ids, all_mine });
                return Ok(());
            }
            Press::Star => {
                // Takes the stars away only when all have one.
                let on = !chosen.iter().all(|message| message.starred);
                for message_id in ids {
                    self.act(Command::Star { message_id, on });
                }
            }
            Press::Copy => {
                let line = |message: &&Message| {
                    let who = if message.outgoing { "You" } else { &message.sender_name };
                    let text = match message.text.as_str() {
                        "" => message.kind.label().to_owned(),
                        text => mentions::plain(text, &message.mentions),
                    };
                    format!("{who}: {text}")
                };
                let text = chosen.iter().map(line).collect::<Vec<_>>().join("\n");
                copy_text(self.hwnd, &text)?;
                self.notice = Some(format!("Copied {} messages.", ids.len()));
            }
            Press::Forward => {
                let can_go = |message: &&&Message| super::menus::Menu::of(message, 0).can_forward();
                let ids: Vec<i64> = chosen.iter().filter(can_go).map(|message| message.id).collect();
                self.stop_choosing();
                return match ids.is_empty() {
                    true => Ok(()),
                    false => self.open_forward(ForwardPage::new(ids)),
                };
            }
        }
        self.stop_choosing();
        Ok(())
    }

    pub(super) fn paint_choosing(&self, canvas: &Canvas, header: Rect) -> Result<()> {
        let theme = &self.theme;
        let ink = canvas.brush(theme.ink)?;
        let count = format!("{} selected", self.conversation.chosen.len());
        self.engine.label(&count, Style::Strong, 200.0)?.draw(&canvas.target, header.x + 24.0, 21.0, &ink);
        for (at, (press, symbol)) in BUTTONS.into_iter().enumerate() {
            let place = button(header, at);
            let tone = canvas.brush(if press == Press::Delete { theme.recording } else { theme.muted })?;
            let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
            symbol.draw(&canvas.target, place.x + (place.width - symbol.width) / 2.0, place.y + 12.0, &tone);
        }
        Ok(())
    }
}

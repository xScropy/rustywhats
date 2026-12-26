//! Looking inside the open chat, and the messages pinned to its top.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;

use super::super::find::{Find, Press};
use super::super::text::{Style, icon};
use super::super::canvas::{Canvas, Rect};
use super::{App, Areas, Event, clock};
use crate::store::Cursor;

/// As many matches as anyone would step through.
const MOST: usize = 1000;
pub(super) const PINNED: f32 = 40.0;

impl App {
    pub(super) fn open_find(&mut self) -> windows::core::Result<()> {
        self.find = Some(Find::new());
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    pub(super) fn close_find(&mut self) {
        self.find = None;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    /// The words changed.
    pub(super) fn run_find(&mut self) -> windows::core::Result<()> {
        let query = self.field.text()?;
        let (Some(find), Some(chat_id)) = (&mut self.find, self.conversation.chat_id) else { return Ok(()) };
        if find.query == query {
            return Ok(());
        }
        find.query = query.clone();
        find.searched = false;
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let found = store.search_in(chat_id, &query, MOST);
            notifier.finish(found.map(|matches| Event::Found { chat_id, query, matches }));
        });
        Ok(())
    }

    pub(super) fn found(&mut self, query: String, matches: Vec<Cursor>) {
        let Some(find) = self.find.as_mut().filter(|find| find.query == query) else { return };
        let first = matches.first().copied();
        (find.matches, find.at, find.searched) = (matches, 0, true);
        if let Some(first) = first {
            self.go_to(first);
        }
    }

    pub(super) fn press_find(&mut self, press: Press) {
        let Some(find) = &mut self.find else { return };
        match press {
            Press::Close => return self.close_find(),
            Press::Older | Press::Newer if !find.matches.is_empty() => {
                let count = find.matches.len();
                let by = if press == Press::Older { 1 } else { count - 1 };
                find.at = (find.at + by) % count;
                let at = find.matches[find.at];
                self.go_to(at);
            }
            Press::Calendar => {
                find.month = if find.month.is_some() { None } else { Some(clock::month_of(clock::now())) };
            }
            Press::Month(month) => find.month = Some(month),
            Press::Day(start) => {
                find.month = None;
                self.go_to_day(start);
            }
            _ => {}
        }
        self.redraw();
    }

    fn go_to_day(&mut self, start: i64) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.first_since(chat_id, start).map(|at| Event::GoTo { chat_id, at }));
        });
    }

    /// Asks for the messages pinned in the open chat.
    pub(super) fn load_pins(&self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.pinned(chat_id, clock::now()).map(|pins| Event::Pins { chat_id, pins }));
        });
    }

    /// Goes to the pinned message shown, and shows the next one.
    pub(super) fn press_pinned(&mut self) {
        if self.pins.is_empty() {
            return;
        }
        let at = self.pins[self.pin_at % self.pins.len()].cursor();
        self.pin_at = (self.pin_at + 1) % self.pins.len();
        self.go_to(at);
        self.redraw();
    }

    pub(super) fn paint_pinned(&self, canvas: &Canvas, areas: Areas) -> windows::core::Result<()> {
        let Some(message) = self.pins.get(self.pin_at % self.pins.len().max(1)) else { return Ok(()) };
        let theme = &self.theme;
        let strip = Rect { y: areas.header.bottom(), height: PINNED, ..areas.header };
        canvas.fill(strip, theme.panel)?;
        canvas.fill(Rect { y: strip.bottom() - 1.0, height: 1.0, ..strip }, theme.line)?;
        let accent = canvas.brush(theme.accent)?;
        self.engine.label(icon::PIN, Style::Icon, 30.0)?.draw(&canvas.target, strip.x + 20.0, strip.y + 11.0, &accent);
        let count = if self.pins.len() > 1 { format!("{} of {}", self.pin_at + 1, self.pins.len()) } else { String::new() };
        let count = self.engine.label(&count, Style::Small, 80.0)?;
        count.draw(&canvas.target, strip.x + strip.width - count.width - 18.0, strip.y + 11.0, &canvas.brush(theme.muted)?);
        let text = match message.text.as_str() {
            "" => message.kind.label().to_owned(),
            text => crate::text::mentions::plain(text, &message.mentions).replace('\n', " "),
        };
        let text = self.engine.label(&text, Style::Body, strip.width - count.width - 90.0)?;
        text.draw(&canvas.target, strip.x + 48.0, strip.y + 9.0, &canvas.brush(theme.ink)?);
        Ok(())
    }
}

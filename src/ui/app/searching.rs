//! Narrowing a search by type, writer and time, and notes about people.

use windows::core::Result;

use super::super::canvas::{Canvas, Rect};
use super::super::settings::Switch;
use super::super::text::{Style, icon};
use super::actions::Modal;
use super::{App, clock};
use crate::store::search::Type;

/// Height of the row of choices under the search box.
pub(super) const ROW: f32 = 34.0;
const DAY: i64 = 86_400;
/// How many people are offered as writers.
const WRITERS: usize = 14;

/// Each type with its name.
pub(super) const TYPES: [(Type, &str, &str); 6] = [
    (Type::Any, "Any type", icon::SEARCH),
    (Type::Photos, "Photos", icon::PHOTO),
    (Type::Videos, "Videos", icon::VIDEO),
    (Type::Voice, "Voice", icon::MICROPHONE),
    (Type::Files, "Files", icon::FILE),
    (Type::Links, "Links", icon::LINK),
];
/// Each stretch of time in days, with its name; 0 for any.
pub(super) const TIMES: [(i64, &str); 6] =
    [(0, "Any time"), (1, "Last 24 hours"), (7, "Last 7 days"), (30, "Last 30 days"), (365, "Last year"), (1_095, "Last 3 years")];

fn place(row: Rect, at: usize) -> Rect {
    let width = (row.width - 28.0 - 12.0) / 3.0;
    Rect { x: row.x + 14.0 + at as f32 * (width + 6.0), y: row.y, width, height: 28.0 }
}

impl App {
    /// Whether the row of choices is shown.
    pub(super) fn narrows(&self) -> bool {
        self.naming.is_none() && (self.narrowing || !self.query.is_empty() || !self.wanted.is_any())
    }

    pub(super) fn paint_narrowing(&self, canvas: &Canvas, row: Rect) -> Result<()> {
        let theme = &self.theme;
        let kind = TYPES.iter().find(|(kind, ..)| *kind == self.wanted.kind).map_or("", |(_, name, _)| name);
        let writer = match self.wanted.sender.as_deref() {
            None => "Anyone".to_owned(),
            Some("me") => "You".to_owned(),
            Some(jid) => self.chats.iter().find(|chat| chat.jid == jid).map_or_else(|| "Someone".into(), |chat| chat.name.clone()),
        };
        let time = TIMES.iter().find(|(days, _)| *days == self.wanted_days).map_or("", |(_, name)| name);
        let on = [self.wanted.kind != Type::Any, self.wanted.sender.is_some(), self.wanted_days > 0];
        for (at, text) in [kind, writer.as_str(), time].into_iter().enumerate() {
            let place = place(row, at);
            canvas.fill_rounded(place, 14.0, if on[at] { theme.accent } else { theme.field })?;
            let label = self.engine.label(text, Style::Small, place.width - 14.0)?;
            let tone = canvas.brush(if on[at] { theme.on_accent } else { theme.ink })?;
            label.draw(&canvas.target, place.x + (place.width - label.width) / 2.0, place.y + 6.0, &tone);
        }
        Ok(())
    }

    pub(super) fn click_narrowing(&mut self, x: f32, y: f32, row: Rect) {
        let writers = || {
            let people = self.chats.iter().filter(|chat| !chat.is_group).take(WRITERS);
            people.map(|chat| (chat.jid.clone(), chat.name.clone())).collect()
        };
        self.modal = match (0..3).find(|at| place(row, *at).contains(x, y)) {
            Some(0) => Some(Modal::WantedType),
            Some(1) => Some(Modal::WantedWriter(writers())),
            Some(_) => Some(Modal::WantedTime),
            None => return,
        };
    }

    pub(super) fn want_type(&mut self, kind: Type) -> Result<()> {
        self.wanted.kind = kind;
        self.search_again()
    }

    pub(super) fn want_writer(&mut self, jid: Option<String>) -> Result<()> {
        self.wanted.sender = jid;
        self.search_again()
    }

    pub(super) fn want_time(&mut self, days: i64) -> Result<()> {
        self.wanted_days = days;
        self.wanted.since = if days == 0 { 0 } else { clock::now() - days * DAY };
        self.search_again()
    }

    /// The button in the search box: shows the choices, or drops them.
    pub(super) fn press_narrow(&mut self) -> Result<()> {
        self.narrowing = !self.narrowing && self.wanted.is_any();
        if !self.narrowing {
            self.wanted = Default::default();
            self.wanted_days = 0;
        }
        self.search_again()
    }

    fn search_again(&mut self) -> Result<()> {
        self.place_boxes();
        self.run_search()?;
        self.redraw();
        Ok(())
    }

    pub(super) fn set_note(&mut self, jid: String, text: String) {
        if let Some((_, details)) = self.details.as_mut().filter(|(_, details)| details.person.jid == jid) {
            details.note.clone_from(&text);
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.set_note(&jid, &text) {
                notifier.send(super::Event::Failed(error.to_string()));
            }
        });
        // Written about someone, it should be seen beside their chat.
        if !self.settings.is_on(Switch::Details) {
            let change = self.settings.flip(Switch::Details);
            self.keep_setting(change);
            self.place_boxes();
        }
        self.redraw();
    }
}

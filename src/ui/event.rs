//! Writing an event: what, where and when.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::link::NewEvent;

const TOP: f32 = 66.0;
const ROW: f32 = 46.0;
pub const HINTS: [&str; 3] = ["What", "Where, if it has a place", "More about it, if you like"];
/// How long it may last, in minutes; 0 for not said.
const LENGTHS: [i64; 9] = [0, 30, 60, 90, 120, 180, 240, 480, 1_440];
/// A year ahead is far enough.
const LAST_DAY: i64 = 366;

/// What is chosen by going back and forth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Day,
    Time,
    Length,
}

const ROWS: [Row; 3] = [Row::Day, Row::Time, Row::Length];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Line(usize),
    Step(Row, i64),
    Send,
}

pub struct EventPage {
    pub chat_id: i64,
    pub lines: [String; 3],
    /// Which line is being written.
    pub at: usize,
    /// Days from today, and the minute of that day.
    day: i64,
    minute: i64,
    length: usize,
}

impl EventPage {
    /// Starts with the next full hour but one.
    pub fn new(chat_id: i64, now: i64) -> Self {
        let next = clock::local(now).minute_of_day() / 60 * 60 + 120;
        Self { chat_id, lines: Default::default(), at: 0, day: next / 1_440, minute: next % 1_440, length: 0 }
    }

    pub fn step(&mut self, row: Row, by: i64) {
        match row {
            Row::Day => self.day = (self.day + by).clamp(0, LAST_DAY),
            Row::Time => self.minute = (self.minute + by * 15).rem_euclid(1_440),
            Row::Length => self.length = (self.length as i64 + by).rem_euclid(LENGTHS.len() as i64) as usize,
        }
    }

    pub fn ready(&self, now: i64) -> std::result::Result<NewEvent, &'static str> {
        let [name, place, about] = self.lines.each_ref().map(|line| line.trim().to_owned());
        let start = clock::at(now, self.day, self.minute);
        if name.is_empty() {
            return Err("Write what it is first.");
        }
        if start <= now {
            return Err("This time has passed.");
        }
        let end = if LENGTHS[self.length] == 0 { 0 } else { start + LENGTHS[self.length] * 60 };
        Ok(NewEvent { name, place, about, start, end })
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 460.0);
        Rect { x: area.x + (area.width - width) / 2.0, width, ..area }
    }

    fn line(area: Rect, at: usize) -> Rect {
        Rect { y: area.y + TOP + at as f32 * ROW, height: ROW - 6.0, ..Self::column(area) }
    }

    fn row(area: Rect, at: usize) -> Rect {
        Rect { y: area.y + TOP + 3.0 * ROW + 12.0 + at as f32 * ROW, height: ROW - 6.0, ..Self::column(area) }
    }

    /// The buttons at the ends of what is chosen.
    fn steps(row: Rect) -> [Rect; 2] {
        let back = Rect { x: row.x + 100.0, width: 40.0, ..row };
        [back, Rect { x: row.x + row.width - 40.0, ..back }]
    }

    fn send(area: Rect) -> Rect {
        Rect { y: Self::row(area, 3).y + 10.0, height: 42.0, ..Self::column(area) }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    pub fn field_area(&self, area: Rect) -> Rect {
        let line = Self::line(area, self.at);
        Rect { x: line.x + 14.0, y: line.y + (line.height - 24.0) / 2.0, width: line.width - 28.0, height: 24.0 }
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if Self::send(area).contains(x, y) {
            return Some(Press::Send);
        }
        for (at, row) in ROWS.into_iter().enumerate() {
            let [back, on] = Self::steps(Self::row(area, at));
            if back.contains(x, y) {
                return Some(Press::Step(row, -1));
            }
            if on.contains(x, y) {
                return Some(Press::Step(row, 1));
            }
        }
        (0..self.lines.len()).find(|at| Self::line(area, *at).contains(x, y)).map(Press::Line)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect, now: i64) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let column = Self::column(area);
        engine.label("New event", Style::Strong, column.width)?.draw(target, column.x, area.y + 20.0, &ink);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        for (at, text) in self.lines.iter().enumerate() {
            let place = Self::line(area, at);
            if at == self.at {
                let edge = Rect { x: place.x - 1.5, y: place.y - 1.5, width: place.width + 3.0, height: place.height + 3.0 };
                canvas.fill_rounded(edge, 11.0, theme.accent)?;
            }
            canvas.fill_rounded(place, 10.0, theme.field)?;
            if at != self.at {
                let (text, tone) = if text.is_empty() { (HINTS[at], &muted) } else { (text.as_str(), &ink) };
                engine.label(text, Style::Body, place.width - 28.0)?.draw(target, place.x + 14.0, place.y + 9.0, tone);
            }
        }
        let start = clock::local(clock::at(now, self.day, self.minute));
        let length = match LENGTHS[self.length] {
            0 => "Not said".to_owned(),
            30 => "Half an hour".to_owned(),
            60 => "An hour".to_owned(),
            90 => "An hour and a half".to_owned(),
            1_440 => "A whole day".to_owned(),
            minutes => format!("{} hours", minutes / 60),
        };
        let shown = [("Day", start.day(clock::local(now))), ("Starts", start.time()), ("Lasts", length)];
        for (at, (name, value)) in shown.into_iter().enumerate() {
            let row = Self::row(area, at);
            engine.label(name, Style::Body, 90.0)?.draw(target, row.x + 4.0, row.y + 9.0, &muted);
            let [back, on] = Self::steps(row);
            for (place, symbol) in [(back, icon::LEFT), (on, icon::RIGHT)] {
                canvas.fill_rounded(place, 10.0, theme.selected)?;
                let symbol = engine.label(symbol, Style::Icon, 30.0)?;
                symbol.draw(target, place.x + (place.width - symbol.width) / 2.0, place.y + 12.0, &ink);
            }
            let room = on.x - back.x - back.width;
            let label = engine.label(&value, Style::Body, room - 10.0)?;
            label.draw(target, back.x + back.width + (room - label.width) / 2.0, row.y + 9.0, &ink);
        }
        let (send, is_ready) = (Self::send(area), self.ready(now).is_ok());
        canvas.fill_rounded(send, 10.0, if is_ready { theme.accent } else { theme.selected })?;
        let label = engine.label("Send event", Style::Strong, send.width)?;
        let tone = canvas.brush(if is_ready { theme.on_accent } else { theme.muted })?;
        label.draw(target, send.x + (send.width - label.width) / 2.0, send.y + 10.0, &tone);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, width: 600.0, height: 480.0 };

    #[test]
    fn an_event_needs_a_name_and_a_time_to_come() {
        let now = clock::at(clock::now(), 0, 12 * 60);
        let mut page = EventPage::new(1, now);
        assert!(page.ready(now).is_err());
        page.lines[0] = "عيد ميلاد".into();
        let event = page.ready(now).unwrap();
        assert_eq!((event.start - now, event.end), (2 * 3_600, 0));
        page.step(Row::Time, -12);
        assert!(page.ready(now).is_err(), "an hour ago");
        page.step(Row::Day, 1);
        page.step(Row::Length, 2);
        let event = page.ready(now).unwrap();
        assert_eq!(event.end - event.start, 3_600);
    }

    #[test]
    fn everything_fits_and_can_be_pressed() {
        let page = EventPage::new(1, clock::now());
        assert!(EventPage::send(AREA).bottom() <= AREA.height);
        for (at, row) in ROWS.into_iter().enumerate() {
            let [back, on] = EventPage::steps(EventPage::row(AREA, at));
            assert_eq!(page.hit(back.x + 5.0, back.y + 5.0, AREA), Some(Press::Step(row, -1)));
            assert_eq!(page.hit(on.x + 5.0, on.y + 5.0, AREA), Some(Press::Step(row, 1)));
        }
    }
}

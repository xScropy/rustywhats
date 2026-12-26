//! Looking inside one chat: a bar with the words, and a calendar of days.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Cursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Older,
    Newer,
    Calendar,
    Month(i32),
    /// Midnight at the start of the chosen day.
    Day(i64),
    /// Somewhere on the bar where nothing happens.
    Nothing,
}

pub struct Find {
    pub query: String,
    /// Newest first.
    pub matches: Vec<Cursor>,
    pub at: usize,
    pub searched: bool,
    /// The month shown, as years times twelve and months.
    pub month: Option<i32>,
}

const CELL: f32 = 38.0;
const WEEK: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

impl Find {
    pub fn new() -> Self {
        Self { query: String::new(), matches: Vec::new(), at: 0, searched: false, month: None }
    }

    fn button(header: Rect, index: usize) -> Rect {
        Rect { x: header.x + header.width - 54.0 - 42.0 * index as f32, y: 12.0, width: 40.0, height: 40.0 }
    }

    const BUTTONS: [(Press, &str); 4] = [
        (Press::Close, icon::CLOSE),
        (Press::Calendar, icon::DAY),
        (Press::Newer, icon::DOWN),
        (Press::Older, icon::UP),
    ];

    /// The words box, without its rounded ground.
    pub fn field_area(header: Rect) -> Rect {
        let ground = Self::ground(header);
        Rect { x: ground.x + 38.0, y: ground.y + 9.0, width: (ground.width - 50.0).max(1.0), height: 22.0 }
    }

    fn ground(header: Rect) -> Rect {
        let right = Self::button(header, 3).x - 84.0;
        Rect { x: header.x + 16.0, y: 12.0, width: (right - header.x - 16.0).max(60.0), height: 40.0 }
    }

    fn calendar(header: Rect) -> Rect {
        let width = CELL * 7.0 + 24.0;
        Rect { x: header.x + header.width - width - 14.0, y: header.bottom() + 6.0, width, height: CELL * 8.0 + 20.0 }
    }

    /// Each day of the month with its place.
    fn days(month: i32, header: Rect) -> impl Iterator<Item = (u32, Rect)> {
        let (year, number) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        let first = clock::weekday(year, number, 1);
        let panel = Self::calendar(header);
        (1..=clock::days_in(year, number)).map(move |day| {
            let at = first + day - 1;
            let x = panel.x + 12.0 + (at % 7) as f32 * CELL;
            let y = panel.y + 10.0 + (2 + at / 7) as f32 * CELL;
            (day, Rect { x, y, width: CELL, height: CELL })
        })
    }

    fn arrows(header: Rect) -> [Rect; 2] {
        let panel = Self::calendar(header);
        let place = |x| Rect { x, y: panel.y + 8.0, width: CELL, height: CELL };
        [place(panel.x + 12.0), place(panel.x + panel.width - 12.0 - CELL)]
    }

    pub fn hit(&self, x: f32, y: f32, header: Rect, now: i64) -> Option<Press> {
        if let Some(month) = self.month
            && Self::calendar(header).contains(x, y)
        {
            let [before, after] = Self::arrows(header);
            if before.contains(x, y) {
                return Some(Press::Month(month - 1));
            }
            if after.contains(x, y) {
                return Some(if month < clock::month_of(now) { Press::Month(month + 1) } else { Press::Nothing });
            }
            let day = Self::days(month, header).find(|(_, place)| place.contains(x, y));
            let start = day.map(|(day, _)| clock::start_of(now, month.div_euclid(12), month.rem_euclid(12) as u32 + 1, day));
            return Some(start.filter(|start| *start <= now).map_or(Press::Nothing, Press::Day));
        }
        if !header.contains(x, y) {
            return None;
        }
        let found = Self::BUTTONS.into_iter().enumerate().find(|(index, _)| Self::button(header, *index).contains(x, y));
        Some(found.map_or(Press::Nothing, |(_, (press, _))| press))
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, header: Rect) -> Result<()> {
        let muted = canvas.brush(theme.muted)?;
        let ground = Self::ground(header);
        canvas.fill_rounded(ground, 12.0, theme.field)?;
        engine.label(icon::SEARCH, Style::Icon, 30.0)?.draw(&canvas.target, ground.x + 11.0, ground.y + 10.0, &muted);
        for (index, (press, symbol)) in Self::BUTTONS.into_iter().enumerate() {
            let place = Self::button(header, index);
            let on = press == Press::Calendar && self.month.is_some();
            let symbol = engine.label(symbol, Style::Icon, 30.0)?;
            let tone = if on { canvas.brush(theme.accent)? } else { muted.clone() };
            symbol.draw(&canvas.target, place.x + (place.width - symbol.width) / 2.0, place.y + 11.0, &tone);
        }
        let count = match (self.matches.len(), self.query.trim().is_empty()) {
            (_, true) => String::new(),
            (0, _) if self.searched => "Not found".into(),
            (0, _) => String::new(),
            (count, _) => format!("{} of {count}", self.at + 1),
        };
        let count = engine.label(&count, Style::Small, 78.0)?;
        count.draw(&canvas.target, ground.x + ground.width + 8.0, ground.y + 12.0, &muted);
        Ok(())
    }

    pub fn paint_calendar(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, header: Rect, now: i64) -> Result<()> {
        let Some(month) = self.month else { return Ok(()) };
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let panel = Self::calendar(header);
        canvas.fill_rounded(Rect { x: panel.x - 1.0, y: panel.y - 1.0, width: panel.width + 2.0, height: panel.height + 2.0 }, 15.0, theme.line)?;
        canvas.fill_rounded(panel, 14.0, theme.panel)?;
        let (year, number) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        let title = engine.label(&format!("{} {year}", clock::month_name(number)), Style::Strong, 200.0)?;
        title.draw(&canvas.target, panel.x + (panel.width - title.width) / 2.0, panel.y + 17.0, &ink);
        for (place, symbol) in Self::arrows(header).into_iter().zip([icon::LEFT, icon::RIGHT]) {
            engine.label(symbol, Style::Icon, 30.0)?.draw(&canvas.target, place.x + 11.0, place.y + 10.0, &muted);
        }
        for (index, name) in WEEK.into_iter().enumerate() {
            let label = engine.label(name, Style::Small, CELL)?;
            let x = panel.x + 12.0 + index as f32 * CELL + (CELL - label.width) / 2.0;
            label.draw(&canvas.target, x, panel.y + 20.0 + CELL, &muted);
        }
        let (this_month, today) = (clock::month_of(now), clock::local(now).date().2);
        for (day, place) in Self::days(month, header) {
            let is_today = month == this_month && day == today;
            if is_today {
                let mark = Rect { x: place.x + 3.0, y: place.y + 3.0, width: CELL - 6.0, height: CELL - 6.0 };
                canvas.fill_rounded(mark, 9.0, theme.selected)?;
            }
            let label = engine.label(&day.to_string(), Style::Body, CELL)?;
            let is_future = month > this_month || month == this_month && day > today;
            let tone = if is_future { canvas.brush(theme.line)? } else { ink.clone() };
            label.draw(&canvas.target, place.x + (CELL - label.width) / 2.0, place.y + 8.0, &tone);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: Rect = Rect { x: 408.0, y: 0.0, width: 500.0, height: 64.0 };
    const NOW: i64 = 1_766_700_000;

    #[test]
    fn a_day_of_the_calendar_starts_at_midnight() {
        let month = clock::month_of(NOW);
        let find = Find { month: Some(month), ..Find::new() };
        let mut last = 0;
        for (day, place) in Find::days(month, HEADER) {
            match find.hit(place.x + 5.0, place.y + 5.0, HEADER, NOW) {
                Some(Press::Day(start)) => {
                    let local = clock::local(start);
                    assert_eq!((local.date().2, local.minute_of_day()), (day, 0));
                    assert!(start > last && start <= NOW);
                    last = start;
                }
                other => assert!(day > clock::local(NOW).date().2 && other == Some(Press::Nothing)),
            }
        }
        assert!(last > 0);
    }

    #[test]
    fn months_go_back_but_not_into_the_future() {
        let find = Find { month: Some(clock::month_of(NOW)), ..Find::new() };
        let [before, after] = Find::arrows(HEADER);
        assert_eq!(find.hit(after.x + 5.0, after.y + 5.0, HEADER, NOW), Some(Press::Nothing));
        assert_eq!(find.hit(before.x + 5.0, before.y + 5.0, HEADER, NOW), Some(Press::Month(clock::month_of(NOW) - 1)));
        assert_eq!(Find::new().hit(before.x + 5.0, before.y + 5.0, HEADER, NOW), None, "closed");
    }
}

//! Choosing when a message is sent, and the messages waiting for their time.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::later::{Later, Plan};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    /// Moves one part of the time: 0 the day, 1 the hour, 2 the minute.
    Turn(usize, i64),
    /// Every so many days; 0 for once.
    Repeat(i64),
    Schedule,
    Remove(i64),
    SendNow(i64),
}

pub struct LaterPage {
    pub chat_id: i64,
    chat: String,
    /// Empty when the page was opened only to look at the list.
    pub text: String,
    day: i64,
    minute: i64,
    pub repeat: i64,
    pub items: Vec<Later>,
    scroll: f32,
}

const DAY: i64 = 24 * 60;
/// WhatsApp does not hold messages longer than this either.
const FURTHEST: i64 = 60;
const TOP: f32 = 60.0;
const ROW: f32 = 78.0;

fn column(area: Rect) -> Rect {
    let width = (area.width - 40.0).clamp(100.0, 500.0);
    Rect { x: area.x + (area.width - width) / 2.0, width, ..area }
}

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
}

/// One of the three turning parts: its whole place.
fn part(area: Rect, index: usize) -> Rect {
    let column = column(area);
    let (left, width) = [(0.0, 0.5), (0.52, 0.23), (0.77, 0.23)][index];
    Rect { x: column.x + left * column.width, y: area.y + TOP + 72.0, width: width * column.width, height: 46.0 }
}

fn arrow(part: Rect, up: bool) -> Rect {
    Rect { x: if up { part.x + part.width - 36.0 } else { part.x }, width: 36.0, ..part }
}

/// How often: once, every day, every week.
const REPEATS: [(i64, &str); 3] = [(0, "Once"), (1, "Every day"), (7, "Every week")];

fn repeat_place(area: Rect, at: usize) -> Rect {
    let column = column(area);
    let width = (column.width - 16.0) / 3.0;
    Rect { x: column.x + at as f32 * (width + 8.0), y: area.y + TOP + 128.0, width, height: 36.0 }
}

fn schedule_button(area: Rect) -> Rect {
    Rect { y: area.y + TOP + 174.0, height: 46.0, ..column(area) }
}

impl LaterPage {
    /// Starts at the next full hour.
    pub fn new(chat_id: i64, chat: String, text: String, now: i64) -> Self {
        let minute = (clock::local(now).minute_of_day() / 60 + 1) * 60;
        Self { chat_id, chat, text, day: minute / DAY, minute: minute % DAY, repeat: 0, items: Vec::new(), scroll: 0.0 }
    }

    pub fn turn(&mut self, part: usize, by: i64) {
        match part {
            0 => self.day = (self.day + by).clamp(0, FURTHEST),
            1 => self.minute = (self.minute + by * 60).rem_euclid(DAY),
            _ => self.minute = self.minute / 60 * 60 + (self.minute % 60 + by * 5).rem_euclid(60),
        }
    }

    pub fn time(&self, now: i64) -> i64 {
        clock::at(now, self.day, self.minute)
    }

    fn list(&self, area: Rect) -> Rect {
        let top = if self.text.is_empty() { TOP } else { TOP + 244.0 };
        Rect { y: area.y + top, height: (area.height - top).max(0.0), ..column(area) }
    }

    fn row(&self, area: Rect, index: usize) -> Rect {
        let list = self.list(area);
        Rect { y: list.y + 34.0 + index as f32 * ROW - self.scroll, height: ROW - 8.0, ..list }
    }

    fn remove(row: Rect) -> Rect {
        Rect { x: row.x + row.width - 46.0, y: row.y + 15.0, width: 40.0, height: 40.0 }
    }

    fn send_now(row: Rect) -> Rect {
        Rect { x: row.x + row.width - 136.0, y: row.y + 18.0, width: 86.0, height: 34.0 }
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let height = 54.0 + self.items.len() as f32 * ROW;
        self.scroll = (self.scroll + delta).clamp(0.0, (height - self.list(area).height).max(0.0));
    }

    /// Turning the wheel over a part of the time changes it.
    pub fn wheel(&mut self, delta: f32, x: f32, y: f32, area: Rect) {
        match (0..3).find(|index| !self.text.is_empty() && part(area, *index).contains(x, y)) {
            Some(index) => self.turn(index, if delta < 0.0 { 1 } else { -1 }),
            None => self.scroll_by(delta, area),
        }
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if !self.text.is_empty() {
            for index in 0..3 {
                for (up, by) in [(false, -1), (true, 1)] {
                    if arrow(part(area, index), up).contains(x, y) {
                        return Some(Press::Turn(index, by));
                    }
                }
            }
            if let Some((_, (days, _))) = REPEATS.iter().enumerate().find(|(at, _)| repeat_place(area, *at).contains(x, y)) {
                return Some(Press::Repeat(*days));
            }
            if schedule_button(area).contains(x, y) {
                return Some(Press::Schedule);
            }
        }
        if !self.list(area).contains(x, y) {
            return None;
        }
        self.items.iter().enumerate().find_map(|(index, item)| {
            let row = self.row(area, index);
            if Self::remove(row).contains(x, y) {
                return Some(Press::Remove(item.id));
            }
            (item.plan == Plan::Missed && Self::send_now(row).contains(x, y)).then_some(Press::SendNow(item.id))
        })
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let target = &canvas.target;
        let (now, column) = (clock::now(), column(area));
        let today = clock::local(now);
        let title = if self.text.is_empty() { "Messages for later" } else { "Send later to" };
        let title = engine.label(title, Style::Strong, 220.0)?;
        title.draw(target, column.x, area.y + 22.0, &ink);
        let place = close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 10.0, &muted);
        if !self.text.is_empty() {
            let name = engine.label(&self.chat, Style::Strong, column.width - title.width - 10.0)?;
            name.draw(target, column.x + title.width + 8.0, area.y + 22.0, &accent);
            let card = Rect { y: area.y + TOP, height: 56.0, ..column };
            canvas.fill_rounded(card, 12.0, theme.mine)?;
            let text = engine.label(&self.text.replace('\n', " "), Style::Body, card.width - 32.0)?;
            text.draw(target, card.x + 16.0, card.y + 17.0, &ink);
            let when = clock::local(self.time(now));
            let texts = [when.day(today), when.hour_text(), format!(":{:02}", self.minute % 60)];
            for (index, text) in texts.iter().enumerate() {
                let place = part(area, index);
                canvas.fill_rounded(place, 12.0, theme.panel)?;
                for (up, symbol) in [(false, icon::LEFT), (true, icon::RIGHT)] {
                    let arrow = arrow(place, up);
                    engine.label(symbol, Style::Icon, 30.0)?.draw(target, arrow.x + 9.0, arrow.y + 13.0, &accent);
                }
                let label = engine.label(text, Style::Body, place.width - 74.0)?;
                label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 12.0, &ink);
            }
            for (at, (days, name)) in REPEATS.into_iter().enumerate() {
                let (place, on) = (repeat_place(area, at), days == self.repeat);
                canvas.fill_rounded(place, 10.0, if on { theme.accent } else { theme.panel })?;
                let label = engine.label(name, Style::Small, place.width)?;
                let tone = canvas.brush(if on { theme.on_accent } else { theme.ink })?;
                label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 9.0, &tone);
            }
            let ready = self.time(now) > now;
            let button = schedule_button(area);
            canvas.fill_rounded(button, 12.0, if ready { theme.accent } else { theme.selected })?;
            let text = if ready { "Send at this time" } else { "This time has passed" };
            let label = engine.label(text, Style::Strong, button.width)?;
            let tone = if ready { canvas.brush(theme.on_accent)? } else { muted.clone() };
            label.draw(target, button.x + (button.width - label.width) / 2.0, button.y + 11.0, &tone);
        }
        let list = self.list(area);
        canvas.clipped(list, || {
            let heading = if self.items.is_empty() { "Nothing is waiting" } else { "Waiting" };
            engine.label(heading, Style::Strong, list.width)?.draw(target, list.x, list.y + 4.0 - self.scroll, &accent);
            for (index, item) in self.items.iter().enumerate() {
                let row = self.row(area, index);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                canvas.fill_rounded(row, 12.0, theme.panel)?;
                let room = row.width - if item.plan == Plan::Missed { 160.0 } else { 70.0 };
                let when = clock::local(item.send_at);
                let when = engine.label(&format!("{}, {}", when.day(today), when.time()), Style::Small, 220.0)?;
                when.draw(target, row.x + 16.0, row.y + 6.0, &accent);
                let chat = engine.label(&item.chat, Style::Small, (room - when.width - 12.0).max(1.0))?;
                chat.draw(target, row.x + 28.0 + when.width, row.y + 6.0, &muted);
                engine.label(&item.text.replace('\n', " "), Style::Body, room)?.draw(target, row.x + 16.0, row.y + 24.0, &ink);
                engine.label(describe(item, now), Style::Small, room)?.draw(target, row.x + 16.0, row.y + 48.0, &muted);
                let remove = Self::remove(row);
                engine.label(icon::DELETE, Style::Icon, 30.0)?.draw(target, remove.x + 11.0, remove.y + 11.0, &muted);
                if item.plan == Plan::Missed {
                    let button = Self::send_now(row);
                    canvas.fill_rounded(button, 10.0, theme.accent)?;
                    let label = engine.label("Send now", Style::Small, button.width)?;
                    let x = button.x + (button.width - label.width) / 2.0;
                    label.draw(target, x, button.y + 8.0, &canvas.brush(theme.on_accent)?);
                }
            }
            Ok(())
        })
    }
}

/// How a message will leave, in plain words.
fn describe(item: &Later, now: i64) -> &'static str {
    match item.plan {
        Plan::New => "Getting ready…",
        Plan::Here if item.repeat == 1 => "Every day, while this computer and RustyWhats are on",
        Plan::Here if item.repeat > 1 => "Every week, while this computer and RustyWhats are on",
        Plan::Here => "RustyWhats sends it: keep this computer and RustyWhats on",
        Plan::WhatsApp if item.send_at > now => "WhatsApp sends it, even with this computer off",
        Plan::WhatsApp => "Waiting for WhatsApp to say it was sent",
        Plan::Missed => "RustyWhats was closed at that time",
        Plan::Unsure => "WhatsApp has not confirmed. Check on your phone",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 408.0, y: 0.0, width: 640.0, height: 720.0 };
    const NOW: i64 = 1_766_700_000;

    fn item(id: i64, plan: Plan) -> Later {
        Later {
            repeat: 0,
            id,
            chat_id: 1,
            jid: String::new(),
            chat: "سارة".into(),
            text: "أهلا".into(),
            send_at: NOW,
            plan,
            remote_id: String::new(),
            reveal_id: String::new(),
        }
    }

    #[test]
    fn the_time_starts_soon_and_turns_without_jumping() {
        let mut page = LaterPage::new(1, "سارة".into(), "أهلا".into(), NOW);
        let start = page.time(NOW);
        assert!((1..=3_600).contains(&(start - NOW)), "within the hour");
        page.turn(2, -1);
        assert_eq!(page.time(NOW), start + 55 * 60, "minutes turn within the hour");
        page.turn(2, 1);
        page.turn(0, 1);
        assert_eq!(page.time(NOW), start + 24 * 3_600);
        page.turn(0, -9);
        assert_eq!(page.day, 0, "never before today");
        page.turn(0, 1_000);
        assert_eq!(page.day, FURTHEST);
    }

    #[test]
    fn a_missed_message_is_sent_only_when_asked() {
        let mut page = LaterPage::new(1, String::new(), String::new(), NOW);
        page.items = vec![item(5, Plan::Here), item(6, Plan::Missed)];
        let press = |place: Rect| page.hit(place.x + 5.0, place.y + 5.0, AREA);
        assert_eq!(press(LaterPage::send_now(page.row(AREA, 0))), None);
        assert_eq!(press(LaterPage::send_now(page.row(AREA, 1))), Some(Press::SendNow(6)));
        assert_eq!(press(LaterPage::remove(page.row(AREA, 0))), Some(Press::Remove(5)));
        assert_eq!(press(schedule_button(AREA)), None, "there is nothing to schedule");
    }
}

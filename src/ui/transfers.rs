//! Files on their way here or to WhatsApp: how far they are, how long they
//! will take, and where they are kept.

use std::time::{Duration, Instant};

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Kind;
use crate::text::files::size_text;

const ROW: f32 = 70.0;
const TOP: f32 = 134.0;
/// Finished ones beyond this are forgotten, the oldest first.
const KEPT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub message_id: i64,
    /// To WhatsApp, rather than from it.
    pub up: bool,
    pub name: String,
    pub chat: String,
    pub kind: Kind,
    pub done: u64,
    pub total: u64,
    pub state: State,
    /// Bytes a second, evened out.
    speed: f64,
    /// When, and at how many bytes, the speed was last taken.
    looked: (Instant, u64),
}

impl Transfer {
    fn new(message_id: i64, up: bool, now: Instant) -> Self {
        Self {
            message_id,
            up,
            name: String::new(),
            chat: String::new(),
            kind: Kind::File,
            done: 0,
            total: 0,
            state: State::Running,
            speed: 0.0,
            looked: (now, 0),
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == State::Running
    }

    /// From 0 to 1.
    pub fn part(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64).min(1.0) as f32 }
    }

    fn moved(&mut self, done: u64, total: u64, now: Instant) {
        if done < self.done {
            // Begun again, from another of WhatsApp's computers.
            (self.looked, self.speed) = ((now, done), 0.0);
        }
        (self.done, self.total) = (done, total.max(done));
        let passed = now.duration_since(self.looked.0).as_secs_f64();
        if passed >= 0.5 {
            let speed = done.saturating_sub(self.looked.1) as f64 / passed;
            self.speed = if self.speed == 0.0 { speed } else { self.speed * 0.6 + speed * 0.4 };
            self.looked = (now, done);
        }
    }

    /// How long the rest takes at this speed, once that is known.
    pub fn left(&self) -> Option<Duration> {
        let rest = self.total.saturating_sub(self.done);
        (self.speed > 1.0 && self.is_running()).then(|| Duration::from_secs_f64((rest as f64 / self.speed).min(360_000.0)))
    }

    /// As shown on the message itself.
    pub fn brief(&self) -> String {
        let part = format!("{:.0}%", self.part() * 100.0);
        match self.left() {
            Some(left) => format!("{part}  ·  {}", left_text(left)),
            None => part,
        }
    }

    pub fn detail(&self) -> String {
        match &self.state {
            State::Failed(reason) => reason.clone(),
            State::Done => format!("{}  ·  {}", size_text(self.total), if self.up { "sent" } else { "here" }),
            State::Running if self.total == 0 => "Starting…".into(),
            State::Running => {
                let mut text = format!("{} of {}", size_text(self.done), size_text(self.total));
                if let Some(left) = self.left() {
                    text += &format!("  ·  {}/s  ·  {}", size_text(self.speed as u64), left_text(left));
                }
                text
            }
        }
    }
}

fn left_text(left: Duration) -> String {
    match left.as_secs() {
        0 | 1 => "almost done".into(),
        seconds @ 2..60 => format!("{seconds} s left"),
        seconds @ 60..3_600 => format!("{} min left", (seconds + 30) / 60),
        seconds => format!("{} h {} min left", seconds / 3_600, seconds % 3_600 / 60),
    }
}

/// All of them, the newest first.
#[derive(Default)]
pub struct Transfers(Vec<Transfer>);

impl Transfers {
    pub fn running(&self) -> usize {
        self.0.iter().filter(|one| one.is_running()).count()
    }

    pub fn of(&self, message_id: i64) -> Option<&Transfer> {
        self.0.iter().find(|one| one.message_id == message_id)
    }

    /// Notes how far one is; returns whether it is new.
    pub fn moved(&mut self, message_id: i64, up: bool, done: u64, total: u64, now: Instant) -> bool {
        let running = self.0.iter_mut().find(|one| one.message_id == message_id && one.is_running());
        if let Some(one) = running {
            one.moved(done, total, now);
            return false;
        }
        self.0.retain(|one| one.message_id != message_id);
        let mut one = Transfer::new(message_id, up, now);
        one.moved(done, total, now);
        self.0.insert(0, one);
        self.0.truncate(KEPT);
        true
    }

    pub fn name(&mut self, message_id: i64, name: String, chat: String, kind: Kind) {
        if let Some(one) = self.0.iter_mut().find(|one| one.message_id == message_id) {
            (one.name, one.chat, one.kind) = (name, chat, kind);
        }
    }

    pub fn ended(&mut self, message_id: i64, problem: Option<String>) {
        if let Some(one) = self.0.iter_mut().find(|one| one.message_id == message_id && one.is_running()) {
            one.state = match problem {
                Some(problem) => State::Failed(problem),
                None => State::Done,
            };
            one.done = if one.state == State::Done { one.total } else { one.done };
        }
    }

    pub fn clear_ended(&mut self) {
        self.0.retain(Transfer::is_running);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    /// Another folder to save in.
    Choose,
    /// Back to the usual one.
    Usual,
    OpenFolder,
    ClearEnded,
    /// These mean the message with this id.
    Stop(i64),
    Again(i64),
    ShowInFolder(i64),
    Open(i64),
}

#[derive(Default)]
pub struct TransfersPage {
    scroll: f32,
}

fn column(area: Rect) -> Rect {
    let width = (area.width - 40.0).clamp(100.0, 620.0);
    Rect { x: area.x + (area.width - width) / 2.0, width, ..area }
}

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
}

/// The buttons beside the folder's name.
fn folder_button(area: Rect, at: usize) -> Rect {
    let column = column(area);
    Rect { x: column.x + column.width - 92.0 * (at + 1) as f32 + 6.0, y: area.y + 65.0, width: 82.0, height: 32.0 }
}

fn clear_button(area: Rect) -> Rect {
    let column = column(area);
    Rect { x: column.x + column.width - 130.0, y: area.y + 104.0, width: 130.0, height: 26.0 }
}

impl TransfersPage {
    fn list(area: Rect) -> Rect {
        Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..column(area) }
    }

    fn row(&self, area: Rect, at: usize) -> Rect {
        let list = Self::list(area);
        Rect { y: list.y + at as f32 * ROW - self.scroll, height: ROW - 8.0, ..list }
    }

    fn button(row: Rect) -> Rect {
        Rect { x: row.x + row.width - 48.0, width: 44.0, ..row }
    }

    pub fn scroll_by(&mut self, delta: f32, transfers: &Transfers, area: Rect) {
        let height = transfers.0.len() as f32 * ROW + 12.0;
        self.scroll = (self.scroll + delta).clamp(0.0, (height - Self::list(area).height).max(0.0));
    }

    /// `own` is whether a folder of your choice is used.
    pub fn hit(&self, x: f32, y: f32, transfers: &Transfers, own: bool, area: Rect) -> Option<Press> {
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        let buttons = [(true, Press::Choose), (true, Press::OpenFolder), (own, Press::Usual)];
        if let Some((_, (_, press))) = buttons.iter().enumerate().find(|(at, (shown, _))| *shown && folder_button(area, *at).contains(x, y)) {
            return Some(*press);
        }
        if transfers.0.len() > transfers.running() && clear_button(area).contains(x, y) {
            return Some(Press::ClearEnded);
        }
        if !Self::list(area).contains(x, y) {
            return None;
        }
        let (at, one) = transfers.0.iter().enumerate().find(|(at, _)| self.row(area, *at).contains(x, y))?;
        let on_button = Self::button(self.row(area, at)).contains(x, y);
        match (&one.state, on_button) {
            (State::Running, true) => Some(Press::Stop(one.message_id)),
            (State::Failed(_), true) if !one.up => Some(Press::Again(one.message_id)),
            (State::Done, true) => Some(Press::ShowInFolder(one.message_id)),
            (State::Done, false) => Some(Press::Open(one.message_id)),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(&self, transfers: &Transfers, folder: &str, own: bool, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let target = &canvas.target;
        let column = column(area);
        engine.label("Downloads and uploads", Style::Strong, column.width)?.draw(target, column.x, area.y + 22.0, &ink);
        let place = close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 10.0, &muted);
        let count = if own { 3 } else { 2 };
        let room = column.width - 92.0 * count as f32 - 8.0;
        engine.label("New files are saved in", Style::Small, room)?.draw(target, column.x, area.y + 62.0, &muted);
        engine.label(folder, Style::Body, room)?.draw(target, column.x, area.y + 78.0, &ink);
        for (at, name) in ["Change…", "Open", "Usual"].into_iter().enumerate().take(count) {
            let place = folder_button(area, at);
            canvas.fill_rounded(place, 9.0, if at == 0 { theme.accent } else { theme.selected })?;
            let label = engine.label(name, Style::Small, place.width)?;
            let tone = canvas.brush(if at == 0 { theme.on_accent } else { theme.ink })?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 7.0, &tone);
        }
        if transfers.0.len() > transfers.running() {
            let place = clear_button(area);
            let label = engine.label("Clear finished", Style::Small, place.width)?;
            label.draw(target, place.x + place.width - label.width, place.y + 5.0, &accent);
        }
        let list = Self::list(area);
        if transfers.0.is_empty() {
            let text = "Files you download or send appear here, with the time they still need";
            let label = engine.label(text, Style::Body, list.width)?;
            label.draw(target, list.x + (list.width - label.width) / 2.0, list.y + 50.0, &muted);
        }
        canvas.clipped(list, || {
            for (at, one) in transfers.0.iter().enumerate() {
                let row = self.row(area, at);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                canvas.fill_rounded(row, 12.0, theme.panel)?;
                let symbol = match one.kind {
                    Kind::Photo => icon::PHOTO,
                    Kind::Video => icon::VIDEO,
                    Kind::Voice | Kind::Audio => icon::HEADPHONES,
                    _ => icon::FILE,
                };
                let tile = Rect { x: row.x + 12.0, y: row.y + 11.0, width: 40.0, height: 40.0 };
                canvas.fill_rounded(tile, 20.0, theme.field)?;
                let symbol = engine.label(symbol, Style::Icon, 30.0)?;
                symbol.draw(target, tile.x + (40.0 - symbol.width) / 2.0, tile.y + 12.0, &accent);
                let (left, room) = (row.x + 64.0, row.width - 122.0);
                let name = engine.label(&one.name, Style::Body, room * 0.62)?;
                name.draw(target, left, row.y + 6.0, &ink);
                let where_to = if one.up { "to" } else { "from" };
                let chat = engine.label(&format!("{where_to} {}", one.chat), Style::Small, (room - name.width - 10.0).max(1.0))?;
                chat.draw(target, left + name.width + 10.0, row.y + 10.0, &muted);
                let is_failed = matches!(one.state, State::Failed(_));
                let tone = if is_failed { canvas.brush(theme.recording)? } else { muted.clone() };
                engine.label(&one.detail(), Style::Small, room)?.draw(target, left, row.y + 28.0, &tone);
                if one.is_running() {
                    let bar = Rect { x: left, y: row.bottom() - 11.0, width: room, height: 5.0 };
                    canvas.fill_rounded(bar, 2.5, theme.field)?;
                    canvas.fill_rounded(Rect { width: (bar.width * one.part()).max(5.0), ..bar }, 2.5, theme.accent)?;
                }
                let button = match &one.state {
                    State::Running => Some(icon::CLOSE),
                    State::Failed(_) if one.up => None,
                    State::Failed(_) => Some(icon::TURN),
                    State::Done => Some(icon::FOLDER),
                };
                if let Some(symbol) = button {
                    let place = Self::button(row);
                    engine.label(symbol, Style::Icon, 30.0)?.draw(target, place.x + 13.0, place.y + 22.0, &muted);
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 560.0 };
    const MB: u64 = 1_000_000;

    fn some() -> Transfers {
        let start = Instant::now();
        let mut all = Transfers::default();
        for (id, up) in [(1, false), (2, false), (3, true), (4, false)] {
            assert!(all.moved(id, up, 0, 100 * MB, start));
            all.name(id, format!("File {id}.pdf"), "سارة".into(), Kind::File);
            assert!(!all.moved(id, up, 10 * MB, 100 * MB, start + Duration::from_secs(1)));
        }
        all.ended(1, None);
        all.ended(2, Some("This file is no longer available on WhatsApp.".into()));
        all
    }

    #[test]
    fn the_time_left_follows_from_the_speed() {
        let all = some();
        let one = all.of(4).unwrap();
        assert_eq!((one.part(), one.left()), (0.1, Some(Duration::from_secs(9))));
        assert!(one.detail().ends_with("9 s left") && one.brief() == "10%  ·  9 s left");
        assert_eq!((all.running(), all.of(1).unwrap().part()), (2, 1.0));
        assert_eq!(left_text(Duration::from_secs(100)), "2 min left");
        assert_eq!(left_text(Duration::from_secs(3_700)), "1 h 1 min left");
    }

    #[test]
    fn one_begun_again_does_not_run_backwards_forever() {
        let start = Instant::now();
        let mut all = Transfers::default();
        all.moved(1, false, 0, 100, start);
        all.moved(1, false, 90, 100, start + Duration::from_secs(1));
        all.moved(1, false, 0, 100, start + Duration::from_secs(2));
        assert_eq!((all.of(1).unwrap().done, all.of(1).unwrap().left()), (0, None));
        all.ended(1, Some("x".into()));
        assert!(all.moved(1, false, 5, 100, start + Duration::from_secs(3)), "tried once more, it counts as new");
        assert!(all.of(1).unwrap().is_running());
    }

    #[test]
    fn each_row_offers_what_fits_its_state() {
        let mut all = some();
        let page = TransfersPage::default();
        let press = |all: &Transfers, at: usize| {
            let place = TransfersPage::button(page.row(AREA, at));
            page.hit(place.x + 5.0, place.y + 5.0, all, false, AREA)
        };
        // The newest is first.
        let found: Vec<_> = (0..4).map(|at| press(&all, at)).collect();
        assert_eq!(found, [Some(Press::Stop(4)), Some(Press::Stop(3)), Some(Press::Again(2)), Some(Press::ShowInFolder(1))]);
        let usual = folder_button(AREA, 2);
        let on_usual = |own| page.hit(usual.x + 5.0, usual.y + 5.0, &all, own, AREA);
        assert_eq!((on_usual(false), on_usual(true)), (None, Some(Press::Usual)));
        all.clear_ended();
        assert_eq!(all.0.len(), 2);
    }

    /// Draws the page into the file named by `RUSTYWHATS_PICTURE`, to be looked at.
    #[test]
    #[ignore = "makes a picture for the eye"]
    fn picture_of_the_page() {
        let canvas = super::super::canvas::tests_surface(700, 560, 96.0);
        let engine = TextEngine::new(15.0).unwrap();
        let theme = Theme::from_system();
        let area = Rect { x: 0.0, ..AREA };
        unsafe { canvas.target.BeginDraw() };
        canvas.fill(area, theme.page).unwrap();
        TransfersPage::default().paint(&some(), "D:\\WhatsApp files", true, &canvas, &engine, &theme, area).unwrap();
        unsafe { canvas.target.EndDraw(None, None).unwrap() };
        canvas
            .with_pixels(|pixels, _| {
                std::fs::write(std::env::var("RUSTYWHATS_PICTURE").unwrap(), pixels).unwrap();
                Ok(())
            })
            .unwrap();
    }
}

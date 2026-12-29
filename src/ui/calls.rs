//! The call on the screen, and the list of earlier ones.

use std::rc::Rc;

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::{Images, Pixels};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::link::{Crowd, InCall, Phase, Pictures};
use crate::store::calls::{Call, Outcome};
use crate::store::people::Person;

/// The call going on now.
pub struct LiveCall {
    pub id: String,
    pub person: Person,
    pub incoming: bool,
    pub video: bool,
    pub phase: Phase,
    pub muted: bool,
    pub pictures: Pictures,
    /// What was last seen of them, and of you.
    pub theirs: Option<Rc<Pixels>>,
    pub mine: Option<Rc<Pixels>>,
    /// Who else is there, in a call of several.
    pub crowd: Crowd,
    /// Their pictures by address, and when each came.
    pub others: Vec<(String, Rc<Pixels>, i64)>,
}

impl LiveCall {
    pub fn is_ringing_here(&self) -> bool {
        self.incoming && self.phase == Phase::Ringing
    }

    /// Whether their picture fills the page.
    fn has_picture(&self) -> bool {
        (self.pictures.theirs && self.theirs.is_some() || !self.others.is_empty()) && !self.is_over()
    }

    pub fn is_of_several(&self) -> bool {
        self.person.jid.ends_with("@g.us") || !self.crowd.people.is_empty()
    }

    /// Who it is with, in a few words.
    pub fn name(&self) -> String {
        let people = &self.crowd.people;
        match &people[..] {
            _ if self.person.jid.ends_with("@g.us") => self.person.name(),
            [] => self.person.name(),
            [one] => one.name.clone(),
            [one, other] => format!("{} and {}", one.name, other.name),
            [one, rest @ ..] => format!("{} and {} others", one.name, rest.len()),
        }
    }

    fn is_running_crowd(&self) -> bool {
        self.is_of_several() && matches!(self.phase, Phase::Active { .. })
    }

    fn here(&self) -> impl Iterator<Item = &InCall> {
        self.crowd.people.iter().filter(|one| one.here)
    }

    pub fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Ended(_))
    }

    pub fn words(&self, now: i64) -> String {
        match &self.phase {
            Phase::Calling => "Calling…".into(),
            Phase::Ringing if self.incoming && self.is_of_several() => if self.video { "Group video call" } else { "Group call" }.into(),
            Phase::Ringing if self.incoming && self.video => "Video call".into(),
            Phase::Ringing if self.incoming => "Voice call".into(),
            Phase::Ringing => "Ringing…".into(),
            Phase::Connecting => "Connecting…".into(),
            Phase::Active { since } => {
                let time = clock::length((now - since).max(0) as u32);
                if self.is_of_several() {
                    return match self.here().count() {
                        0 => format!("{time}  ·  Waiting for the others"),
                        count => format!("{time}  ·  {} in the call", count + 1),
                    };
                }
                if self.pictures.asked { format!("{time}  ·  They would like to turn on video") } else { time }
            }
            Phase::Ended(words) => words.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Answer { video: bool },
    HangUp,
    Mute,
    Camera,
    /// Shows your screen, or stops that.
    Screen,
    Hand,
    /// Calls more people into it.
    More,
    /// Lets in whoever waits longest, or not.
    Admit(bool),
    /// The kinds of new calls, over the list.
    New,
    /// Turns the other side's picture.
    Turn,
    /// Leaves the page; the call goes on.
    Close,
    /// Calls someone from the list again.
    CallBack(usize),
    Person(usize),
}

const BUTTON: f32 = 64.0;
const ROW: f32 = 72.0;
const TOP: f32 = 76.0;

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 18.0, width: 40.0, height: 40.0 }
}

/// The buttons a call offers now, from left to right.
fn buttons(call: &LiveCall, area: Rect) -> Vec<(Rect, Press)> {
    let offers: &[Press] = match &call.phase {
        Phase::Ended(_) => &[],
        _ if call.is_ringing_here() && call.video => {
            &[Press::HangUp, Press::Answer { video: false }, Press::Answer { video: true }]
        }
        _ if call.is_ringing_here() => &[Press::HangUp, Press::Answer { video: false }],
        Phase::Active { .. } if call.is_of_several() => {
            &[Press::Mute, Press::Camera, Press::Screen, Press::Hand, Press::More, Press::HangUp]
        }
        Phase::Active { .. } if call.pictures.theirs => &[Press::Mute, Press::Camera, Press::Screen, Press::Turn, Press::HangUp],
        Phase::Active { .. } => &[Press::Mute, Press::Camera, Press::Screen, Press::HangUp],
        _ => &[Press::HangUp],
    };
    let step = BUTTON + if offers.len() > 2 { 44.0 } else { 56.0 };
    // Closer together, and smaller, where the window is narrow.
    let step = step.min((area.width - 16.0) / offers.len().max(1) as f32);
    let side = BUTTON.min(step - 10.0);
    let width = offers.len() as f32 * step - (step - side);
    let left = area.x + (area.width - width) / 2.0;
    // Below a picture, or in the middle under the face.
    let y = if call.has_picture() || call.is_running_crowd() { area.bottom() - BUTTON - 36.0 } else { area.y + area.height * 0.5 + 90.0 };
    let place = |at: usize| Rect { x: left + at as f32 * step, y: y + BUTTON - side, width: side, height: side };
    offers.iter().enumerate().map(|(at, press)| (place(at), *press)).collect()
}

pub fn hit_call(call: &LiveCall, x: f32, y: f32, area: Rect) -> Option<Press> {
    if close(area).contains(x, y) {
        return Some(Press::Close);
    }
    if !call.crowd.waiting.is_empty() && call.is_running_crowd() {
        let bar = waiting_bar(area);
        if let Some(let_in) = [true, false].into_iter().find(|let_in| waiting_button(bar, *let_in).contains(x, y)) {
            return Some(Press::Admit(let_in));
        }
    }
    buttons(call, area).into_iter().find(|(place, _)| place.contains(x, y)).map(|(_, press)| press)
}

/// Who would like to come in, over everything else.
fn waiting_bar(area: Rect) -> Rect {
    let width = (area.width - 32.0).min(460.0);
    Rect { x: area.x + (area.width - width) / 2.0, y: area.y + 70.0, width, height: 48.0 }
}

fn waiting_button(bar: Rect, let_in: bool) -> Rect {
    Rect { x: bar.x + bar.width - if let_in { 164.0 } else { 80.0 }, y: bar.y + 8.0, width: if let_in { 78.0 } else { 72.0 }, height: 32.0 }
}

/// Places for so many people, as large as they can be.
fn tiles(room: Rect, count: usize) -> Vec<Rect> {
    const GAP: f32 = 8.0;
    let shape = |columns: usize| {
        let rows = count.div_ceil(columns);
        let width = ((room.width - GAP * (columns - 1) as f32) / columns as f32).max(1.0);
        let height = ((room.height - GAP * (rows - 1) as f32) / rows as f32).max(1.0);
        (width, height, rows)
    };
    let size = |columns: &usize| {
        let (width, height, _) = shape(*columns);
        (width.min(height * 1.4) * 10.0) as i32
    };
    let Some(columns) = (1..=count).max_by_key(size) else { return Vec::new() };
    let (width, height, rows) = shape(columns);
    (0..count)
        .map(|at| {
            let (row, column) = (at / columns, at % columns);
            // The last row may be shorter; it stands in the middle.
            let in_row = if row + 1 == rows { count - row * columns } else { columns };
            let left = room.x + (room.width - in_row as f32 * (width + GAP) + GAP) / 2.0;
            Rect { x: left + column as f32 * (width + GAP), y: room.y + row as f32 * (height + GAP), width, height }
        })
        .collect()
}

/// Everyone in a call of several, with their pictures where they show any.
fn paint_crowd(call: &LiveCall, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, room: Rect) -> Result<()> {
    let picture = |one: &InCall| call.others.iter().find(|(who, ..)| *who == one.address).map(|(_, picture, _)| picture);
    let mut people: Vec<&InCall> = call.here().take(16).collect();
    let mut places = Vec::new();
    // A screen gets most of the room.
    if let Some(at) = people.iter().position(|one| one.screen && picture(one).is_some()) {
        let one = people.remove(at);
        people.insert(0, one);
        people.truncate(5);
        let side = if people.len() > 1 { 150.0_f32.min(room.width * 0.25) } else { 0.0 };
        places.push(Rect { width: room.width - side, ..room });
        places.extend(tiles(Rect { x: room.x + room.width - side + 8.0, width: (side - 8.0).max(1.0), ..room }, people.len() - 1));
    } else {
        places.extend(tiles(room, people.len()));
    }
    let dark = call.has_picture();
    let (ground, light) = if dark { (0x1A2230, 0xE8ECF2) } else { (theme.panel, theme.ink) };
    for (one, place) in people.into_iter().zip(places) {
        canvas.fill_rounded(place, 14.0, ground)?;
        match picture(one) {
            Some(picture) => canvas.picture(place.fit(picture.width, picture.height), 12.0, picture)?,
            None => {
                let side = (place.height * 0.5).min(place.width * 0.5).clamp(24.0, 110.0);
                let face = Rect { x: place.x + (place.width - side) / 2.0, y: place.y + (place.height - side) / 2.0 - 8.0, width: side, height: side };
                avatar::paint(canvas, engine, images, &one.jid, &one.name, face)?;
            }
        }
        let marks = format!("{}{}", if one.hand { "✋ " } else { "" }, if one.screen { "🖥 " } else { "" });
        let name = engine.label(&format!("{marks}{}", one.name), Style::Small, (place.width - 28.0).max(20.0))?;
        let under = Rect { x: place.x + 6.0, y: place.bottom() - 28.0, width: name.width + 16.0, height: 22.0 };
        if picture(one).is_some() {
            canvas.fill_rounded(under, 8.0, 0x0B0F15)?;
        }
        name.draw(&canvas.target, under.x + 8.0, under.y + 3.0, &canvas.brush(light)?);
    }
    Ok(())
}

pub fn paint_call(call: &LiveCall, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
    let name = call.name();
    let target = &canvas.target;
    if call.is_running_crowd() && call.here().next().is_some() {
        let dark = call.has_picture();
        canvas.fill(area, if dark { 0x0B0F15 } else { theme.page })?;
        let (light, soft) = if dark { (0xE8ECF2, 0x9AA8BA) } else { (theme.ink, theme.muted) };
        let (light, soft) = (canvas.brush(light)?, canvas.brush(soft)?);
        engine.label(&name, Style::Strong, area.width - 120.0)?.draw(target, area.x + 24.0, area.y + 14.0, &light);
        let words = engine.label(&call.words(clock::now()), Style::Small, area.width - 120.0)?;
        words.draw(target, area.x + 24.0, area.y + 39.0, &soft);
        let room = Rect { x: area.x + 16.0, y: area.y + 72.0, width: area.width - 32.0, height: (area.height - 72.0 - BUTTON - 52.0).max(1.0) };
        paint_crowd(call, canvas, engine, images, theme, room)?;
    } else if let Some(theirs) = call.theirs.as_ref().filter(|_| call.has_picture()) {
        canvas.fill(area, 0x0B0F15)?;
        let room = Rect { y: area.y + 72.0, height: (area.height - 72.0 - BUTTON - 52.0).max(1.0), ..area };
        canvas.picture(room.fit(theirs.width, theirs.height), 14.0, theirs)?;
        let (light, soft) = (canvas.brush(0xE8ECF2)?, canvas.brush(0x9AA8BA)?);
        engine.label(&name, Style::Strong, area.width - 120.0)?.draw(target, area.x + 24.0, area.y + 14.0, &light);
        let words = engine.label(&call.words(clock::now()), Style::Small, area.width - 120.0)?;
        words.draw(target, area.x + 24.0, area.y + 39.0, &soft);
    } else {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let center = area.x + area.width / 2.0;
        let face = Rect { x: center - 70.0, y: area.y + area.height * 0.5 - 170.0, width: 140.0, height: 140.0 };
        if matches!(call.phase, Phase::Active { .. }) {
            let ring = Rect { x: face.x - 5.0, y: face.y - 5.0, width: 150.0, height: 150.0 };
            canvas.fill_rounded(ring, 38.0, theme.accent)?;
        }
        avatar::paint(canvas, engine, images, &call.person.jid, &name, face)?;
        let title = engine.label(&name, Style::Strong, area.width - 60.0)?;
        title.draw(target, center - title.width / 2.0, face.bottom() + 20.0, &ink);
        let words = engine.label(&call.words(clock::now()), Style::Body, area.width - 60.0)?;
        words.draw(target, center - words.width / 2.0, face.bottom() + 48.0, &muted);
    }
    if let Some(mine) = call.mine.as_ref().filter(|_| call.pictures.mine && !call.is_over()) {
        // Above the buttons, so it never covers one.
        let y = area.bottom() - BUTTON - 60.0 - 120.0;
        let corner = Rect { x: area.x + area.width - 192.0, y, width: 176.0, height: 120.0 };
        let place = corner.fit(mine.width, mine.height);
        let edge = Rect { x: place.x - 2.0, y: place.y - 2.0, width: place.width + 4.0, height: place.height + 4.0 };
        canvas.fill_rounded(edge, 14.0, theme.line)?;
        canvas.picture(place, 12.0, mine)?;
    }
    let dark = call.has_picture();
    let under = canvas.brush(if dark { 0x9AA8BA } else { theme.muted })?;
    let quiet = if dark { (0x253142, 0xE8ECF2) } else { (theme.selected, theme.ink) };
    for (place, press) in buttons(call, area) {
        let on = (theme.accent, theme.on_accent);
        let (symbol, (ground, tone), name) = match press {
            Press::Answer { video: true } => (icon::VIDEO, (0x3C8C5A, 0xFFFFFF), "With camera"),
            Press::Answer { .. } if call.video => (icon::PHONE, (0x3C8C5A, 0xFFFFFF), "Voice only"),
            Press::Answer { .. } => (icon::PHONE, (0x3C8C5A, 0xFFFFFF), "Answer"),
            Press::Mute if call.muted => (icon::MUTED, on, "Muted"),
            Press::Mute => (icon::MICROPHONE, quiet, "Mute"),
            Press::Screen if call.pictures.screen => (icon::SCREEN, on, "Stop sharing"),
            Press::Screen => (icon::SCREEN, quiet, "Share screen"),
            Press::Hand => ("✋", if call.crowd.hand { on } else { quiet }, if call.crowd.hand { "Hand is up" } else { "Raise hand" }),
            Press::More => (icon::ADD, quiet, "Add people"),
            Press::Camera if call.pictures.mine && !call.pictures.screen => (icon::VIDEO, on, "Camera is on"),
            Press::Camera if call.pictures.asked => (icon::VIDEO, (0x3C8C5A, 0xFFFFFF), "Turn on video"),
            Press::Camera => (icon::VIDEO, quiet, "Camera"),
            Press::Turn => (icon::TURN, quiet, "Turn picture"),
            _ if call.is_ringing_here() => (icon::HANG_UP, (0xB83A32, 0xFFFFFF), "Decline"),
            _ => (icon::HANG_UP, (0xB83A32, 0xFFFFFF), "Hang up"),
        };
        canvas.fill_rounded(place, 20.0, ground)?;
        let is_hand = press == Press::Hand;
        let symbol = engine.label(symbol, if is_hand { Style::Body } else { Style::Icon }, 40.0)?;
        symbol.draw(target, place.x + (place.width - symbol.width) / 2.0, place.y + place.height / 2.0 - 10.0, &canvas.brush(tone)?);
        let name = engine.label(name, Style::Small, place.width + 42.0)?;
        if name.width > place.width + 40.0 && area.width < 480.0 {
            continue;
        }
        name.draw(target, place.x + (place.width - name.width) / 2.0, place.bottom() + 8.0, &under);
    }
    if let Some((_, who)) = call.crowd.waiting.first().filter(|_| call.is_running_crowd()) {
        let bar = waiting_bar(area);
        canvas.fill_rounded(bar, 12.0, theme.field)?;
        let text = engine.label(&format!("{who} would like to come in"), Style::Body, bar.width - 184.0)?;
        text.draw(target, bar.x + 14.0, bar.y + 13.0, &canvas.brush(theme.ink)?);
        for (let_in, words) in [(true, "Let in"), (false, "No")] {
            let place = waiting_button(bar, let_in);
            canvas.fill_rounded(place, 9.0, if let_in { theme.accent } else { theme.selected })?;
            let label = engine.label(words, Style::Small, place.width)?;
            let tone = canvas.brush(if let_in { theme.on_accent } else { theme.ink })?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 7.0, &tone);
        }
    }
    let place = close(area);
    let tone = canvas.brush(if dark { 0xE8ECF2 } else { theme.muted })?;
    engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 10.0, &tone);
    Ok(())
}

#[derive(Default)]
pub struct CallsPage {
    pub calls: Vec<Call>,
    scroll: f32,
}

impl CallsPage {
    fn list(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 500.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y + TOP, width, height: (area.height - TOP).max(0.0) }
    }

    fn row(&self, area: Rect, index: usize) -> Rect {
        let list = Self::list(area);
        Rect { y: list.y + index as f32 * ROW - self.scroll, height: ROW - 8.0, ..list }
    }

    fn new_button(area: Rect) -> Rect {
        let list = Self::list(area);
        Rect { x: (list.x + list.width - 120.0).min(close(area).x - 128.0), y: area.y + 22.0, width: 120.0, height: 32.0 }
    }

    fn again(row: Rect) -> Rect {
        Rect { x: row.x + row.width - 54.0, y: row.y + 11.0, width: 42.0, height: 42.0 }
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let height = self.calls.len() as f32 * ROW + 20.0;
        self.scroll = (self.scroll + delta).clamp(0.0, (height - Self::list(area).height).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if Self::new_button(area).contains(x, y) {
            return Some(Press::New);
        }
        if !Self::list(area).contains(x, y) {
            return None;
        }
        let index = (0..self.calls.len()).find(|index| self.row(area, *index).contains(x, y))?;
        let again = Self::again(self.row(area, index)).contains(x, y);
        Some(if again { Press::CallBack(index) } else { Press::Person(index) })
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let missed = canvas.brush(theme.recording)?;
        let target = &canvas.target;
        let list = Self::list(area);
        engine.label("Calls", Style::Strong, 300.0)?.draw(target, list.x, area.y + 28.0, &ink);
        let place = close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 10.0, &muted);
        let new = Self::new_button(area);
        canvas.fill_rounded(new, 9.0, theme.accent)?;
        let label = engine.label("New call…", Style::Small, new.width)?;
        label.draw(target, new.x + (new.width - label.width) / 2.0, new.y + 7.0, &canvas.brush(theme.on_accent)?);
        if self.calls.is_empty() {
            let label = engine.label("No calls yet. Open a chat and press the phone to call.", Style::Body, list.width)?;
            label.draw(target, list.x + (list.width - label.width) / 2.0, list.y + 50.0, &muted);
            return Ok(());
        }
        let today = clock::local(clock::now());
        canvas.clipped(list, || {
            for (index, call) in self.calls.iter().enumerate() {
                let row = self.row(area, index);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                canvas.fill_rounded(row, 14.0, theme.panel)?;
                let name = call.person.name();
                let face = Rect { x: row.x + 12.0, y: row.y + 10.0, width: 44.0, height: 44.0 };
                avatar::paint(canvas, engine, images, &call.person.jid, &name, face)?;
                engine.label(&name, Style::Strong, row.width - 220.0)?.draw(target, row.x + 70.0, row.y + 10.0, &ink);
                let (words, tone) = describe(call);
                let tone = if tone { &missed } else { &muted };
                engine.label(&words, Style::Small, row.width - 150.0)?.draw(target, row.x + 70.0, row.y + 36.0, tone);
                let when = clock::local(call.time);
                let when = if when.same_day(today) { when.time() } else { format!("{}, {}", when.brief(today), when.time()) };
                let when = engine.label(&when, Style::Small, 130.0)?;
                when.draw(target, row.x + row.width - when.width - 68.0, row.y + 12.0, &muted);
                let again = Self::again(row);
                canvas.fill_rounded(again, 12.0, theme.selected)?;
                engine.label(icon::PHONE, Style::Icon, 30.0)?.draw(target, again.x + 12.0, again.y + 12.0, &accent);
            }
            Ok(())
        })
    }
}

/// What happened, and whether it should stand out.
fn describe(call: &Call) -> (String, bool) {
    let kind = if call.video { "video call" } else { "call" };
    let text = match (call.outcome, call.incoming) {
        (Outcome::Answered, true) => format!("Incoming {kind}  ·  {}", clock::length(call.seconds.max(0) as u32)),
        (Outcome::Answered, false) => format!("Outgoing {kind}  ·  {}", clock::length(call.seconds.max(0) as u32)),
        (Outcome::Declined, _) => format!("Declined {kind}"),
        (Outcome::Elsewhere, _) => format!("Incoming {kind}  ·  on another device"),
        (Outcome::NoAnswer, _) => format!("Outgoing {kind}  ·  no answer"),
        (Outcome::Missed, _) => return (format!("Missed {kind}"), true),
    };
    (text, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 408.0, y: 0.0, width: 640.0, height: 500.0 };

    fn offers(incoming: bool, video: bool, phase: Phase, has_picture: bool) -> Vec<Press> {
        let picture = || Some(Rc::new(Pixels { id: 1, width: 4, height: 3, data: vec![0; 48] }));
        let call = LiveCall {
            id: "1".into(),
            person: Person::default(),
            incoming,
            video,
            phase,
            muted: false,
            pictures: Pictures { theirs: has_picture, ..Default::default() },
            theirs: if has_picture { picture() } else { None },
            mine: None,
            crowd: Crowd::default(),
            others: Vec::new(),
        };
        let mut found = Vec::new();
        for area in [AREA, Rect { width: 390.0, height: 400.0, ..AREA }] {
            found = buttons(&call, area);
            for (place, press) in &found {
                assert!(place.bottom() + 28.0 < area.bottom() + 40.0, "fits in a small window");
                assert!(place.x > area.x && place.x + place.width < area.x + area.width);
                assert_eq!(hit_call(&call, place.x + 5.0, place.y + 5.0, area), Some(*press));
            }
        }
        found.into_iter().map(|(_, press)| press).collect()
    }

    fn crowd(count: usize) -> LiveCall {
        let one = |at: usize| InCall {
            address: format!("{at}@lid"),
            jid: format!("{at}@lid"),
            name: ["سارة", "Omar", "Maya", "ليلى", "Sam"][at % 5].into(),
            here: true,
            hand: at == 1,
            screen: at == 2,
        };
        LiveCall {
            id: "1".into(),
            person: Person { jid: "1@g.us".into(), saved_name: "Weekend Hikers".into(), ..Default::default() },
            incoming: false,
            video: true,
            phase: Phase::Active { since: clock::now() - 75 },
            muted: false,
            pictures: Pictures::default(),
            theirs: None,
            mine: None,
            crowd: Crowd { people: (0..count).map(one).collect(), waiting: vec![("9@lid".into(), "Priya".into())], hand: true },
            others: Vec::new(),
        }
    }

    #[test]
    fn a_call_of_several_offers_more_and_lets_people_in() {
        let call = crowd(3);
        for area in [AREA, Rect { width: 390.0, ..AREA }] {
            let found = buttons(&call, area);
            assert_eq!(found.len(), 6);
            for pair in found.windows(2) {
                assert!(pair[0].0.x + pair[0].0.width < pair[1].0.x, "they do not touch");
            }
            for let_in in [true, false] {
                let place = waiting_button(waiting_bar(area), let_in);
                assert_eq!(hit_call(&call, place.x + 4.0, place.y + 4.0, area), Some(Press::Admit(let_in)));
            }
        }
        assert!(call.words(clock::now()).ends_with("4 in the call"), "you are counted");
    }

    #[test]
    fn everyone_has_a_place_inside_the_room() {
        let room = Rect { x: 10.0, y: 20.0, width: 600.0, height: 340.0 };
        for count in 0..=16 {
            let places = tiles(room, count);
            assert_eq!(places.len(), count);
            for (at, one) in places.iter().enumerate() {
                assert!(one.x >= room.x - 0.1 && one.x + one.width <= room.x + room.width + 0.1 && one.bottom() <= room.bottom() + 0.1);
                assert!(places[at + 1..].iter().all(|other| other.x >= one.x + one.width || other.y >= one.bottom()));
            }
        }
    }

    /// Draws calls into the file named by `RUSTYWHATS_PICTURE`, to be looked at.
    #[test]
    #[ignore = "makes a picture for the eye"]
    fn picture_of_calls_of_several() {
        let canvas = super::super::canvas::tests_surface(1400, 600, 96.0);
        let engine = TextEngine::new(15.0).unwrap();
        let theme = Theme::from_system();
        let mut shown = crowd(5);
        for (at, color) in [(0, [120, 90, 60, 255]), (2, [230, 225, 220, 255])] {
            let picture = Pixels { id: 100 + at, width: 320, height: 180, data: color.repeat(320 * 180) };
            shown.others.push((format!("{at}@lid"), Rc::new(picture), clock::now()));
        }
        unsafe { canvas.target.BeginDraw() };
        for (call, x) in [(crowd(5), 0.0), (shown, 705.0)] {
            let area = Rect { x, y: 0.0, width: 695.0, height: 600.0 };
            paint_call(&call, &canvas, &engine, &Images::default(), &theme, area).unwrap();
        }
        unsafe { canvas.target.EndDraw(None, None).unwrap() };
        canvas
            .with_pixels(|pixels, _| {
                std::fs::write(std::env::var("RUSTYWHATS_PICTURE").unwrap(), pixels).unwrap();
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn a_call_offers_only_what_makes_sense_now() {
        let voice = Press::Answer { video: false };
        let running = [Press::Mute, Press::Camera, Press::Screen, Press::HangUp];
        assert_eq!(offers(true, false, Phase::Ringing, false), [Press::HangUp, voice]);
        assert_eq!(offers(true, true, Phase::Ringing, false), [Press::HangUp, voice, Press::Answer { video: true }]);
        assert_eq!(offers(false, true, Phase::Ringing, false), [Press::HangUp]);
        assert_eq!(offers(false, false, Phase::Calling, false), [Press::HangUp]);
        assert_eq!(offers(true, false, Phase::Active { since: 0 }, false), running);
        let seen = [Press::Mute, Press::Camera, Press::Screen, Press::Turn, Press::HangUp];
        assert_eq!(offers(true, true, Phase::Active { since: 0 }, true), seen, "only a picture can be turned");
        assert!(offers(true, true, Phase::Ended("Call ended".into()), true).is_empty());
    }
}

//! The call on the screen, and the list of earlier ones.

use std::rc::Rc;

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::{Images, Pixels};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::link::{Phase, Pictures};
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
}

impl LiveCall {
    pub fn is_ringing_here(&self) -> bool {
        self.incoming && self.phase == Phase::Ringing
    }

    /// Whether their picture fills the page.
    fn has_picture(&self) -> bool {
        self.pictures.theirs && self.theirs.is_some() && !self.is_over()
    }

    pub fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Ended(_))
    }

    pub fn words(&self, now: i64) -> String {
        match &self.phase {
            Phase::Calling => "Calling…".into(),
            Phase::Ringing if self.incoming && self.video => "Video call".into(),
            Phase::Ringing if self.incoming => "Voice call".into(),
            Phase::Ringing => "Ringing…".into(),
            Phase::Connecting => "Connecting…".into(),
            Phase::Active { since } => {
                let time = clock::length((now - since).max(0) as u32);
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
        Phase::Active { .. } if call.pictures.theirs => &[Press::Mute, Press::Camera, Press::Turn, Press::HangUp],
        Phase::Active { .. } => &[Press::Mute, Press::Camera, Press::HangUp],
        _ => &[Press::HangUp],
    };
    let step = BUTTON + if offers.len() > 2 { 44.0 } else { 56.0 };
    let width = offers.len() as f32 * step - (step - BUTTON);
    let left = area.x + (area.width - width) / 2.0;
    // Below a picture, or in the middle under the face.
    let y = if call.has_picture() { area.bottom() - BUTTON - 36.0 } else { area.y + area.height * 0.5 + 90.0 };
    let place = |at: usize| Rect { x: left + at as f32 * step, y, width: BUTTON, height: BUTTON };
    offers.iter().enumerate().map(|(at, press)| (place(at), *press)).collect()
}

pub fn hit_call(call: &LiveCall, x: f32, y: f32, area: Rect) -> Option<Press> {
    if close(area).contains(x, y) {
        return Some(Press::Close);
    }
    buttons(call, area).into_iter().find(|(place, _)| place.contains(x, y)).map(|(_, press)| press)
}

pub fn paint_call(call: &LiveCall, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
    let name = call.person.name();
    let target = &canvas.target;
    if let Some(theirs) = call.theirs.as_ref().filter(|_| call.has_picture()) {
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
            Press::Camera if call.pictures.mine => (icon::VIDEO, on, "Camera is on"),
            Press::Camera if call.pictures.asked => (icon::VIDEO, (0x3C8C5A, 0xFFFFFF), "Turn on video"),
            Press::Camera => (icon::VIDEO, quiet, "Camera"),
            Press::Turn => (icon::TURN, quiet, "Turn picture"),
            _ if call.is_ringing_here() => (icon::HANG_UP, (0xB83A32, 0xFFFFFF), "Decline"),
            _ => (icon::HANG_UP, (0xB83A32, 0xFFFFFF), "Hang up"),
        };
        canvas.fill_rounded(place, 20.0, ground)?;
        let symbol = engine.label(symbol, Style::Icon, 40.0)?;
        symbol.draw(target, place.x + (BUTTON - symbol.width) / 2.0, place.y + 22.0, &canvas.brush(tone)?);
        let name = engine.label(name, Style::Small, BUTTON + 42.0)?;
        name.draw(target, place.x + (BUTTON - name.width) / 2.0, place.bottom() + 8.0, &under);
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

    #[test]
    fn a_call_offers_only_what_makes_sense_now() {
        let voice = Press::Answer { video: false };
        let running = [Press::Mute, Press::Camera, Press::HangUp];
        assert_eq!(offers(true, false, Phase::Ringing, false), [Press::HangUp, voice]);
        assert_eq!(offers(true, true, Phase::Ringing, false), [Press::HangUp, voice, Press::Answer { video: true }]);
        assert_eq!(offers(false, true, Phase::Ringing, false), [Press::HangUp]);
        assert_eq!(offers(false, false, Phase::Calling, false), [Press::HangUp]);
        assert_eq!(offers(true, false, Phase::Active { since: 0 }, false), running);
        let seen = [Press::Mute, Press::Camera, Press::Turn, Press::HangUp];
        assert_eq!(offers(true, true, Phase::Active { since: 0 }, true), seen, "only a picture can be turned");
        assert!(offers(true, true, Phase::Ended("Call ended".into()), true).is_empty());
    }
}

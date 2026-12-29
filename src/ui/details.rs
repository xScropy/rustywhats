//! The column beside a chat: who it is with, what was shared, and what can be
//! done about it.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Chat;
use crate::store::details::Details;
use crate::store::people::Person;
use crate::store::shelves::Shelf;

pub const WIDTH: f32 = 290.0;
const FACE: f32 = 76.0;
const HEAD: f32 = 236.0;
const VALUE: f32 = 58.0;
const ROW: f32 = 42.0;
const MEMBER: f32 = 52.0;
const GAP: f32 = 8.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Write,
    Mute,
    Search,
    /// The whole page about the person or group.
    Profile,
    Copy(String),
    Shelf(Shelf),
    Groups,
    /// Writes what to remember about them.
    Note,
    Block,
    Leave,
    Member(String),
}

/// What the column is drawn from.
pub struct Shown<'a> {
    pub chat: &'a Chat,
    pub muted: bool,
    /// The line under the name, and whether it is about right now.
    pub below: (String, bool),
    pub members: &'a [Person],
    /// Missing until it is read.
    pub details: Option<&'a Details>,
}

enum Item<'a> {
    Head,
    Gap,
    /// Something to know, with its name below. A click copies it.
    Value(String, &'static str),
    Note(String),
    Line { icon: &'static str, text: String, press: Press, danger: bool },
    Member(&'a Person),
}

impl Item<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Head => HEAD,
            Self::Gap => GAP,
            Self::Value(..) | Self::Note(_) => VALUE,
            Self::Line { .. } => ROW,
            Self::Member(_) => MEMBER,
        }
    }
}

fn counted(count: u32, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn button(head: Rect, at: usize) -> Rect {
    let width = (head.width - 32.0 - 16.0) / 3.0;
    Rect { x: head.x + 16.0 + at as f32 * (width + 8.0), y: head.y + 166.0, width, height: 54.0 }
}

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 44.0, y: area.y + 10.0, width: 36.0, height: 36.0 }
}

impl<'a> Shown<'a> {
    fn items(&self) -> Vec<Item<'a>> {
        let mut items = vec![Item::Head, Item::Gap];
        let line = |icon, text: String, press| Item::Line { icon, text, press, danger: false };
        if let Some(details) = self.details {
            let person = &details.person;
            let before = items.len();
            if !self.chat.is_group {
                items.extend(person.number().map(|number| Item::Value(number, "Mobile")));
                if !person.username.is_empty() {
                    items.push(Item::Value(format!("@{}", person.username), "Username"));
                }
                if !person.about.is_empty() {
                    items.push(Item::Value(person.about.replace('\n', " "), "About"));
                }
            }
            if !details.note.is_empty() {
                items.push(Item::Note(details.note.clone()));
            }
            if items.len() > before {
                items.push(Item::Gap);
            }
            let before = items.len();
            let shelves = [
                (details.photos, icon::PHOTO, "photo", "photos", Press::Shelf(Shelf::Pictures)),
                (details.videos, icon::VIDEO, "video", "videos", Press::Shelf(Shelf::Pictures)),
                (details.files, icon::FILE, "file", "files", Press::Shelf(Shelf::Files)),
                (details.sounds, icon::HEADPHONES, "audio file", "audio files", Press::Shelf(Shelf::Voice)),
                (details.links, icon::LINK, "shared link", "shared links", Press::Shelf(Shelf::Links)),
                (details.voice, icon::MICROPHONE, "voice message", "voice messages", Press::Shelf(Shelf::Voice)),
                (details.stickers, icon::EMOJI, "sticker", "stickers", Press::Shelf(Shelf::Stickers)),
                (details.starred, icon::STAR, "starred message", "starred messages", Press::Shelf(Shelf::Starred)),
                (details.groups.len() as u32, icon::PEOPLE, "group in common", "groups in common", Press::Groups),
            ];
            for (count, icon, one, many, press) in shelves {
                if count > 0 {
                    items.push(line(icon, counted(count, one, many), press));
                }
            }
            if items.len() > before {
                items.push(Item::Gap);
            }
        }
        if self.chat.is_group {
            items.push(line(icon::ADMIN, "Manage group".into(), Press::Profile));
            items.push(Item::Line { icon: icon::EXIT, text: "Leave group".into(), press: Press::Leave, danger: true });
            if !self.members.is_empty() {
                items.push(Item::Gap);
                items.extend(self.members.iter().map(Item::Member));
            }
        } else {
            items.push(line(icon::EDIT, "Edit contact".into(), Press::Profile));
            items.push(line(icon::LETTERS, "Write a note, only for you".into(), Press::Note));
            let text = if self.chat.blocked { "Unblock user" } else { "Block user" };
            items.push(Item::Line { icon: icon::BLOCK, text: text.into(), press: Press::Block, danger: !self.chat.blocked });
        }
        items
    }

    /// The nearest scroll that shows no emptiness below the last line.
    pub fn limit(&self, scroll: f32, area: Rect) -> f32 {
        let height: f32 = self.items().iter().map(Item::height).sum();
        scroll.clamp(0.0, (height + 12.0 - area.height).max(0.0))
    }

    fn places(&self, scroll: f32, area: Rect) -> impl Iterator<Item = (Item<'a>, Rect)> {
        let mut y = area.y - scroll;
        self.items().into_iter().map(move |item| {
            let place = Rect { y, height: item.height(), ..area };
            y += place.height;
            (item, place)
        })
    }

    pub fn hit(&self, x: f32, y: f32, scroll: f32, area: Rect) -> Option<Press> {
        if !area.contains(x, y) {
            return None;
        }
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        let (item, place) = self.places(scroll, area).find(|(_, place)| place.contains(x, y))?;
        match item {
            Item::Head => {
                let presses = [Press::Write, Press::Mute, Press::Search];
                match presses.into_iter().enumerate().find(|(at, _)| button(place, *at).contains(x, y)) {
                    Some((_, press)) => Some(press),
                    None => (y < place.y + 160.0).then_some(Press::Profile),
                }
            }
            Item::Gap => None,
            Item::Value(value, _) => Some(Press::Copy(value)),
            Item::Note(_) => Some(Press::Note),
            Item::Line { press, .. } => Some(press),
            Item::Member(person) => Some(Press::Member(person.jid.clone())),
        }
    }

    pub fn paint(&self, scroll: f32, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        canvas.fill(area, theme.panel)?;
        canvas.clipped(area, || {
            for (item, place) in self.places(scroll, area) {
                if place.bottom() < area.y || place.y > area.bottom() {
                    continue;
                }
                match item {
                    Item::Head => self.paint_head(canvas, engine, images, theme, place)?,
                    Item::Gap => canvas.fill(place, theme.rail)?,
                    Item::Value(value, name) => {
                        let value = engine.label(&value, Style::Body, place.width - 44.0)?;
                        value.draw(target, place.x + 22.0, place.y + 10.0, &ink);
                        engine.label(name, Style::Small, 200.0)?.draw(target, place.x + 22.0, place.y + 32.0, &muted);
                    }
                    Item::Note(note) => {
                        let note = engine.label(&note, Style::Body, place.width - 44.0)?;
                        note.draw(target, place.x + 22.0, place.y + 10.0, &canvas.brush(theme.accent)?);
                        engine.label("Your note, only here", Style::Small, 200.0)?.draw(target, place.x + 22.0, place.y + 32.0, &muted);
                    }
                    Item::Line { icon, text, danger, .. } => {
                        let red = canvas.brush(theme.recording)?;
                        let symbol = engine.label(icon, Style::Icon, 30.0)?;
                        symbol.draw(target, place.x + 24.0, place.y + 12.0, if danger { &red } else { &muted });
                        let text = engine.label(&text, Style::Body, place.width - 90.0)?;
                        text.draw(target, place.x + 70.0, place.y + 10.0, if danger { &red } else { &ink });
                    }
                    Item::Member(person) => {
                        let name = person.name();
                        let face = Rect { x: place.x + 18.0, y: place.y + 7.0, width: 38.0, height: 38.0 };
                        avatar::paint(canvas, engine, images, &person.jid, &name, face)?;
                        engine.label(&name, Style::Body, place.width - 90.0)?.draw(target, place.x + 70.0, place.y + 15.0, &ink);
                    }
                }
            }
            Ok(())
        })?;
        canvas.fill(Rect { width: 1.0, ..area }, theme.line)?;
        let place = close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 10.0, place.y + 9.0, &ink);
        Ok(())
    }

    fn paint_head(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, head: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        canvas.fill(head, theme.field)?;
        let middle = head.x + head.width / 2.0;
        let face = Rect { x: middle - FACE / 2.0, y: head.y + 24.0, width: FACE, height: FACE };
        avatar::paint(canvas, engine, images, &self.chat.jid, &self.chat.name, face)?;
        let name = engine.label(&self.chat.name, Style::Strong, head.width - 32.0)?;
        name.draw(target, middle - name.width / 2.0, head.y + 110.0, &ink);
        let (below, live) = &self.below;
        let below = match (self.chat.is_group, self.members.len()) {
            (true, 0) => "Group".to_owned(),
            // The list leaves you out.
            (true, others) => format!("{} members", others + 1),
            _ => below.clone(),
        };
        let below = engine.label(&below, Style::Small, head.width - 32.0)?;
        let tone = if *live && !self.chat.is_group { canvas.brush(theme.accent)? } else { muted };
        below.draw(target, middle - below.width / 2.0, head.y + 134.0, &tone);
        let mute = if self.muted { (icon::BELL, "Unmute") } else { (icon::QUIET, "Mute") };
        for (at, (symbol, text)) in [(icon::CHATS, "Message"), mute, (icon::SEARCH, "Search")].into_iter().enumerate() {
            let place = button(head, at);
            canvas.fill_rounded(place, 8.0, theme.panel)?;
            let symbol = engine.label(symbol, Style::Icon, 30.0)?;
            symbol.draw(target, place.x + (place.width - symbol.width) / 2.0, place.y + 8.0, &ink);
            let text = engine.label(text, Style::Small, place.width)?;
            text.draw(target, place.x + (place.width - text.width) / 2.0, place.y + 31.0, &ink);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 700.0, y: 0.0, width: WIDTH, height: 420.0 };

    /// Everything a click can do, from top to bottom.
    fn presses(shown: &Shown) -> Vec<Press> {
        let mut found = Vec::new();
        for step in 0..60 {
            let scroll = shown.limit(step as f32 * 40.0, AREA);
            for (x, y) in (0..42).flat_map(|row| [40.0, 145.0, 250.0].map(|x| (AREA.x + x, row as f32 * 10.0 + 1.0))) {
                if let Some(press) = shown.hit(x, y, scroll, AREA)
                    && !found.contains(&press)
                {
                    found.push(press);
                }
            }
        }
        found
    }

    #[test]
    fn a_person_shows_only_what_there_is_and_all_can_be_reached() {
        let chat = Chat { id: 1, name: "سارة".into(), ..Default::default() };
        let person = Person { jid: "966500000001@s.whatsapp.net".into(), ..Default::default() };
        let details = Details { person, photos: 12, links: 1, groups: vec![(2, "g".into())], ..Default::default() };
        let mut shown = Shown { chat: &chat, muted: false, below: Default::default(), members: &[], details: Some(&details) };
        let found = presses(&shown);
        for press in [
            Press::Close, Press::Write, Press::Mute, Press::Search, Press::Profile, Press::Copy("+966500000001".into()),
            Press::Shelf(Shelf::Pictures), Press::Shelf(Shelf::Links), Press::Groups, Press::Block,
        ] {
            assert!(found.contains(&press), "{press:?}");
        }
        assert!(!found.contains(&Press::Shelf(Shelf::Files)) && !found.contains(&Press::Leave));
        let texts: Vec<String> =
            shown.items().into_iter().filter_map(|item| if let Item::Line { text, .. } = item { Some(text) } else { None }).collect();
        assert_eq!(texts[..3], ["12 photos", "1 shared link", "1 group in common"]);
        shown.details = None;
        assert!(presses(&shown).contains(&Press::Block), "usable before the numbers are read");
    }

    #[test]
    fn a_group_lists_its_members_and_cannot_be_blocked() {
        let chat = Chat { id: 1, is_group: true, ..Default::default() };
        let members: Vec<Person> = (0..30).map(|at| Person { jid: format!("{at}@lid"), ..Default::default() }).collect();
        let shown = Shown { chat: &chat, muted: true, below: Default::default(), members: &members, details: None };
        let found = presses(&shown);
        assert!(members.iter().all(|one| found.contains(&Press::Member(one.jid.clone()))));
        assert!(found.contains(&Press::Leave) && !found.contains(&Press::Block));
    }
}

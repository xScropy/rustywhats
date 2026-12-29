//! Who has read a message, who has only received it, who has not, and who
//! reacted to it. For a status also who answered it and who shared it on.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;
use crate::store::receipts::{Info, Reader, Response, Times};

const ROW: f32 = 52.0;
const HEADING: f32 = 40.0;
const TOP: f32 = 104.0;

pub struct InfoPage {
    pub message_id: i64,
    pub text: String,
    pub sent: i64,
    pub is_group: bool,
    pub info: Info,
    scroll: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Press {
    Person(String),
    /// Your own reaction goes.
    TakeBack,
}

enum Item<'a> {
    Heading(String),
    /// With what is known about them, and their reaction.
    Person(&'a Person, Option<String>, Option<&'a Response>),
    Note(&'static str),
}

impl InfoPage {
    pub fn new(message_id: i64, text: String, sent: i64, is_group: bool, info: Info) -> Self {
        Self { message_id, text, sent, is_group, info, scroll: 0.0 }
    }

    fn items(&self) -> Vec<Item<'_>> {
        let info = &self.info;
        let mut items = Vec::new();
        // With one other person a count says nothing.
        let heading = |name: &str, count: usize| {
            Item::Heading(if self.is_group { format!("{name}: {count}") } else { name.to_owned() })
        };
        if !info.reactions.is_empty() {
            items.push(heading("Reactions", info.reactions.len()));
        }
        let reacted = |one: &Response| when(one.time) + if one.mine { "  ·  Click to take it back" } else { "" };
        items.extend(info.reactions.iter().map(|one| Item::Person(&one.person, Some(reacted(one)), Some(one))));
        if !info.mine {
            if info.reactions.is_empty() {
                items.push(Item::Note("No reactions any more."));
            }
            return items;
        }
        if !info.replies.is_empty() {
            items.push(heading("Replies", info.replies.len()));
        }
        let reply = |one: &Response| format!("{}  ·  {}", when(one.time), one.text);
        items.extend(info.replies.iter().map(|one| Item::Person(&one.person, Some(reply(one)), None)));
        if !info.reshares.is_empty() {
            items.push(heading("Shared on their status", info.reshares.len()));
        }
        items.extend(info.reshares.iter().map(|one| Item::Person(&one.person, Some(when(one.time)), None)));
        items.push(heading("Read by", info.read.len()));
        let seen = |reader: &Reader| Some(describe(reader.times));
        items.extend(info.read.iter().map(|reader| Item::Person(&reader.person, seen(reader), None)));
        if info.read.is_empty() {
            items.push(Item::Note("Nobody yet. Some people turn read receipts off."));
        }
        if self.is_group || !info.delivered.is_empty() {
            items.push(heading("Delivered, not read", info.delivered.len()));
        }
        items.extend(info.delivered.iter().map(|reader| Item::Person(&reader.person, seen(reader), None)));
        if info.complete {
            if self.is_group || !info.waiting.is_empty() {
                items.push(heading("Not delivered yet", info.waiting.len()));
            }
            items.extend(info.waiting.iter().map(|person| Item::Person(person, None, None)));
        } else {
            items.push(Item::Note("Asking WhatsApp who else is in this group…"));
        }
        items
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 460.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y, width, height: area.height }
    }

    pub fn is_close(x: f32, y: f32, area: Rect) -> bool {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }.contains(x, y)
    }

    /// Visits each line with its top, measured from the start of the list.
    fn place<'a>(items: &'a [Item<'a>], mut visit: impl FnMut(&'a Item<'a>, f32, f32)) -> f32 {
        let mut y = 0.0;
        for item in items {
            let height = if matches!(item, Item::Person(..)) { ROW } else { HEADING };
            visit(item, y, height);
            y += height;
        }
        y
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let height = Self::place(&self.items(), |_, _, _| {});
        self.scroll = (self.scroll + delta).clamp(0.0, (height - (area.height - TOP - 12.0)).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        let list = Rect { y: area.y + TOP, height: area.height - TOP, ..Self::column(area) };
        if !list.contains(x, y) {
            return None;
        }
        let wanted = y - list.y + self.scroll;
        let mut found = None;
        Self::place(&self.items(), |item, top, height| {
            if let Item::Person(person, _, reaction) = item
                && (top..top + height).contains(&wanted)
            {
                found = Some(match reaction {
                    Some(reaction) if reaction.mine => Press::TakeBack,
                    _ => Press::Person(person.jid.clone()),
                });
            }
        });
        found
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let column = Self::column(area);
        engine.label("Message info", Style::Strong, column.width)?.draw(target, column.x, area.y + 20.0, &ink);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, area.x + area.width - 45.0, area.y + 18.0, &muted);
        let quoted = Rect { x: column.x, y: area.y + 50.0, width: column.width, height: 46.0 };
        canvas.fill_rounded(quoted, 8.0, theme.mine)?;
        let text = engine.label(&self.text.replace('\n', " "), Style::Body, quoted.width - 24.0)?;
        text.draw(target, quoted.x + 12.0, quoted.y + 4.0, &ink);
        let sent = format!("Sent {}", when(self.sent));
        engine.label(&sent, Style::Small, quoted.width - 24.0)?.draw(target, quoted.x + 12.0, quoted.y + 25.0, &muted);

        let list = Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..column };
        let items = self.items();
        let mut lines = Vec::new();
        Self::place(&items, |item, top, height| lines.push((item, list.y + top - self.scroll, height)));
        canvas.clipped(list, || {
            for (item, y, height) in lines {
                if y + height < list.y || y > list.bottom() {
                    continue;
                }
                match item {
                    Item::Heading(text) => engine
                        .label(text, Style::Strong, list.width)?
                        .draw(target, list.x, y + 13.0, &canvas.brush(theme.accent)?),
                    Item::Note(text) => engine.label(text, Style::Small, list.width)?.draw(target, list.x, y + 6.0, &muted),
                    Item::Person(person, detail, reaction) => {
                        let name = person.name();
                        let face = Rect { x: list.x, y: y + 8.0, width: 36.0, height: 36.0 };
                        avatar::paint(canvas, engine, images, &person.jid, &name, face)?;
                        let top = if detail.is_none() { 15.0 } else { 5.0 };
                        let room = list.width - if reaction.is_some() { 110.0 } else { 60.0 };
                        engine.label(&name, Style::Body, room)?.draw(target, list.x + 48.0, y + top, &ink);
                        if let Some(detail) = detail {
                            engine.label(detail, Style::Small, room)?.draw(target, list.x + 48.0, y + 27.0, &muted);
                        }
                        if let Some(reaction) = reaction {
                            let label = engine.label(&reaction.text, Style::Emoji, 50.0)?;
                            label.draw(target, list.x + list.width - label.width - 6.0, y + 8.0, &ink);
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

fn when(time: i64) -> String {
    let (at, today) = (clock::local(time), clock::local(clock::now()));
    if at.same_day(today) { at.time() } else { format!("{}, {}", at.brief(today), at.time()) }
}

fn describe(times: Times) -> String {
    let mut parts = Vec::new();
    for (word, time) in [("Played", times.played), ("Read", times.read), ("Delivered", times.delivered)] {
        // Reading implies playing for a voice note, and the other way round.
        if time > 0 && !(word == "Read" && times.played == time) {
            parts.push(format!("{word} {}", when(time)));
        }
    }
    parts.join("  ·  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 700.0 };

    fn person(name: &str) -> Person {
        Person { jid: name.into(), push_name: name.into(), ..Default::default() }
    }

    fn page() -> InfoPage {
        let reader = |name: &str, read| Reader {
            person: person(name),
            times: Times { delivered: 5, read, played: 0 },
        };
        let info = Info {
            mine: true,
            read: vec![reader("a", 9)],
            delivered: vec![reader("b", 0)],
            waiting: vec![person("c")],
            complete: true,
            ..Default::default()
        };
        InfoPage::new(1, "نص".into(), 1, true, info)
    }

    #[test]
    fn each_person_can_be_opened_from_their_line() {
        let mut page = page();
        let column = InfoPage::column(AREA);
        let mut found = Vec::new();
        for y in (TOP as i32..700).step_by(5) {
            if let Some(press) = page.hit(column.x + 60.0, y as f32, AREA)
                && !found.contains(&press)
            {
                found.push(press);
            }
        }
        assert_eq!(found, ["a", "b", "c"].map(|jid| Press::Person(jid.into())));
        page.info.reactions = vec![Response { person: person("you"), text: "👍".into(), time: 5, mine: true }];
        assert_eq!(page.hit(column.x + 60.0, TOP + HEADING + 10.0, AREA), Some(Press::TakeBack));
    }

    #[test]
    fn responses_come_first_and_are_all_there_is_for_others_messages() {
        let mut page = page();
        let one = |name: &str, text: &str| vec![Response { person: person(name), text: text.into(), time: 5, mine: false }];
        (page.info.reactions, page.info.replies, page.info.reshares) = (one("d", "👍"), one("e", "جميل"), one("f", ""));
        let shown = |page: &InfoPage| -> Vec<String> {
            let text = |item: Item| match item {
                Item::Heading(text) => text,
                Item::Person(person, _, emoji) => format!("{}{}", person.jid, emoji.map_or("", |one| &one.text)),
                Item::Note(text) => text.into(),
            };
            page.items().into_iter().map(text).collect()
        };
        let all = shown(&page);
        assert_eq!(all[..8], ["Reactions: 1", "d👍", "Replies: 1", "e", "Shared on their status: 1", "f", "Read by: 1", "a"]);
        page.info.mine = false;
        assert_eq!(shown(&page), ["Reactions: 1", "d👍"]);
    }

    /// Draws the page into the file named by `RUSTYWHATS_PICTURE`, to be looked at.
    #[test]
    #[ignore = "makes a picture for the eye"]
    fn picture_of_the_page() {
        let mut page = page();
        let one = |name: &str, text: &str| Response { person: person(name), text: text.into(), time: clock::now(), mine: name == "You" };
        page.info.reactions = vec![one("سارة", "💚"), one("You", "😂")];
        page.info.replies = vec![one("Noura", "ما شاء الله، المكان جميل جدا 😍")];
        page.info.reshares = vec![one("Khaled", "")];
        let canvas = super::super::canvas::tests_surface(1400, 700, 96.0);
        let engine = TextEngine::new(16.0).unwrap();
        unsafe { canvas.target.BeginDraw() };
        for (x, look) in [(0.0, super::super::theme::Look::Dark), (700.0, super::super::theme::Look::Light)] {
            let (theme, area) = (Theme::choose(look, super::super::theme::Colors::Blue), Rect { x, ..AREA });
            canvas.fill(area, theme.page).unwrap();
            page.paint(&canvas, &engine, &Images::default(), &theme, area).unwrap();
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
    fn unknown_members_are_not_claimed_to_be_waiting() {
        let mut page = page();
        page.info.complete = false;
        let headings: Vec<String> = page
            .items()
            .into_iter()
            .filter_map(|item| if let Item::Heading(text) = item { Some(text) } else { None })
            .collect();
        assert_eq!(headings, ["Read by: 1", "Delivered, not read: 1"]);
    }

    #[test]
    fn a_person_chat_shows_no_counts_or_empty_parts() {
        let mut page = page();
        page.is_group = false;
        page.info.delivered.clear();
        page.info.waiting.clear();
        let count = page.items().iter().filter(|item| matches!(item, Item::Heading(_))).count();
        assert_eq!(count, 1);
        assert!(matches!(&page.items()[0], Item::Heading(text) if text == "Read by"));
    }
}

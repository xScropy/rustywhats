//! Who has read a message, who has only received it, and who has not.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;
use crate::store::receipts::{Info, Times};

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

enum Item<'a> {
    Heading(String),
    Person(&'a Person, Option<Times>),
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
        items.push(heading("Read by", info.read.len()));
        items.extend(info.read.iter().map(|reader| Item::Person(&reader.person, Some(reader.times))));
        if info.read.is_empty() {
            items.push(Item::Note("Nobody yet. Some people turn read receipts off."));
        }
        if self.is_group || !info.delivered.is_empty() {
            items.push(heading("Delivered, not read", info.delivered.len()));
        }
        items.extend(info.delivered.iter().map(|reader| Item::Person(&reader.person, Some(reader.times))));
        if info.complete {
            if self.is_group || !info.waiting.is_empty() {
                items.push(heading("Not delivered yet", info.waiting.len()));
            }
            items.extend(info.waiting.iter().map(|person| Item::Person(person, None)));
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

    /// The person on the line at this point.
    pub fn person_at(&self, x: f32, y: f32, area: Rect) -> Option<String> {
        let list = Rect { y: area.y + TOP, height: area.height - TOP, ..Self::column(area) };
        if !list.contains(x, y) {
            return None;
        }
        let wanted = y - list.y + self.scroll;
        let mut found = None;
        Self::place(&self.items(), |item, top, height| {
            if let Item::Person(person, _) = item
                && (top..top + height).contains(&wanted)
            {
                found = Some(person.jid.clone());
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
                    Item::Person(person, times) => {
                        let name = person.name();
                        let face = Rect { x: list.x, y: y + 8.0, width: 36.0, height: 36.0 };
                        avatar::paint(canvas, engine, images, &person.jid, &name, face)?;
                        let lone = times.is_none();
                        let top = if lone { 15.0 } else { 5.0 };
                        engine.label(&name, Style::Body, list.width - 60.0)?.draw(target, list.x + 48.0, y + top, &ink);
                        if let Some(times) = times {
                            let detail = engine.label(&describe(*times), Style::Small, list.width - 60.0)?;
                            detail.draw(target, list.x + 48.0, y + 27.0, &muted);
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
    use crate::store::receipts::Reader;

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
            read: vec![reader("a", 9)],
            delivered: vec![reader("b", 0)],
            waiting: vec![person("c")],
            complete: true,
        };
        InfoPage::new(1, "نص".into(), 1, true, info)
    }

    #[test]
    fn each_person_can_be_opened_from_their_line() {
        let page = page();
        let column = InfoPage::column(AREA);
        let mut found = Vec::new();
        for y in (TOP as i32..700).step_by(5) {
            if let Some(jid) = page.person_at(column.x + 60.0, y as f32, AREA)
                && !found.contains(&jid)
            {
                found.push(jid);
            }
        }
        assert_eq!(found, ["a", "b", "c"]);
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

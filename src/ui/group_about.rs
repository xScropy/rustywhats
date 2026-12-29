//! What a group says about itself, who may do what in it, and who wants in.

use std::cell::Cell;

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::settings::paint_switch;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::groups::{Group, Rule};
use crate::store::people::Person;

const TOP: f32 = 60.0;
/// The least height of the description, so that it can be written in.
const WORDS: f32 = 96.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Description,
    /// What the others see beside your name in this group.
    Label,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Edit(Field),
    ChangePicture,
    RemovePicture,
    Rule(Rule, bool),
    Lasts,
    ResetLink,
    Answer(String, bool),
}

pub struct AboutPage {
    pub chat_id: i64,
    pub title: String,
    pub group: Group,
    /// People who asked to join.
    pub requests: Vec<Person>,
    pub editing: Option<Field>,
    words: Cell<f32>,
    scroll: f32,
}

enum Item<'a> {
    Heading(&'static str),
    Words,
    Label,
    Line(&'static str, &'static str, Press),
    Rule(Rule),
    Request(&'a Person),
}

/// Each rule as a sentence that is true when the switch is on.
fn sentence(rule: Rule) -> &'static str {
    match rule {
        Rule::Announce => "Only admins can send messages",
        Rule::Locked => "Only admins can change name, picture and description",
        Rule::AllAdd => "Every member can add people",
        Rule::AllLink => "Every member can share the invite link",
        Rule::Approval => "An admin lets new people in",
        Rule::History => "New members see recent messages",
    }
}

impl AboutPage {
    pub fn new(chat_id: i64, title: String, group: Group) -> Self {
        Self { chat_id, title, group, requests: Vec::new(), editing: None, words: Cell::new(WORDS), scroll: 0.0 }
    }

    fn items(&self) -> Vec<Item<'_>> {
        let rights = self.group.rights;
        let mut items = vec![Item::Heading("Description"), Item::Words];
        if !rights.known {
            return items;
        }
        if rights.rename {
            items.push(Item::Line(icon::PHOTO, "Change the group's picture", Press::ChangePicture));
            items.push(Item::Line(icon::DELETE, "Remove the picture", Press::RemovePicture));
        }
        items.push(Item::Heading("You in this group"));
        items.push(Item::Label);
        if rights.admin || !self.group.rules.has(Rule::Locked) {
            items.push(Item::Line(icon::CLOCK, "Disappearing messages…", Press::Lasts));
        }
        if rights.admin {
            if !self.requests.is_empty() {
                items.push(Item::Heading("Asking to join"));
                items.extend(self.requests.iter().map(Item::Request));
            }
            items.push(Item::Heading("Who may do what"));
            items.extend(Rule::ALL.map(Item::Rule));
            items.push(Item::Heading("Invite link"));
            items.push(Item::Line(icon::LINK, "Make a new link; the old one stops working", Press::ResetLink));
        }
        items
    }

    fn height(&self, item: &Item) -> f32 {
        match item {
            Item::Heading(_) => 44.0,
            Item::Words => self.words.get(),
            _ => 54.0,
        }
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 520.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y + TOP, width, height: (area.height - TOP).max(0.0) }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
    }

    fn places(&self, area: Rect) -> Vec<(Item<'_>, Rect)> {
        let column = Self::column(area);
        let mut y = column.y - self.scroll;
        let place = |item: Item<'_>| {
            let height = self.height(&item);
            y += height;
            Rect { y: y - height, height: height - 6.0, ..column }
        };
        let places: Vec<Rect> = self.items().into_iter().map(place).collect();
        self.items().into_iter().zip(places).collect()
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        // The box would not move along.
        if self.editing.is_none() {
            let height: f32 = self.items().iter().map(|item| self.height(item)).sum();
            self.scroll = (self.scroll + delta).clamp(0.0, (height + 20.0 - Self::column(area).height).max(0.0));
        }
    }

    /// Where the text box goes, while something is being written.
    pub fn field_area(&self, area: Rect) -> Option<Rect> {
        let field = self.editing?;
        let wanted = |item: &Item| match field {
            Field::Description => matches!(item, Item::Words),
            Field::Label => matches!(item, Item::Label),
        };
        let (_, place) = self.places(area).into_iter().find(|(item, _)| wanted(item))?;
        let top = if field == Field::Label { 23.0 } else { 10.0 };
        Some(Rect { x: place.x + 14.0, y: place.y + top, width: place.width - 28.0, height: (place.height - top - 3.0).max(22.0) })
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if !Self::column(area).contains(x, y) {
            return None;
        }
        let (item, place) = self.places(area).into_iter().find(|(_, place)| place.contains(x, y))?;
        match item {
            Item::Heading(_) => None,
            Item::Words => self.group.rights.rename.then_some(Press::Edit(Field::Description)),
            Item::Label => Some(Press::Edit(Field::Label)),
            Item::Line(.., press) => Some(press),
            Item::Rule(rule) => Some(Press::Rule(rule, !self.group.rules.has(rule))),
            Item::Request(person) => {
                let [accept, decline] = answers(place);
                let let_in = if accept.contains(x, y) { true } else if decline.contains(x, y) { false } else { return None };
                Some(Press::Answer(person.jid.clone(), let_in))
            }
        }
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let target = &canvas.target;
        let column = Self::column(area);
        let empty = if self.group.rights.rename { "None yet. Click to write one." } else { "None" };
        let words = if self.group.description.is_empty() { empty } else { &self.group.description };
        let words = engine.layout_with(words, &[], column.width - 28.0)?;
        self.words.set((words.height + 26.0).max(WORDS));
        engine.label(&self.title, Style::Strong, column.width - 50.0)?.draw(target, column.x, area.y + 22.0, &ink);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        canvas.clipped(Rect { x: area.x, width: area.width, ..column }, || {
            for (item, place) in self.places(area) {
                if place.bottom() < column.y || place.y > column.bottom() {
                    continue;
                }
                if !matches!(item, Item::Heading(_)) {
                    let writes = matches!(
                        (&item, self.editing),
                        (Item::Words, Some(Field::Description)) | (Item::Label, Some(Field::Label))
                    );
                    if writes {
                        let edge = Rect { x: place.x - 1.5, y: place.y - 1.5, width: place.width + 3.0, height: place.height + 3.0 };
                        canvas.fill_rounded(edge, 12.0, theme.accent)?;
                    }
                    canvas.fill_rounded(place, 11.0, if writes { theme.field } else { theme.panel })?;
                }
                match item {
                    Item::Heading(text) => {
                        engine.label(text, Style::Strong, place.width)?.draw(target, place.x, place.y + 14.0, &accent);
                    }
                    Item::Words if self.editing == Some(Field::Description) => {}
                    Item::Words => words.draw(target, place.x + 14.0, place.y + 10.0, if self.group.description.is_empty() { &muted } else { &ink }),
                    Item::Label => {
                        engine.label("Your label, shown beside your name", Style::Small, place.width)?.draw(target, place.x + 14.0, place.y + 4.0, &muted);
                        if self.editing != Some(Field::Label) {
                            engine.label("Click to change it", Style::Body, place.width)?.draw(target, place.x + 14.0, place.y + 22.0, &ink);
                        }
                    }
                    Item::Line(symbol, text, _) => {
                        engine.label(symbol, Style::Icon, 30.0)?.draw(target, place.x + 16.0, place.y + 15.0, &accent);
                        engine.label(text, Style::Body, place.width - 60.0)?.draw(target, place.x + 46.0, place.y + 13.0, &ink);
                    }
                    Item::Rule(rule) => {
                        engine.label(sentence(rule), Style::Body, place.width - 90.0)?.draw(target, place.x + 16.0, place.y + 13.0, &ink);
                        paint_switch(canvas, theme, place, self.group.rules.has(rule))?;
                    }
                    Item::Request(person) => {
                        let name = person.name();
                        avatar::paint(canvas, engine, images, &person.jid, &name, Rect { x: place.x + 10.0, y: place.y + 6.0, width: 36.0, height: 36.0 })?;
                        engine.label(&name, Style::Body, place.width - 240.0)?.draw(target, place.x + 58.0, place.y + 13.0, &ink);
                        for (at, (button, text)) in answers(place).into_iter().zip(["Let in", "Decline"]).enumerate() {
                            canvas.fill_rounded(button, 8.0, if at == 0 { theme.accent } else { theme.selected })?;
                            let label = engine.label(text, Style::Small, button.width)?;
                            let tone = canvas.brush(if at == 0 { theme.on_accent } else { theme.ink })?;
                            label.draw(target, button.x + (button.width - label.width) / 2.0, button.y + 6.0, &tone);
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

fn answers(row: Rect) -> [Rect; 2] {
    let right = row.x + row.width - 10.0;
    [156.0, 74.0].map(|from| Rect { x: right - from, y: row.y + 9.0, width: 74.0, height: 30.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::groups::{Rights, Rules};

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 420.0 };

    fn presses(rights: Rights) -> Vec<Press> {
        let mut rules = Rules::default();
        rules.set(Rule::Announce, true);
        let mut page = AboutPage::new(1, "أ".into(), Group { rights, rules, ..Default::default() });
        page.requests = vec![Person { jid: "a".into(), ..Default::default() }];
        let mut found = Vec::new();
        for _ in 0..40 {
            for (x, y) in (0..42).flat_map(|row| [450.0, 730.0, 810.0, 900.0].map(|x| (x, row as f32 * 10.0))) {
                if let Some(press) = page.hit(x, y, AREA)
                    && !found.contains(&press)
                {
                    found.push(press);
                }
            }
            page.scroll_by(40.0, AREA);
        }
        found
    }

    #[test]
    fn members_see_and_admins_change() {
        assert_eq!(presses(Rights::default()), []);
        let member = presses(Rights { known: true, ..Default::default() });
        assert!(member.contains(&Press::Edit(Field::Label)) && !member.contains(&Press::Edit(Field::Description)));
        assert!(!member.iter().any(|press| matches!(press, Press::Rule(..) | Press::Answer(..) | Press::ResetLink)));
        let admin = presses(Rights { known: true, admin: true, rename: true, add: true });
        assert!(Rule::ALL.iter().all(|rule| admin.contains(&Press::Rule(*rule, *rule != Rule::Announce))), "a click turns it round");
        for press in [
            Press::Answer("a".into(), true), Press::Answer("a".into(), false), Press::ResetLink, Press::ChangePicture,
            Press::RemovePicture, Press::Lasts, Press::Edit(Field::Description),
        ] {
            assert!(admin.contains(&press), "{press:?}");
        }
    }

    #[test]
    fn the_box_lies_where_it_is_written() {
        let rights = Rights { known: true, admin: true, rename: true, add: true };
        let mut page = AboutPage::new(1, String::new(), Group { rights, ..Default::default() });
        assert!(page.field_area(AREA).is_none());
        for field in [Field::Description, Field::Label] {
            page.editing = Some(field);
            let place = page.field_area(AREA).unwrap();
            assert_eq!(page.hit(place.x + 2.0, place.y + 2.0, AREA), Some(Press::Edit(field)));
        }
    }
}

//! The list of group members shown while typing after "@".

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{Style, TextEngine};
use super::theme::Theme;
use crate::store::people::Person;
use crate::text::direction::normalize_for_search;

const ROW: f32 = 46.0;
const SHOWN: usize = 5;

pub struct MentionList {
    people: Vec<Person>,
    pub selected: usize,
}

impl MentionList {
    /// Members matching what was typed; `None` if there are none.
    pub fn new(members: &[Person], typed: &str) -> Option<Self> {
        let wanted = normalize_for_search(typed);
        let named = |person: &&Person| {
            let names = [&person.saved_name, &person.push_name, &person.username];
            // From the start of any word, as people type names.
            names.iter().any(|name| {
                let name = normalize_for_search(name);
                name.starts_with(&wanted) || name.split_whitespace().any(|word| word.starts_with(&wanted))
            }) || (wanted.len() >= 3 && person.number().is_some_and(|number| number.contains(&wanted)))
        };
        let people: Vec<Person> = members.iter().filter(named).cloned().collect();
        (!people.is_empty()).then_some(Self { people, selected: 0 })
    }

    pub fn move_by(&mut self, step: isize) {
        let count = self.people.len() as isize;
        self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
    }

    pub fn chosen(&self) -> Option<&Person> {
        self.people.get(self.selected)
    }

    /// First person drawn, keeping the selected one in view.
    fn first(&self) -> usize {
        (self.selected + 1).saturating_sub(SHOWN)
    }

    pub fn area(&self, messages: Rect) -> Rect {
        let height = self.people.len().min(SHOWN) as f32 * ROW + 12.0;
        let width = (messages.width - 120.0).clamp(160.0, 340.0);
        Rect { x: messages.x + 96.0, y: messages.bottom() - height - 4.0, width, height }
    }

    pub fn row_at(&self, x: f32, y: f32, messages: Rect) -> Option<usize> {
        let area = self.area(messages);
        let row = self.first() + ((y - area.y - 6.0).max(0.0) / ROW) as usize;
        (area.contains(x, y) && row < self.people.len()).then_some(row)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, messages: Rect) -> Result<()> {
        let area = self.area(messages);
        let edge = Rect { x: area.x - 1.0, y: area.y - 1.0, width: area.width + 2.0, height: area.height + 2.0 };
        canvas.fill_rounded(edge, 11.0, theme.line)?;
        canvas.fill_rounded(area, 10.0, theme.panel)?;
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        for (row, (index, person)) in self.people.iter().enumerate().skip(self.first()).take(SHOWN).enumerate() {
            let y = area.y + 6.0 + row as f32 * ROW;
            if index == self.selected {
                canvas.fill_rounded(Rect { x: area.x + 6.0, y, width: area.width - 12.0, height: ROW }, 8.0, theme.selected)?;
            }
            let name = person.name();
            let face = Rect { x: area.x + 14.0, y: y + 7.0, width: 32.0, height: 32.0 };
            avatar::paint(canvas, engine, images, &person.jid, &name, face)?;
            let detail = match person.username.as_str() {
                "" => person.number().filter(|number| *number != name).unwrap_or_default(),
                username => format!("@{username}"),
            };
            // An answer kept ready shows its words.
            let detail = if detail.is_empty() && person.jid.starts_with("answer:") { person.about.clone() } else { detail };
            let top = if detail.is_empty() { 12.0 } else { 3.0 };
            engine.label(&name, Style::Body, area.width - 70.0)?.draw(&canvas.target, area.x + 56.0, y + top, &ink);
            engine.label(&detail, Style::Small, area.width - 70.0)?.draw(&canvas.target, area.x + 56.0, y + 25.0, &muted);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members() -> Vec<Person> {
        ["سارة أحمد", "Omar Khalid", "أحمد", "Khaled", "نورة", "Lina", "Yusuf"]
            .iter()
            .enumerate()
            .map(|(id, name)| Person { jid: format!("96650000000{id}@s.whatsapp.net"), push_name: name.to_string(), ..Default::default() })
            .collect()
    }

    #[test]
    fn members_are_found_by_any_word_of_their_name() {
        let found = |typed: &str| -> Vec<String> {
            MentionList::new(&members(), typed).map_or(Vec::new(), |list| list.people.iter().map(Person::name).collect())
        };
        assert_eq!(found("").len(), 7);
        assert_eq!(found("احمد"), ["سارة أحمد", "أحمد"]);
        assert_eq!(found("kha"), ["Omar Khalid", "Khaled"]);
        assert!(found("maro").is_empty());
    }

    #[test]
    fn the_selected_member_is_always_the_one_clicked() {
        let messages = Rect { x: 335.0, y: 54.0, width: 700.0, height: 500.0 };
        let mut list = MentionList::new(&members(), "").unwrap();
        list.move_by(-1);
        assert_eq!(list.selected, 6, "up from the first goes to the last");
        let area = list.area(messages);
        assert_eq!(list.row_at(area.x + 20.0, area.bottom() - 10.0, messages), Some(6));
        list.move_by(1);
        assert_eq!(list.row_at(area.x + 20.0, area.y + 10.0, messages), Some(0));
    }
}

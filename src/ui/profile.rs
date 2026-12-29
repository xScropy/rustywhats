//! The profile page: someone else's, or your own with things to change.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::{Images, Key};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;

const FACE: f32 = 150.0;
const ROW: f32 = 58.0;
const WIDTH: f32 = 420.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    About,
    /// The name you save them under.
    Saved,
    /// A short word shown for a day.
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Message,
    Edit(Field),
    ChangePicture,
    RemovePicture,
    EnlargePicture,
    Shared,
}

pub struct ProfilePage {
    pub person: Person,
    pub title: String,
    pub is_group: bool,
    pub own: bool,
    /// The chat with them, if there is one here.
    pub chat_id: Option<i64>,
    /// The full-size picture's file, once received.
    pub picture: Option<String>,
    pub editing: Option<Field>,
}

struct Line {
    name: &'static str,
    value: String,
    field: Option<Field>,
}

impl ProfilePage {
    fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut add = |name, value: String, field| lines.push(Line { name, value, field });
        let shown = |value: &str, empty: &str| if value.is_empty() { empty.to_owned() } else { value.to_owned() };
        if self.is_group {
            return lines;
        }
        let person = &self.person;
        let handle = match person.username.as_str() {
            "" => String::new(),
            name => format!("@{name}"),
        };
        if self.own {
            add("Name", shown(&person.push_name, "Not set"), Some(Field::Name));
            add("About", shown(&person.about, "Not set"), Some(Field::About));
            add("Note, shown for 24 hours", "Click to write one, or leave it empty to remove it".into(), Some(Field::Note));
            add("Username", shown(&handle, "None yet. You can choose one in WhatsApp on your phone."), None);
        } else {
            if !person.push_name.is_empty() && person.push_name != self.title {
                add("Name they chose", person.push_name.clone(), None);
            }
            add("Saved in your contacts as", shown(&person.saved_name, "Not saved"), Some(Field::Saved));
            add("Username", shown(&handle, "None"), None);
            add("About", shown(&person.about, "Not shared with you"), None);
        }
        add("Phone number", person.number().unwrap_or_else(|| "Not shared with you".into()), None);
        lines
    }

    fn column(area: Rect) -> Rect {
        let width = WIDTH.min(area.width - 40.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y + 56.0, width, height: area.height - 56.0 }
    }

    fn face(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { x: column.x + (column.width - FACE) / 2.0, y: column.y, width: FACE, height: FACE }
    }

    /// Side-by-side buttons under the picture.
    fn buttons(&self, area: Rect) -> Vec<(Rect, &'static str, Press)> {
        let mut offers = Vec::new();
        if self.own {
            offers.push(("Change photo", Press::ChangePicture));
            offers.push(("Remove photo", Press::RemovePicture));
        } else {
            if !self.is_group {
                offers.push(("Send a message", Press::Message));
            }
            if self.chat_id.is_some() {
                offers.push(("Shared media", Press::Shared));
            }
        }
        let column = Self::column(area);
        let gap = 10.0;
        let width = ((column.width + gap) / offers.len().max(1) as f32 - gap).min(150.0);
        let total = offers.len() as f32 * (width + gap) - gap;
        let left = column.x + (column.width - total) / 2.0;
        let place = |at: usize| Rect {
            x: left + at as f32 * (width + gap),
            y: column.y + FACE + 52.0,
            width,
            height: 36.0,
        };
        offers.iter().enumerate().map(|(at, (name, press))| (place(at), *name, *press)).collect()
    }

    fn line_area(&self, area: Rect, index: usize) -> Rect {
        let column = Self::column(area);
        Rect { y: column.y + FACE + 106.0 + index as f32 * ROW, height: ROW - 8.0, ..column }
    }

    /// Where the text box for a field goes.
    pub fn field_area(&self, area: Rect, field: Field) -> Rect {
        let index = self.lines().iter().position(|line| line.field == Some(field)).unwrap_or(0);
        let line = self.line_area(area, index);
        Rect { x: line.x + 12.0, y: line.y + 21.0, width: line.width - 24.0, height: 26.0 }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if Self::face(area).contains(x, y) && self.picture.is_some() {
            return Some(Press::EnlargePicture);
        }
        if let Some((_, _, press)) = self.buttons(area).into_iter().find(|(place, ..)| place.contains(x, y)) {
            return Some(press);
        }
        self.lines()
            .iter()
            .enumerate()
            .find(|(index, _)| self.line_area(area, *index).contains(x, y))
            .and_then(|(_, line)| line.field.map(Press::Edit))
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let face = Self::face(area);
        let large = self.picture.as_ref().and_then(|file| images.get(&Key::Portrait(file.clone())));
        match large {
            Some(picture) => canvas.picture(face, FACE / 2.0, picture)?,
            None => avatar::paint(canvas, engine, images, &self.person.jid, &self.title, face)?,
        }
        let center = |width: f32| face.x + (face.width - width) / 2.0;
        let title = engine.label(&self.title, Style::Strong, area.width - 80.0)?;
        title.draw(&canvas.target, center(title.width), face.bottom() + 16.0, &ink);

        for (place, name, press) in self.buttons(area) {
            let main = matches!(press, Press::Message | Press::ChangePicture);
            canvas.fill_rounded(place, 9.0, if main { theme.accent } else { theme.selected })?;
            let label = engine.label(name, Style::Body, place.width)?;
            let tone = canvas.brush(if main { theme.on_accent } else { theme.ink })?;
            label.draw(&canvas.target, place.x + (place.width - label.width) / 2.0, place.y + 7.0, &tone);
        }
        for (index, line) in self.lines().iter().enumerate() {
            let place = self.line_area(area, index);
            canvas.fill_rounded(place, 8.0, theme.panel)?;
            engine.label(line.name, Style::Small, 200.0)?.draw(&canvas.target, place.x + 12.0, place.y + 5.0, &muted);
            if line.field.is_none() || self.editing != line.field {
                let value = engine.label(&line.value, Style::Body, place.width - 24.0)?;
                value.draw(&canvas.target, place.x + 12.0, place.y + 23.0, &ink);
            }
            if line.field.is_some() {
                let hint = if self.editing == line.field { "Enter to save, Esc to stop" } else { "Change" };
                let hint = engine.label(hint, Style::Small, 200.0)?;
                let x = place.x + place.width - 12.0 - hint.width;
                hint.draw(&canvas.target, x, place.y + 5.0, &canvas.brush(theme.accent)?);
            }
        }
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(&canvas.target, close.x + 11.0, close.y + 10.0, &muted);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 720.0 };

    fn page(own: bool) -> ProfilePage {
        ProfilePage {
            person: Person { jid: "966500000000@s.whatsapp.net".into(), ..Default::default() },
            title: "سارة".into(),
            is_group: false,
            own,
            chat_id: None,
            picture: None,
            editing: None,
        }
    }

    fn middle(place: Rect) -> (f32, f32) {
        (place.x + place.width / 2.0, place.y + place.height / 2.0)
    }

    #[test]
    fn only_your_own_name_and_about_can_be_changed() {
        let presses = |page: &ProfilePage| -> Vec<Press> {
            (0..page.lines().len())
                .filter_map(|index| {
                    let (x, y) = middle(page.line_area(AREA, index));
                    page.hit(x, y, AREA)
                })
                .collect()
        };
        assert_eq!(presses(&page(true)), [Press::Edit(Field::Name), Press::Edit(Field::About), Press::Edit(Field::Note)]);
        assert_eq!(presses(&page(false)), [Press::Edit(Field::Saved)], "only the name you gave them");
    }

    #[test]
    fn a_hidden_number_is_not_shown_as_one() {
        let mut page = page(false);
        assert!(page.lines().iter().any(|line| line.value == "+966500000000"));
        page.person.jid = "123456@lid".into();
        assert!(page.lines().iter().all(|line| !line.value.contains("123456")));
    }
}

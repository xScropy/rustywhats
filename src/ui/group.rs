//! A group's page: its members, and what may be changed about it.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::{Images, Key};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::groups::{Group, Member, Rights};

const ROW: f32 = 54.0;
const TOP: f32 = 192.0;
const FACE: f32 = 72.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Picture,
    Shared,
    Add,
    Rename,
    Link,
    Leave,
    /// Description, rules and requests.
    About,
    /// One of the members, by place in the list.
    Member(usize),
}

pub struct GroupPage {
    pub chat_id: i64,
    pub jid: String,
    pub title: String,
    pub group: Group,
    /// The full-size picture's file, once received.
    pub picture: Option<String>,
    /// Whether its name is being written.
    pub naming: bool,
    scroll: f32,
}

impl GroupPage {
    pub fn new(chat_id: i64, jid: String, title: String) -> Self {
        Self { chat_id, jid, title, group: Group::default(), picture: None, naming: false, scroll: 0.0 }
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 520.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y, width, height: area.height }
    }

    fn face(area: Rect) -> Rect {
        Rect { x: Self::column(area).x, y: area.y + 28.0, width: FACE, height: FACE }
    }

    fn list(area: Rect) -> Rect {
        Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..Self::column(area) }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    /// Where the text box for a new name goes.
    pub fn field_area(area: Rect) -> Rect {
        let ground = Self::name_ground(area);
        Rect { x: ground.x + 12.0, y: ground.y + 7.0, width: (ground.width - 24.0).max(1.0), height: 24.0 }
    }

    fn name_ground(area: Rect) -> Rect {
        let (face, column) = (Self::face(area), Self::column(area));
        let x = face.x + FACE + 14.0;
        Rect { x, y: face.y + 6.0, width: (column.x + column.width - x - 10.0).max(60.0), height: 38.0 }
    }

    /// Only what you are allowed to do is offered.
    fn buttons(&self, area: Rect) -> Vec<(Rect, &'static str, &'static str, Press)> {
        let rights = self.group.rights;
        let offers = [
            (true, icon::PHOTO, "Media", Press::Shared),
            (rights.add, icon::ADD, "Add", Press::Add),
            (rights.rename, icon::EDIT, "Rename", Press::Rename),
            (rights.admin, icon::LINK, "Invite", Press::Link),
            (true, icon::DETAILS, "About", Press::About),
            (rights.known, icon::EXIT, "Leave", Press::Leave),
        ];
        let column = Self::column(area);
        let offered = offers.into_iter().filter(|(offered, ..)| *offered);
        let count = offered.clone().count() as f32;
        let width = ((column.width + 8.0) / count - 8.0).min(110.0);
        let place = |at: usize| Rect { x: column.x + at as f32 * (width + 8.0), y: area.y + 116.0, width, height: 54.0 };
        offered.enumerate().map(|(at, (_, symbol, name, press))| (place(at), symbol, name, press)).collect()
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let content = self.group.members.len() as f32 * ROW + 16.0;
        self.scroll = (self.scroll + delta).clamp(0.0, (content - Self::list(area).height).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if Self::face(area).contains(x, y) && self.picture.is_some() {
            return Some(Press::Picture);
        }
        if let Some((.., press)) = self.buttons(area).into_iter().find(|(place, ..)| place.contains(x, y)) {
            return Some(press);
        }
        let list = Self::list(area);
        let at = ((y - list.y + self.scroll) / ROW) as usize;
        (list.contains(x, y) && at < self.group.members.len()).then_some(Press::Member(at))
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let face = Self::face(area);
        match self.picture.as_ref().and_then(|file| images.get(&Key::Portrait(file.clone()))) {
            Some(picture) => canvas.picture(face, face.width / 2.0, picture)?,
            None => avatar::paint(canvas, engine, images, &self.jid, &self.title, face)?,
        }
        let ground = Self::name_ground(area);
        if self.naming {
            canvas.fill_rounded(ground, 10.0, theme.field)?;
            let hint = engine.label("Enter to save, Esc to stop", Style::Small, ground.width)?;
            hint.draw(target, ground.x, ground.bottom() + 6.0, &canvas.brush(theme.accent)?);
        } else {
            engine.label(&self.title, Style::Strong, ground.width)?.draw(target, ground.x, face.y + 14.0, &ink);
            // The list leaves you out.
            let count = match self.group.members.len() {
                0 => "Members are being read…".into(),
                count => format!("{} members", count + 1),
            };
            engine.label(&count, Style::Small, ground.width)?.draw(target, ground.x, face.y + 40.0, &muted);
        }
        for (place, symbol, name, press) in self.buttons(area) {
            canvas.fill_rounded(place, 11.0, theme.panel)?;
            let tone = canvas.brush(if press == Press::Leave { theme.recording } else { theme.accent })?;
            let symbol = engine.label(symbol, Style::Icon, 30.0)?;
            symbol.draw(target, place.x + (place.width - symbol.width) / 2.0, place.y + 8.0, &tone);
            let label = engine.label(name, Style::Small, place.width - 6.0)?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 31.0, &ink);
        }
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);

        let list = Self::list(area);
        let first = (self.scroll / ROW) as usize;
        let count = (list.height / ROW) as usize + 2;
        canvas.clipped(list, || {
            for (at, member) in self.group.members.iter().enumerate().skip(first).take(count) {
                let y = list.y + at as f32 * ROW - self.scroll;
                self.paint_member(canvas, engine, images, theme, member, Rect { y, height: ROW, ..list })?;
            }
            Ok(())
        })
    }

    fn paint_member(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, member: &Member, row: Rect) -> Result<()> {
        let target = &canvas.target;
        let person = &member.person;
        let name = person.name();
        let face = Rect { x: row.x + 4.0, y: row.y + 7.0, width: 40.0, height: 40.0 };
        avatar::paint(canvas, engine, images, &person.jid, &name, face)?;
        let mut room = row.width - 70.0;
        if member.admin {
            let mark = engine.label("Admin", Style::Small, 80.0)?;
            let place = Rect { x: row.x + row.width - mark.width - 22.0, y: row.y + 17.0, width: mark.width + 16.0, height: 21.0 };
            canvas.fill_rounded(place, 7.0, theme.selected)?;
            mark.draw(target, place.x + 8.0, place.y + 2.0, &canvas.brush(theme.accent)?);
            room -= place.width + 8.0;
        }
        let detail = match (person.about.as_str(), person.username.as_str()) {
            ("", "") => person.number().filter(|number| *number != name).unwrap_or_default(),
            ("", username) => format!("@{username}"),
            (about, _) => about.replace('\n', " "),
        };
        let y = if detail.is_empty() { 16.0 } else { 6.0 };
        engine.label(&name, Style::Body, room)?.draw(target, row.x + 56.0, row.y + y, &canvas.brush(theme.ink)?);
        engine.label(&detail, Style::Small, room)?.draw(target, row.x + 56.0, row.y + 29.0, &canvas.brush(theme.muted)?);
        Ok(())
    }
}

/// Everything, for where there is no real group behind the page.
pub const ALL_RIGHTS: Rights = Rights { known: true, admin: true, rename: true, add: true };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::people::Person;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 720.0 };

    fn page(rights: Rights) -> GroupPage {
        let member = |at: i32| Member { person: Person { jid: at.to_string(), ..Default::default() }, admin: at == 0 };
        let mut page = GroupPage::new(1, "1@g.us".into(), "أ".into());
        page.group = Group { members: (0..40).map(member).collect(), rights, ..Default::default() };
        page
    }

    fn presses(page: &GroupPage) -> Vec<Press> {
        page.buttons(AREA).iter().filter_map(|(place, ..)| page.hit(place.x + 3.0, place.y + 3.0, AREA)).collect()
    }

    #[test]
    fn only_what_is_allowed_is_offered() {
        assert_eq!(presses(&page(Rights::default())), [Press::Shared, Press::About]);
        assert_eq!(presses(&page(Rights { known: true, ..Default::default() })), [Press::Shared, Press::About, Press::Leave]);
        assert_eq!(presses(&page(ALL_RIGHTS)).len(), 6);
    }

    #[test]
    fn a_member_is_found_after_scrolling() {
        let mut page = page(ALL_RIGHTS);
        let list = GroupPage::list(AREA);
        assert_eq!(page.hit(list.x + 5.0, list.y + 5.0, AREA), Some(Press::Member(0)));
        page.scroll_by(ROW * 3.0, AREA);
        assert_eq!(page.hit(list.x + 5.0, list.y + 5.0, AREA), Some(Press::Member(3)));
        page.scroll_by(1e6, AREA);
        assert!(matches!(page.hit(list.x + 5.0, list.bottom() - 20.0, AREA), Some(Press::Member(39))));
    }
}

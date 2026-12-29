//! The page of communities and the groups in them.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::link::Community;

const TOP: f32 = 70.0;
const HEAD: f32 = 52.0;
const ROW: f32 = 56.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    New,
    /// Adds one of your groups to this community.
    Add(usize),
    /// Opens a group, or joins it.
    Group(usize, usize),
    Remove(usize, usize),
}

#[derive(Default)]
pub struct CommunityPage {
    /// Nothing until they are received.
    pub all: Option<Vec<Community>>,
    scroll: f32,
}

enum Line {
    Head(usize),
    Group(usize, usize),
}

impl CommunityPage {
    pub fn of(all: Option<Vec<Community>>) -> Self {
        Self { all, scroll: 0.0 }
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 600.0);
        Rect { x: area.x + (area.width - width) / 2.0, width, ..area }
    }

    fn list(area: Rect) -> Rect {
        Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..Self::column(area) }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
    }

    fn new_button(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { x: (column.x + column.width - 150.0).min(Self::close(area).x - 158.0), y: area.y + 16.0, width: 150.0, height: 32.0 }
    }

    fn button(row: Rect, width: f32) -> Rect {
        Rect { x: row.x + row.width - width - 8.0, y: row.y + (row.height - 32.0) / 2.0, width, height: 32.0 }
    }

    fn lines(&self, area: Rect) -> Vec<(Line, Rect)> {
        let list = Self::list(area);
        let mut y = list.y - self.scroll;
        let mut lines = Vec::new();
        for (at, one) in self.all.iter().flatten().enumerate() {
            lines.push((Line::Head(at), Rect { y, height: HEAD, ..list }));
            y += HEAD;
            for part in 0..one.parts.len() {
                lines.push((Line::Group(at, part), Rect { y, height: ROW - 4.0, ..list }));
                y += ROW;
            }
            y += 14.0;
        }
        lines
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let end = self.lines(area).last().map_or(0.0, |(_, row)| row.bottom() + self.scroll + 20.0);
        self.scroll = (self.scroll + delta).clamp(0.0, (end - area.y - area.height).max(0.0));
    }

    fn community(&self, at: usize) -> Option<&Community> {
        self.all.as_ref()?.get(at)
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if Self::new_button(area).contains(x, y) {
            return Some(Press::New);
        }
        if !Self::list(area).contains(x, y) {
            return None;
        }
        let (line, row) = self.lines(area).into_iter().find(|(_, row)| row.contains(x, y))?;
        match line {
            Line::Head(at) => (self.community(at)?.admin && Self::button(row, 130.0).contains(x, y)).then_some(Press::Add(at)),
            Line::Group(at, part) => {
                let one = self.community(at)?;
                let removable = one.admin && !one.parts[part].announcements;
                let on_remove = removable && Self::button(row, 36.0).contains(x, y);
                Some(if on_remove { Press::Remove(at, part) } else { Press::Group(at, part) })
            }
        }
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let target = &canvas.target;
        let list = Self::list(area);
        engine.label("Communities", Style::Strong, 200.0)?.draw(target, list.x, area.y + 22.0, &ink);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        let new = Self::new_button(area);
        canvas.fill_rounded(new, 9.0, theme.accent)?;
        let label = engine.label("New community…", Style::Small, new.width)?;
        label.draw(target, new.x + (new.width - label.width) / 2.0, new.y + 7.0, &canvas.brush(theme.on_accent)?);
        if self.all.as_ref().is_none_or(Vec::is_empty) {
            let text = if self.all.is_none() { "Looking…" } else { "You are in no community yet" };
            let label = engine.label(text, Style::Body, list.width)?;
            label.draw(target, list.x + (list.width - label.width) / 2.0, list.y + 50.0, &muted);
        }
        canvas.clipped(list, || {
            for (line, row) in self.lines(area) {
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                match line {
                    Line::Head(at) => {
                        let Some(one) = self.community(at) else { continue };
                        engine.label(&one.name, Style::Strong, row.width - 150.0)?.draw(target, row.x + 4.0, row.y + 16.0, &ink);
                        if one.admin {
                            let place = Self::button(row, 130.0);
                            canvas.fill_rounded(place, 9.0, theme.selected)?;
                            let label = engine.label("Add a group…", Style::Small, place.width)?;
                            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 7.0, &ink);
                        }
                    }
                    Line::Group(at, part) => {
                        let Some(one) = self.community(at) else { continue };
                        let part = &one.parts[part];
                        canvas.fill_rounded(row, 12.0, theme.panel)?;
                        let face = Rect { x: row.x + 10.0, y: row.y + 8.0, width: 36.0, height: 36.0 };
                        avatar::paint(canvas, engine, images, &part.jid, &part.name, face)?;
                        let room = row.width - 170.0;
                        engine.label(&part.name, Style::Body, room)?.draw(target, row.x + 58.0, row.y + 6.0, &ink);
                        let mut detail = if part.announcements { "Announcements".to_owned() } else { "Group".to_owned() };
                        if part.people > 0 {
                            detail += &format!("  ·  {} members", part.people);
                        }
                        engine.label(&detail, Style::Small, room)?.draw(target, row.x + 58.0, row.y + 28.0, &muted);
                        let removable = one.admin && !part.announcements;
                        if removable {
                            let place = Self::button(row, 36.0);
                            engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 8.0, &muted);
                        }
                        if !part.joined {
                            let label = engine.label("Join", Style::Small, 60.0)?;
                            let right = row.x + row.width - if removable { 56.0 } else { 18.0 };
                            label.draw(target, right - label.width, row.y + 17.0, &accent);
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Part;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, width: 700.0, height: 500.0 };

    #[test]
    fn only_admins_add_and_remove_groups() {
        let part = |name: &str, announcements| Part { jid: format!("{name}@g.us"), name: name.into(), people: 3, announcements, joined: true };
        let one = |admin| Community { jid: "9@g.us".into(), name: "الحي".into(), admin, parts: vec![part("a", true), part("b", false)] };
        let page = CommunityPage { all: Some(vec![one(true), one(false)]), ..Default::default() };
        let press = |at: usize, width: f32| {
            let place = CommunityPage::button(page.lines(AREA)[at].1, width);
            page.hit(place.x + 3.0, place.y + 3.0, AREA)
        };
        assert_eq!(press(0, 130.0), Some(Press::Add(0)));
        assert_eq!(press(1, 36.0), Some(Press::Group(0, 0)), "the announcements belong to it");
        assert_eq!(press(2, 36.0), Some(Press::Remove(0, 1)));
        assert_eq!((press(3, 130.0), press(5, 36.0)), (None, Some(Press::Group(1, 1))));
    }
}

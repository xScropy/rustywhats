//! The strip on the far left: a menu of places, and the folders of chats.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::filters::Filter;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Chat;
use crate::store::folders::Folder;

pub const WIDTH: f32 = 72.0;
const TOP: f32 = 64.0;
const CELL: f32 = 62.0;

/// Where the menu leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chats,
    Statuses,
    Calls,
    Starred,
    Transfers,
    Communities,
    Settings,
    Me,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Menu,
    Filter(Filter),
    /// Makes, renames and deletes folders.
    Edit,
}

/// What the strip is drawn from.
pub struct Shown<'a> {
    pub chats: &'a [Chat],
    pub folders: &'a [Folder],
    /// Nothing is chosen while a page from the menu is open.
    pub chosen: Option<Filter>,
    /// Something in the menu is new.
    pub news: bool,
    pub scroll: f32,
}

impl Shown<'_> {
    fn cells(&self) -> Vec<(Press, &str, &str)> {
        let fixed = [
            (Filter::All, "All chats", icon::CHATS),
            (Filter::Unread, "Unread", icon::UNREAD),
            (Filter::Groups, "Groups", icon::PEOPLE),
            (Filter::Favorites, "Favourites", icon::STAR),
        ];
        let mut cells: Vec<_> = fixed.map(|(filter, name, symbol)| (Press::Filter(filter), name, symbol)).into();
        cells.extend(self.folders.iter().map(|one| (Press::Filter(Filter::Folder(one.id)), one.name.as_str(), if one.icon.is_empty() { icon::FOLDER } else { one.icon.as_str() })));
        if self.chats.iter().any(|chat| chat.archived) {
            cells.push((Press::Filter(Filter::Archived), "Archive", icon::ARCHIVE));
        }
        cells.push((Press::Edit, "Edit", icon::EDIT));
        cells
    }

    /// Chats with something unread there. Those that are only a choice of
    /// "All chats" would say the same again.
    fn count(&self, press: Press) -> usize {
        match press {
            Press::Filter(filter @ (Filter::All | Filter::Folder(_))) => {
                self.chats.iter().filter(|chat| chat.unread > 0 && filter.shows(chat, self.folders)).count()
            }
            _ => 0,
        }
    }

    fn list(area: Rect) -> Rect {
        Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..area }
    }

    /// The nearest scroll that shows no emptiness below the last cell.
    pub fn limit(&self, scroll: f32, area: Rect) -> f32 {
        scroll.clamp(0.0, (self.cells().len() as f32 * CELL - Self::list(area).height).max(0.0))
    }

    /// The place among the folders that a dragged one would take.
    pub fn folder_place(&self, y: f32, area: Rect) -> usize {
        let first = self.cells().iter().position(|(press, ..)| matches!(press, Press::Filter(Filter::Folder(_)))).unwrap_or(0);
        let at = ((y - Self::list(area).y + self.scroll) / CELL).max(0.0) as usize;
        at.saturating_sub(first).min(self.folders.len().saturating_sub(1))
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if !area.contains(x, y) {
            return None;
        }
        let list = Self::list(area);
        if y < list.y {
            return Some(Press::Menu);
        }
        self.cells().get(((y - list.y + self.scroll) / CELL) as usize).map(|(press, ..)| *press)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        canvas.fill(area, theme.rail)?;
        let muted = canvas.brush(theme.muted)?;
        let target = &canvas.target;
        let middle = area.x + area.width / 2.0;
        let menu = engine.label(icon::MENU, Style::Icon, 40.0)?;
        menu.draw(target, middle - menu.width / 2.0, area.y + 23.0, &muted);
        if self.news {
            canvas.fill_rounded(Rect { x: middle + 9.0, y: area.y + 19.0, width: 9.0, height: 9.0 }, 4.5, theme.accent)?;
        }
        let list = Self::list(area);
        canvas.clipped(list, || {
            for (at, (press, name, symbol)) in self.cells().into_iter().enumerate() {
                let cell = Rect { y: list.y + at as f32 * CELL - self.scroll, height: CELL, ..list };
                if cell.bottom() < list.y || cell.y > list.bottom() {
                    continue;
                }
                let chosen = matches!(press, Press::Filter(filter) if self.chosen == Some(filter));
                if chosen {
                    canvas.fill(cell, theme.panel)?;
                }
                let tone = if chosen { canvas.brush(theme.accent)? } else { muted.clone() };
                let symbol = engine.label(symbol, Style::Icon, 40.0)?;
                symbol.draw(target, middle - symbol.width / 2.0, cell.y + 13.0, &tone);
                let name = engine.label(name, Style::Small, cell.width - 6.0)?;
                name.draw(target, middle - name.width / 2.0, cell.y + 37.0, &tone);
                let count = self.count(press);
                if count > 0 {
                    let count = engine.label(&count.min(999).to_string(), Style::Small, 40.0)?;
                    let width = (count.width + 10.0).max(18.0);
                    let x = (middle + 4.0).min(area.x + area.width - width - 2.0);
                    let badge = Rect { x, y: cell.y + 5.0, width, height: 18.0 };
                    canvas.fill_rounded(badge, 9.0, theme.accent)?;
                    count.draw(target, badge.x + (width - count.width) / 2.0, badge.y + 1.0, &canvas.brush(theme.on_accent)?);
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_can_be_reached_in_a_low_window() {
        let folders: Vec<Folder> = (1..=9).map(|id| Folder { id, name: format!("مجلد {id}"), chats: vec![id], ..Default::default() }).collect();
        let chats = [
            Chat { id: 1, unread: 3, ..Default::default() },
            Chat { id: 2, unread: 1, archived: true, ..Default::default() },
        ];
        let area = Rect { x: 0.0, y: 0.0, width: WIDTH, height: 400.0 };
        let mut shown = Shown { chats: &chats, folders: &folders, chosen: None, news: false, scroll: 0.0 };
        assert_eq!(shown.hit(20.0, 10.0, area), Some(Press::Menu));
        let mut found = Vec::new();
        for scroll in [0.0, 300.0, f32::MAX] {
            shown.scroll = shown.limit(scroll, area);
            found.extend((65..400).step_by(20).filter_map(|y| shown.hit(20.0, y as f32, area)));
        }
        assert!(folders.iter().all(|one| found.contains(&Press::Filter(Filter::Folder(one.id)))));
        assert!(found.contains(&Press::Filter(Filter::Archived)) && found.contains(&Press::Edit));
        let count = |filter| shown.count(Press::Filter(filter));
        assert_eq!((count(Filter::All), count(Filter::Folder(1)), count(Filter::Folder(3)), count(Filter::Unread)), (1, 1, 0, 0));
    }
}

//! The buttons over the chat list that choose which chats it shows, with a
//! button for each folder after the rest.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Chat;
use crate::store::folders::Folder;

const ICON: f32 = 32.0;
const ROW: f32 = 34.0;
const GAP: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unread,
    Groups,
    Favorites,
    Archived,
    Folder(i64),
}

const ALL: [(Filter, &str, &str, f32); 5] = [
    (Filter::All, "All", "", 38.0),
    (Filter::Unread, "Unread", "", 62.0),
    (Filter::Groups, "Groups", icon::PEOPLE, 62.0),
    (Filter::Favorites, "Favourites", icon::STAR, 82.0),
    (Filter::Archived, "", icon::ARCHIVE, ICON),
];

impl Filter {
    pub fn shows(self, chat: &Chat, folders: &[Folder]) -> bool {
        match self {
            Self::Folder(id) => folders.iter().any(|folder| folder.id == id && folder.chats.contains(&chat.id)),
            Self::Archived => chat.archived,
            _ if chat.archived => false,
            Self::All => true,
            Self::Unread => chat.unread > 0,
            Self::Groups => chat.is_group,
            Self::Favorites => chat.favorite,
        }
    }

    /// Said when it shows nothing.
    pub fn when_empty(self) -> &'static str {
        match self {
            Self::All => "No chats yet",
            Self::Unread => "No unread chats",
            Self::Groups => "No groups",
            Self::Favorites => "No favourites. Right-click a chat to add it",
            Self::Archived => "No archived chats",
            Self::Folder(_) => "Right-click a chat to put it in this folder",
        }
    }
}

/// One button: what it does, its words or picture, and its place.
struct Button<'a> {
    filter: Filter,
    text: &'a str,
    is_icon: bool,
    place: Rect,
}

/// Where each button is, with its words or its picture as room allows.
fn buttons<'a>(area: Rect, archived: bool, folders: &'a [Folder]) -> Vec<Button<'a>> {
    let shown: Vec<_> = ALL.into_iter().filter(|(filter, ..)| archived || *filter != Filter::Archived).collect();
    let width_with = |icons: usize| {
        let widths = shown.iter().map(|(_, _, symbol, width)| if is_icon(symbol, *width, icons) { ICON } else { *width });
        widths.sum::<f32>() + 24.0 + GAP * (shown.len() - 1) as f32
    };
    let icons = (0..2).find(|icons| width_with(*icons) <= area.width).unwrap_or(2);
    let left = area.x + 14.0;
    let mut x = left;
    let mut all: Vec<Button> = Vec::with_capacity(shown.len() + folders.len());
    for (filter, name, symbol, width) in shown {
        let as_icon = is_icon(symbol, width, icons);
        let width = if as_icon { ICON } else { width };
        let place = Rect { x, y: area.y + 2.0, width, height: 28.0 };
        all.push(Button { filter, text: if as_icon { symbol } else { name }, is_icon: as_icon, place });
        x += width + GAP;
    }
    let mut y = area.y + 2.0 + ROW;
    x = left;
    for folder in folders {
        // Wide enough for most names; longer ones are cut.
        let width = (folder.name.chars().count() as f32 * 7.6 + 24.0).clamp(44.0, area.width - 26.0);
        if x > left && x + width > area.x + area.width - 10.0 {
            (x, y) = (left, y + ROW);
        }
        all.push(Button { filter: Filter::Folder(folder.id), text: &folder.name, is_icon: false, place: Rect { x, y, width, height: 28.0 } });
        x += width + GAP;
    }
    all
}

/// The widest becomes a picture first.
fn is_icon(symbol: &str, width: f32, icons: usize) -> bool {
    !symbol.is_empty() && (width == ICON || (icons >= 1 && width > 70.0) || icons >= 2)
}

pub fn height(width: f32, archived: bool, folders: &[Folder]) -> f32 {
    let area = Rect { x: 0.0, y: 0.0, width, height: 0.0 };
    buttons(area, archived, folders).last().map_or(0.0, |button| button.place.bottom() + 10.0)
}

pub fn hit(x: f32, y: f32, area: Rect, archived: bool, folders: &[Folder]) -> Option<Filter> {
    buttons(area, archived, folders).into_iter().find(|button| button.place.contains(x, y)).map(|button| button.filter)
}

pub fn paint(
    canvas: &Canvas,
    engine: &TextEngine,
    theme: &Theme,
    area: Rect,
    chosen: Filter,
    archived: bool,
    folders: &[Folder],
) -> Result<()> {
    for Button { filter, text, is_icon, place } in buttons(area, archived, folders) {
        let on = filter == chosen;
        canvas.fill_rounded(place, 9.0, if on { theme.accent } else { theme.field })?;
        let label = engine.label(text, if is_icon { Style::Icon } else { Style::Small }, place.width - if is_icon { 0.0 } else { 10.0 })?;
        let tone = canvas.brush(if on { theme.on_accent } else { theme.muted })?;
        let y = place.y + if is_icon { 5.0 } else { 6.0 };
        label.draw(&canvas.target, place.x + (place.width - label.width) / 2.0, y, &tone);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: i64, name: &str) -> Folder {
        Folder { id, name: name.into(), chats: vec![7] }
    }

    #[test]
    fn an_archived_chat_is_only_in_its_own_place() {
        let chat = Chat { id: 7, archived: true, unread: 2, is_group: true, favorite: true, ..Default::default() };
        let shown = |chat: &Chat| ALL.into_iter().map(|(filter, ..)| filter).filter(|filter| filter.shows(chat, &[])).collect::<Vec<_>>();
        assert_eq!(shown(&chat), [Filter::Archived]);
        assert_eq!(shown(&Chat { archived: false, ..chat.clone() }).len(), 4);
        let folders = [folder(1, "شغل")];
        assert!(Filter::Folder(1).shows(&chat, &folders) && !Filter::Folder(2).shows(&chat, &folders));
    }

    #[test]
    fn the_buttons_fit_every_width_of_the_list() {
        let folders = [folder(1, "شغل"), folder(2, "Family and friends"), folder(3, "الكلية"), folder(4, "A name far too long for this")];
        for width in 230..=340 {
            for archived in [false, true] {
                let area = Rect { x: 0.0, y: 64.0, width: width as f32, height: height(width as f32, archived, &folders) };
                let all = buttons(area, archived, &folders);
                assert_eq!(all.len(), 8 + usize::from(archived));
                for button in &all {
                    let place = button.place;
                    assert!(place.x + place.width <= area.width - 4.0 && place.bottom() <= area.bottom(), "{width} {archived}");
                    assert_eq!(hit(place.x + 1.0, place.y + 1.0, area, archived, &folders), Some(button.filter));
                }
            }
        }
    }
}

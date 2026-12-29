//! Everything shared in a chat: pictures, voice notes, files, links, stickers.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::{Images, Key};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::shelves::Shelf;
use crate::store::{Kind, Message};
use crate::text::links::first_web;
use crate::text::{files, pages};

const SHELVES: [(Shelf, &str); 6] = [
    (Shelf::Pictures, "Photos and videos"),
    (Shelf::Voice, "Voice"),
    (Shelf::Files, "Files"),
    (Shelf::Links, "Links"),
    (Shelf::Stickers, "Stickers"),
    (Shelf::Starred, "Starred"),
];
const TOP: f32 = 104.0;
const SIDE: f32 = 24.0;
const ROW: f32 = 62.0;
const TILE: f32 = 122.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Shelf(Shelf),
    /// One of the messages, by its place in the list.
    Item(usize),
}

pub struct GalleryPage {
    pub chat_id: i64,
    pub title: String,
    pub shelf: Shelf,
    pub items: Vec<Message>,
    pub more: bool,
    pub loading: bool,
    /// Names of the chats, where messages of all of them are shown.
    pub chats: Vec<(i64, String)>,
    scroll: f32,
}

impl GalleryPage {
    pub fn new(chat_id: i64, title: String, shelf: Shelf) -> Self {
        Self { chat_id, title, shelf, items: Vec::new(), more: true, loading: false, chats: Vec::new(), scroll: 0.0 }
    }

    fn list(area: Rect) -> Rect {
        let width = (area.width - 2.0 * SIDE).max(1.0);
        Rect { x: area.x + SIDE, y: area.y + TOP, width, height: (area.height - TOP).max(0.0) }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    /// Tab widths follow their names, narrower when the window is.
    fn tabs(area: Rect) -> [Rect; 6] {
        let row = Self::list(area);
        let letters: usize = SHELVES.iter().map(|(_, name)| name.len() + 4).sum();
        let letter = (row.width / letters as f32).min(9.0);
        let mut x = row.x;
        SHELVES.map(|(_, name)| {
            let width = (name.len() + 4) as f32 * letter;
            let place = Rect { x, y: area.y + 56.0, width: width - 6.0, height: 34.0 };
            x += width;
            place
        })
    }

    fn is_grid(&self) -> bool {
        matches!(self.shelf, Shelf::Pictures | Shelf::Stickers)
    }

    /// An item's place, measured from the start of the list.
    fn place(&self, list: Rect, index: usize) -> Rect {
        if !self.is_grid() {
            return Rect { x: 0.0, y: index as f32 * ROW, width: list.width, height: ROW };
        }
        let columns = ((list.width / TILE) as usize).max(1);
        let side = list.width / columns as f32;
        Rect { x: (index % columns) as f32 * side, y: (index / columns) as f32 * side, width: side, height: side }
    }

    fn height(&self, list: Rect) -> f32 {
        self.items.len().checked_sub(1).map_or(0.0, |last| self.place(list, last).bottom() + SIDE)
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let list = Self::list(area);
        self.scroll = (self.scroll + delta).clamp(0.0, (self.height(list) - list.height).max(0.0));
    }

    /// Whether the end of what is loaded is near.
    pub fn wants_more(&self, area: Rect) -> bool {
        let list = Self::list(area);
        self.more && !self.loading && self.scroll + 2.0 * list.height > self.height(list)
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if self.chat_id != 0
            && let Some(index) = Self::tabs(area).iter().position(|tab| tab.contains(x, y)) {
            return Some(Press::Shelf(SHELVES[index].0));
        }
        let list = Self::list(area);
        if !list.contains(x, y) {
            return None;
        }
        let (x, y) = (x - list.x, y - list.y + self.scroll);
        (0..self.items.len()).find(|index| self.place(list, *index).contains(x, y)).map(Press::Item)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let list = Self::list(area);
        engine.label(&self.title, Style::Strong, list.width - 60.0)?.draw(target, list.x, area.y + 18.0, &ink);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        let tabs = if self.chat_id == 0 { &[][..] } else { &SHELVES[..] };
        for (&(shelf, name), tab) in tabs.iter().zip(Self::tabs(area)) {
            let chosen = shelf == self.shelf;
            canvas.fill_rounded(tab, 9.0, if chosen { theme.accent } else { theme.selected })?;
            let label = engine.label(name, Style::Small, tab.width - 6.0)?;
            let tone = canvas.brush(if chosen { theme.on_accent } else { theme.ink })?;
            label.draw(target, tab.x + (tab.width - label.width) / 2.0, tab.y + 8.0, &tone);
        }
        if self.items.is_empty() {
            let text = match self.shelf {
                _ if self.more => "Looking…",
                Shelf::Label(_) => "Right-click a message and choose Labels to find it here",
                Shelf::Starred => "Right-click a message and choose Star to find it here",
                _ => "Nothing here yet",
            };
            let label = engine.label(text, Style::Body, list.width)?;
            label.draw(target, list.x + (list.width - label.width) / 2.0, list.y + 60.0, &muted);
            return Ok(());
        }
        let today = clock::local(clock::now());
        canvas.clipped(list, || {
            for (index, message) in self.items.iter().enumerate() {
                let place = self.place(list, index);
                let place = Rect { x: list.x + place.x, y: list.y + place.y - self.scroll, ..place };
                if place.bottom() < list.y {
                    continue;
                }
                if place.y > list.bottom() {
                    break;
                }
                if self.is_grid() {
                    paint_tile(canvas, engine, images, theme, message, place)?;
                } else {
                    let chat = self.chats.iter().find(|(id, _)| *id == message.chat_id).map_or("", |(_, name)| name);
                    paint_row(canvas, engine, images, theme, message, place, today, (self.shelf, chat))?;
                }
            }
            Ok(())
        })
    }
}

fn paint_tile(canvas: &Canvas, engine: &TextEngine, images: &Images, theme: &Theme, message: &Message, cell: Rect) -> Result<()> {
    let place = Rect { x: cell.x + 3.0, y: cell.y + 3.0, width: cell.width - 6.0, height: cell.height - 6.0 };
    if message.kind == Kind::Sticker {
        return match images.sticker(message.id, message.file.as_deref()) {
            Some(picture) => canvas.picture(place.fit(picture.width, picture.height), 0.0, picture),
            None => canvas.fill_rounded(place, 10.0, theme.panel),
        };
    }
    match images.get(&Key::Tile(message.id)) {
        Some(picture) => canvas.picture(place, 8.0, picture)?,
        None => {
            canvas.fill_rounded(place, 8.0, theme.panel)?;
            let symbol = engine.label(icon::PHOTO, Style::Icon, 30.0)?;
            let (x, y) = (place.x + (place.width - symbol.width) / 2.0, place.y + place.height / 2.0 - 10.0);
            symbol.draw(&canvas.target, x, y, &canvas.brush(theme.muted)?);
        }
    }
    if message.kind == Kind::Video {
        super::conversation::paint_play(canvas, engine, theme, place)?;
        let length = engine.label(&clock::length(message.media.seconds), Style::Small, place.width)?;
        let badge = Rect { x: place.x + 6.0, y: place.bottom() - 26.0, width: length.width + 32.0, height: 20.0 };
        canvas.fill_rounded(badge, 6.0, 0x0B0F15)?;
        let light = canvas.brush(0xE8ECF2)?;
        engine.label(icon::VIDEO, Style::Icon, 24.0)?.draw(&canvas.target, badge.x + 4.0, badge.y + 1.0, &light);
        length.draw(&canvas.target, badge.x + 24.0, badge.y + 1.0, &light);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_row(
    canvas: &Canvas,
    engine: &TextEngine,
    images: &Images,
    theme: &Theme,
    message: &Message,
    cell: Rect,
    today: clock::Local,
    (shelf, chat): (Shelf, &str),
) -> Result<()> {
    let row = Rect { height: cell.height - 6.0, ..cell };
    canvas.fill_rounded(row, 9.0, theme.panel)?;
    let badge = Rect { x: row.x + 8.0, y: row.y + 8.0, width: 40.0, height: 40.0 };
    let media = &message.media;
    let accent = canvas.brush(theme.accent)?;
    let mut mark = None;
    let (title, detail) = match message.kind {
        Kind::Text | Kind::Photo | Kind::Video | Kind::Sticker | Kind::Contact | Kind::Location | Kind::Poll | Kind::Event | Kind::Other
            if matches!(shelf, Shelf::Starred | Shelf::Label(_)) =>
        {
            mark = Some(engine.label(if shelf == Shelf::Starred { icon::STAR_FULL } else { icon::LABEL }, Style::Icon, 30.0)?);
            let words = crate::text::mentions::plain(&message.text, &message.mentions).replace('\n', " ");
            (if words.is_empty() { message.kind.label().to_owned() } else { words }, chat.to_owned())
        }
        Kind::Voice | Kind::Audio => {
            mark = Some(engine.label(icon::MICROPHONE, Style::Icon, 30.0)?);
            (message.kind.label().to_owned(), clock::length(media.seconds))
        }
        Kind::File => {
            mark = Some(engine.label(&files::extension(&media.name).to_uppercase(), Style::Small, 38.0)?);
            (files::shown_name(&media.name), files::size_text(media.size))
        }
        _ => {
            let address = first_web(&message.text).map(|link| link.address).unwrap_or_default();
            let host = pages::host(&address).to_owned();
            if media.title.is_empty() { (address, host) } else { (media.title.clone(), host) }
        }
    };
    let preview = if message.has_thumb && mark.is_none() { images.get(&Key::Tile(message.id)) } else { None };
    match (preview, mark) {
        (Some(picture), _) => canvas.picture(badge, 7.0, picture)?,
        (None, mark) => {
            canvas.fill_rounded(badge, 7.0, theme.selected)?;
            let mark = match mark {
                Some(mark) => mark,
                None => engine.label(icon::LINK, Style::Icon, 30.0)?,
            };
            mark.draw(&canvas.target, badge.x + (badge.width - mark.width) / 2.0, badge.y + 10.0, &accent);
        }
    }
    let left = badge.x + badge.width + 12.0;
    let when = engine.label(&clock::local(message.time).brief(today), Style::Small, 90.0)?;
    let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
    when.draw(&canvas.target, row.x + row.width - when.width - 12.0, row.y + 8.0, &muted);
    let room = row.x + row.width - left - when.width - 24.0;
    engine.label(&title, Style::Body, room)?.draw(&canvas.target, left, row.y + 6.0, &ink);
    let who = if message.outgoing { "You" } else { &message.sender_name };
    let detail = engine.label(&detail, Style::Small, room)?;
    detail.draw(&canvas.target, left, row.y + 30.0, &muted);
    // Beside the detail rather than in it, as a name may run the other way.
    let who = engine.label(who, Style::Small, (room - detail.width - 20.0).max(1.0))?;
    who.draw(&canvas.target, left + detail.width + 16.0, row.y + 30.0, &muted);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 720.0 };

    fn page(shelf: Shelf, count: i64) -> GalleryPage {
        let mut store = crate::store::Store::in_memory().unwrap();
        let chat_id = store.upsert_chat("1@s.whatsapp.net", "أ", false).unwrap();
        let batch: Vec<_> = (0..count)
            .map(|at| crate::store::NewMessage { chat_id, remote_id: at.to_string(), time: at, ..Default::default() })
            .collect();
        store.insert_messages(&batch).unwrap();
        let mut page = GalleryPage::new(chat_id, "أ".into(), shelf);
        page.items = store.page(chat_id, None, count as u32).unwrap();
        page
    }

    #[test]
    fn every_item_and_tab_can_be_clicked_where_it_is() {
        for shelf in [Shelf::Pictures, Shelf::Links] {
            let mut page = page(shelf, 90);
            let list = GalleryPage::list(AREA);
            for index in 0..90 {
                page.scroll = 0.0;
                let place = page.place(list, index);
                page.scroll_by(place.y - 50.0, AREA);
                let (x, y) = (list.x + place.x + 20.0, list.y + place.y - page.scroll + 20.0);
                assert_eq!(page.hit(x, y, AREA), Some(Press::Item(index)));
            }
            for width in [390.0, 700.0, 1500.0] {
                let area = Rect { width, ..AREA };
                for (tab, (shelf, _)) in GalleryPage::tabs(area).iter().zip(SHELVES) {
                    assert!(tab.x + tab.width <= area.x + area.width, "tabs fit in {width}");
                    assert_eq!(page.hit(tab.x + 5.0, tab.y + 5.0, area), Some(Press::Shelf(shelf)));
                }
            }
        }
    }

    #[test]
    fn more_is_loaded_only_near_the_end() {
        let mut page = page(Shelf::Links, 200);
        assert!(!page.wants_more(AREA));
        page.scroll_by(f32::MAX, AREA);
        assert!(page.wants_more(AREA));
        page.loading = true;
        assert!(!page.wants_more(AREA));
    }
}

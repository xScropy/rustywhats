//! The list on the left: chats, or matches while searching.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock::{self, Local};
use super::images::Images;
use super::text::{Label, Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;
use crate::store::{Chat, Cursor, Message};
use crate::text::direction::excerpt;
use crate::text::look;

const USUAL: f32 = 62.0;
/// Closer together, in the compact look.
const DENSE: f32 = 46.0;
const PADDING: f32 = 12.0;
const TILE: f32 = 44.0;

/// What a click on a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// Opens a chat, at a search match if there is one.
    Chat { chat_id: i64, at: Option<Cursor> },
    /// Starts a chat with someone known.
    Person { jid: String },
    /// Looks someone up on WhatsApp.
    Find { query: String },
}

pub struct Row {
    pub open: Open,
    jid: String,
    pub title: String,
    outgoing: bool,
    preview: String,
    time: i64,
    unread: u32,
    pinned: bool,
    /// The preview is something not sent yet.
    is_draft: bool,
    /// The preview is what someone does right now.
    is_live: bool,
    muted: bool,
    /// The colours of its labels.
    tints: Vec<u32>,
    labels: Option<Labels>,
}

struct Labels {
    title: Label,
    /// Kept apart from the preview, which may read the other way.
    you: Option<Label>,
    preview: Label,
    time: Label,
    quiet: Option<Label>,
    unread: Option<Label>,
}

impl Row {
    /// `typing` says who is writing there now.
    pub fn from_chat(chat: &Chat, typing: Option<String>) -> Self {
        let row = Self::of_chat(chat);
        match typing {
            Some(typing) => Self { preview: typing, outgoing: false, is_draft: false, is_live: true, ..row },
            None => row,
        }
    }

    fn of_chat(chat: &Chat) -> Self {
        Self {
            open: Open::Chat { chat_id: chat.id, at: None },
            jid: chat.jid.clone(),
            title: chat.name.clone(),
            outgoing: chat.last_outgoing && chat.draft.is_empty(),
            preview: if chat.draft.is_empty() { look::words(&chat.last_text).into_owned() } else { chat.draft.replace('\n', " ") },
            is_draft: !chat.draft.is_empty(),
            is_live: false,
            muted: chat.muted_until > clock::now(),
            time: chat.last_time,
            unread: chat.unread,
            pinned: chat.pinned,
            tints: chat.labels.iter().take(4).map(crate::store::labels::Label::tint).collect(),
            labels: None,
        }
    }

    pub fn from_person(person: &Person) -> Self {
        let preview = match person.username.as_str() {
            "" => person.number().unwrap_or_else(|| "Contact".into()),
            name => format!("@{name}"),
        };
        Self::plain(Open::Person { jid: person.jid.clone() }, person.jid.clone(), person.name(), preview)
    }

    pub fn find(query: &str) -> Self {
        let open = Open::Find { query: query.to_owned() };
        Self::plain(open, String::new(), query.to_owned(), "Find on WhatsApp".into())
    }

    fn plain(open: Open, jid: String, title: String, preview: String) -> Self {
        Self { open, jid, title, outgoing: false, preview, time: 0, unread: 0, pinned: false, is_draft: false, is_live: false, muted: false, tints: Vec::new(), labels: None }
    }

    pub fn from_match(message: &Message, chat: &Chat, query: &str) -> Self {
        Self {
            open: Open::Chat { chat_id: message.chat_id, at: Some(message.cursor()) },
            jid: chat.jid.clone(),
            title: chat.name.clone(),
            outgoing: message.outgoing,
            preview: if message.text.is_empty() { message.kind.label().to_owned() } else { excerpt(&message.text, query) },
            time: message.time,
            unread: 0,
            pinned: false,
            is_draft: false,
            is_live: false,
            muted: false,
            tints: Vec::new(),
            labels: None,
        }
    }
}

#[derive(Default)]
pub struct Sidebar {
    rows: Vec<Row>,
    scroll: f32,
    width: f32,
    pub dense: bool,
}

impl Sidebar {
    fn row(&self) -> f32 {
        if self.dense { DENSE } else { USUAL }
    }

    pub fn lay_out_again(&mut self) {
        self.rows.iter_mut().for_each(|row| row.labels = None);
    }

    pub fn set_rows(&mut self, rows: Vec<Row>, keep_scroll: bool) {
        self.rows = rows;
        if !keep_scroll {
            self.scroll = 0.0;
        }
    }

    /// The chats in their order.
    pub fn chats(&self) -> impl Iterator<Item = i64> {
        self.rows.iter().filter_map(|row| match row.open {
            Open::Chat { chat_id, .. } => Some(chat_id),
            _ => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let limit = (self.rows.len() as f32 * self.row() - area.height).max(0.0);
        self.scroll = (self.scroll + delta).clamp(0.0, limit);
    }

    pub fn row_at(&self, y: f32, area: Rect) -> Option<&Row> {
        self.rows.get(((y - area.y + self.scroll) / self.row()) as usize)
    }

    pub fn paint(
        &mut self,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
        selected: Option<i64>,
    ) -> Result<()> {
        if self.width != area.width {
            self.width = area.width;
            self.rows.iter_mut().for_each(|row| row.labels = None);
        }
        self.scroll_by(0.0, area);
        let today = clock::local(clock::now());
        let height = self.row();
        let first = (self.scroll / height) as usize;
        let count = (area.height / height) as usize + 2;
        let scroll = self.scroll;
        let content = self.rows.len() as f32 * height;
        let rows = self.rows.iter_mut().enumerate().skip(first).take(count);
        canvas.clipped(area, || {
            for (index, row) in rows {
                let y = area.y + index as f32 * height - scroll;
                let is_selected = match row.open {
                    Open::Chat { chat_id, at: None } => selected == Some(chat_id),
                    _ => false,
                };
                let place = Rect { y, height, ..area };
                paint_row(canvas, engine, images, theme, place, row, is_selected, today)?;
            }
            if content > area.height {
                let height = (area.height * area.height / content).max(28.0);
                let y = area.y + (area.height - height) * scroll / (content - area.height);
                let thumb = Rect { x: area.x + area.width - 5.0, y, width: 3.0, height };
                canvas.fill_rounded(thumb, 1.5, theme.line)?;
            }
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_row(
    canvas: &Canvas,
    engine: &TextEngine,
    images: &Images,
    theme: &Theme,
    area: Rect,
    row: &mut Row,
    selected: bool,
    today: Local,
) -> Result<()> {
    if row.labels.is_none() {
        row.labels = Some(make_labels(engine, row, area.width, today)?);
    }
    let Some(labels) = &row.labels else { return Ok(()) };
    if selected {
        let place = Rect { x: area.x + 4.0, y: area.y + 1.0, width: area.width - 11.0, height: area.height - 2.0 };
        canvas.fill_rounded(place, 10.0, theme.selected)?;
    }
    let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
    let target = &canvas.target;

    // The compact row moves both lines and the picture up a little.
    let is_dense = area.height < USUAL;
    let (side, up, low) = if is_dense { (34.0, 6.0, 11.0) } else { (TILE, 0.0, 0.0) };
    let tile = Rect { x: area.x + PADDING + (TILE - side) / 2.0, y: area.y + (area.height - side) / 2.0, width: side, height: side };
    avatar::paint(canvas, engine, images, &row.jid, &row.title, tile)?;

    let text_x = area.x + PADDING + TILE + 12.0;
    let right = area.x + area.width - PADDING;
    labels.title.draw(target, text_x, area.y + 9.0 - up, &ink);
    for (at, tint) in row.tints.iter().enumerate() {
        let dot = Rect { x: text_x + labels.title.width + 8.0 + at as f32 * 12.0, y: area.y + 16.0 - up, width: 9.0, height: 9.0 };
        canvas.fill_rounded(dot, 4.5, *tint)?;
    }
    labels.time.draw(target, right - labels.time.width, area.y + 12.0 - up, &muted);
    let mut preview_x = text_x;
    if let Some(you) = &labels.you {
        let tone = if row.is_draft { canvas.brush(theme.accent)? } else { muted.clone() };
        you.draw(target, text_x, area.y + 33.0 - low, &tone);
        preview_x += you.width + 5.0;
    }
    let tone = if row.is_live { canvas.brush(theme.accent)? } else { muted.clone() };
    labels.preview.draw(target, preview_x, area.y + 33.0 - low, &tone);
    if let Some(quiet) = &labels.quiet {
        quiet.draw(target, right - labels.time.width - quiet.width - 6.0, area.y + 11.0 - up, &muted);
    }
    if let Some(unread) = &labels.unread {
        let width = (unread.width + 12.0).max(20.0);
        let badge = Rect { x: right - width, y: area.y + 34.0 - low, width, height: 19.0 };
        canvas.fill_rounded(badge, 9.5, if row.muted { theme.selected } else { theme.accent })?;
        let x = badge.x + (width - unread.width) / 2.0;
        unread.draw(target, x, badge.y + 1.5, &canvas.brush(if row.muted { theme.ink } else { theme.on_accent })?);
    } else if row.pinned {
        let mark = Rect { x: right - 7.0, y: area.y + 41.0 - low, width: 7.0, height: 7.0 };
        canvas.fill_rounded(mark, 2.0, theme.accent)?;
    }
    Ok(())
}

fn make_labels(engine: &TextEngine, row: &Row, width: f32, today: Local) -> Result<Labels> {
    let time = if row.time == 0 { String::new() } else { clock::local(row.time).brief(today) };
    let time = engine.label(&time, Style::Small, 90.0)?;
    let unread = match row.unread {
        0 => None,
        count => Some(engine.label(&count.min(999).to_string(), Style::Small, 40.0)?),
    };
    let text_width = width - PADDING * 2.0 - TILE - 12.0;
    let you = match (row.is_draft, row.outgoing) {
        (true, _) => Some(engine.label("Draft:", Style::Body, 70.0)?),
        (false, true) => Some(engine.label("You:", Style::Body, 60.0)?),
        (false, false) => None,
    };
    let you_width = you.as_ref().map_or(0.0, |you| you.width + 5.0);
    let badge = if unread.is_some() || row.pinned { 38.0 } else { 0.0 };
    Ok(Labels {
        title: engine.label(&row.title, Style::Strong, text_width - time.width - 10.0 - if row.muted { 22.0 } else { 0.0 } - row.tints.len() as f32 * 12.0)?,
        quiet: if row.muted { Some(engine.label(icon::QUIET, Style::Icon, 24.0)?) } else { None },
        preview: engine.label(&row.preview, Style::Body, text_width - badge - you_width)?,
        you,
        time,
        unread,
    })
}

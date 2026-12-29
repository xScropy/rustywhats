//! The open chat. Only messages near the visible part keep a text layout.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use windows::core::Result;

use super::app::shown_text;
use super::avatar::{self, Tones};
use super::canvas::{Canvas, Rect};
use super::clock::{self, Local};
use super::images::{Images, Key, Pixels};
use super::emoji::Quick;
use super::emoji_art::EmojiArt;
use super::text::{Label, MessageText, Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::{Cursor, Kind, Message, Status};
use crate::text::links::first_web;
use crate::store::passing::{ONCE, ONCE_ON_PHONE};
use crate::text::{files, pages, parts};

const MARGIN: f32 = 28.0;
const GAP: f32 = 8.0;
const DENSE_GAP: f32 = 2.0;
const DAY: f32 = 38.0;
const FOOTER: f32 = 18.0;
const LINE: f32 = 22.0;
const QUOTE: f32 = 46.0;
/// Reactions hang over the bubble's lower edge.
const CHIP: f32 = 24.0;
const STRIP: f32 = 42.0;
const CELL: f32 = 42.0;
/// Sender's picture beside group messages, and the room it takes.
const FACE: f32 = 32.0;
const FACE_ROOM: f32 = 42.0;
/// A voice note: round button, then the wave.
const VOICE: f32 = 44.0;
const VOICE_WIDTH: f32 = 250.0;
/// A document: its ending on a tile, then name and size.
const FILE: f32 = 54.0;
const FILE_WIDTH: f32 = 270.0;
/// One option of a poll.
const OPTION: f32 = 44.0;
const CARD: f32 = 76.0;
const CARD_WIDTH: f32 = 330.0;
const WAVE_LEFT: f32 = 48.0;
/// Layouts kept beyond the visible ones, so small scrolls cost nothing.
const SPARE: usize = 40;

/// The voice note being played.
#[derive(Clone, Copy)]
pub struct Playing {
    pub message_id: i64,
    pub progress: f32,
    pub paused: bool,
    /// In percent.
    pub speed: u32,
}

/// What a click in the chat landed on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// The message that is answered.
    Quote { message_id: i64 },
    /// How fast the voice note plays.
    Speed { message_id: i64 },
    /// The button of a voice note.
    Voice { message_id: i64 },
    /// A point on its wave, from 0 to 1.
    Wave { message_id: i64, at: f32 },
    Photo { message_id: i64 },
    File { message_id: i64 },
    /// The card under a link, or a place on the map.
    Card { message_id: i64 },
    /// An option of a poll, by its place.
    Option { message_id: i64, index: usize },
    /// Buttons of the strip over the message under the mouse.
    React { message_id: i64 },
    Reply { message_id: i64 },
    /// One of the quick reactions, by its place in the row.
    Quick { message_id: i64, index: usize },
    /// A reaction below the message.
    Reaction { message_id: i64, index: usize },
    /// The person's picture or name.
    Sender { message_id: i64 },
    Message { message_id: i64 },
}

struct Item {
    message: Message,
    height: Option<f32>,
    view: Option<View>,
}

struct Bubble {
    message_id: i64,
    area: Rect,
    voice: Option<Rect>,
    photo: Option<Rect>,
    file: Option<Rect>,
    card: Option<Rect>,
    options: Vec<Rect>,
    speed: Option<Rect>,
    quote: Option<Rect>,
    sender: Option<Rect>,
    reactions: Vec<Rect>,
    /// Where its text starts, to find links.
    text: (f32, f32),
    outgoing: bool,
    deleted: bool,
}

/// The row of reactions over a message.
struct Strip {
    message_id: i64,
    area: Rect,
    /// How many reactions it offers.
    count: usize,
}

impl Strip {
    /// Half over the bubble's upper edge, so the mouse can reach it without
    /// crossing another message.
    fn over(bubble: &Bubble, area: Rect, count: usize) -> Self {
        let width = (count + 2) as f32 * CELL + 12.0;
        let place = bubble.area;
        let x = if bubble.outgoing { place.x + place.width - width } else { place.x };
        let x = x.clamp(area.x + 4.0, (area.x + area.width - width - 4.0).max(area.x + 4.0));
        let y = (place.y - STRIP + 12.0).max(area.y + 4.0);
        Self { message_id: bubble.message_id, area: Rect { x, y, width, height: STRIP }, count }
    }

    fn hit(&self, x: f32) -> Hit {
        let message_id = self.message_id;
        match ((x - self.area.x - 6.0).max(0.0) / CELL) as usize {
            index if index < self.count => Hit::Quick { message_id, index },
            index if index == self.count => Hit::React { message_id },
            _ => Hit::Reply { message_id },
        }
    }

    fn paint(&self, surface: &Surface, quick: &Quick) -> Result<()> {
        let Surface { canvas, engine, art, theme, .. } = *surface;
        let place = self.area;
        let edge = Rect { x: place.x - 1.0, y: place.y - 1.0, width: place.width + 2.0, height: place.height + 2.0 };
        canvas.fill_rounded(edge, 13.0, theme.line)?;
        canvas.fill_rounded(place, 12.0, theme.panel)?;
        let cell = |index: usize| Rect { x: place.x + 6.0 + index as f32 * CELL, width: CELL, ..place };
        for (index, emoji) in quick.iter().enumerate() {
            art.paint(canvas, engine, theme, emoji, cell(index))?;
        }
        for (at, symbol) in [icon::ADD, icon::REPLY].into_iter().enumerate() {
            let (cell, label) = (cell(quick.len() + at), engine.label(symbol, Style::Icon, CELL)?);
            label.draw(&canvas.target, cell.x + (CELL - label.width) / 2.0, cell.y + 11.0, &canvas.brush(theme.muted)?);
        }
        Ok(())
    }
}

struct View {
    day: Option<Label>,
    /// Who wrote it, in groups, when the writer changes.
    sender: Option<Label>,
    /// "Photo", "Voice message" and so on.
    kind: Option<Label>,
    quote: Option<(Label, Label)>,
    photo: Option<(f32, f32)>,
    /// A document's ending, name, and size with what a click does.
    file: Option<[Label; 3]>,
    /// A linked page's title, description and site.
    card: Option<[Label; 3]>,
    /// Each option of a poll with its count, and what they add up to.
    poll: Option<PollLabels>,
    reactions: Vec<Label>,
    text: MessageText,
    footer: Label,
}

#[derive(Default)]
pub struct Conversation {
    /// Reactions offered with one click.
    pub quick: Quick,
    pub art: EmojiArt,
    pub chat_id: Option<i64>,
    is_group: bool,
    items: Vec<Item>,
    /// Distance from the bottom of the newest loaded message to the bottom of
    /// the visible area. Older pages can load above without moving anything.
    offset: f32,
    max_text: f32,
    marked: Option<Marked>,
    /// Messages chosen to do something with all of them.
    pub chosen: Vec<i64>,
    first_visible: usize,
    pub has_older: bool,
    pub has_newer: bool,
    pub loading: bool,
    highlight: Option<i64>,
    /// Bubbles as last drawn, for clicks.
    bubbles: Vec<Bubble>,
    hover: Option<i64>,
    /// Shown once the mouse has rested on a message.
    strip: Option<Strip>,
    strip_wanted: bool,
    /// Moving stickers, each at its current picture.
    pub moving: HashMap<i64, Rc<Pixels>>,
    /// Messages whose file is being downloaded.
    busy: HashSet<i64>,
    /// How far files are, from 0 to 1, and in words.
    progress: HashMap<i64, (f32, String)>,
    tones: Tones,
    layout_time: std::time::Duration,
    dense: bool,
}

/// Marked words of one message.
#[derive(Clone, Copy)]
struct Marked {
    message_id: i64,
    from: (usize, u32),
    to: (usize, u32),
}

impl Conversation {
    /// Starts marking words where the mouse went down; whether it could.
    pub fn start_marking(&mut self, x: f32, y: f32) -> bool {
        self.marked = self.text_place(x, y, None).map(|(message_id, at)| Marked { message_id, from: at, to: at });
        self.marked.is_some()
    }

    /// Marks up to the mouse, which may have left the message.
    pub fn mark_to(&mut self, x: f32, y: f32) -> bool {
        let Some(marked) = self.marked else { return false };
        let Some((_, to)) = self.text_place(x, y, Some(marked.message_id)) else { return false };
        self.marked = Some(Marked { to, ..marked });
        to != marked.to
    }

    pub fn unmark(&mut self) -> bool {
        self.marked.take().is_some_and(|marked| marked.from != marked.to)
    }

    /// The marked words and their message.
    pub fn marked(&self) -> Option<(i64, String)> {
        let marked = self.marked.filter(|marked| marked.from != marked.to)?;
        let item = self.items.iter().find(|item| item.message.id == marked.message_id)?;
        let text = item.view.as_ref()?.text.marked_text(marked.from, marked.to);
        Some((marked.message_id, text)).filter(|(_, text)| !text.trim().is_empty())
    }

    /// Whether there are words under the mouse.
    pub fn is_over_text(&self, x: f32, y: f32) -> bool {
        self.text_place(x, y, None).is_some()
    }

    /// The place in the words under the mouse, or nearest to it in `of`.
    fn text_place(&self, x: f32, y: f32, of: Option<i64>) -> Option<(i64, (usize, u32))> {
        if of.is_none() && self.is_over_strip(x, y) {
            return None;
        }
        let bubble = self.bubbles.iter().find(|bubble| match of {
            Some(message_id) => bubble.message_id == message_id,
            None => bubble.area.contains(x, y) && !bubble.deleted,
        })?;
        let item = self.items.iter().find(|item| item.message.id == bubble.message_id)?;
        let text = &item.view.as_ref()?.text;
        let (x, y) = (x - bubble.text.0, y - bubble.text.1);
        let inside = (-8.0..text.width + 8.0).contains(&x) && (0.0..text.height).contains(&y);
        if of.is_none() && !inside {
            return None;
        }
        text.position_at(x, y).map(|at| (bubble.message_id, at))
    }

    pub fn take_layout_time(&mut self) -> std::time::Duration {
        std::mem::take(&mut self.layout_time)
    }

    pub fn open(&mut self, chat_id: i64, is_group: bool) {
        self.close();
        (self.chat_id, self.is_group, self.loading) = (Some(chat_id), is_group, true);
    }

    /// Forgets the chat, but not what is the same in every chat.
    pub fn close(&mut self) {
        let (quick, art) = (std::mem::take(&mut self.quick), std::mem::take(&mut self.art));
        *self = Self { max_text: self.max_text, dense: self.dense, quick, art, ..Self::default() };
    }

    /// After a change of the font or the spacing.
    pub fn lay_out_again(&mut self) {
        for item in &mut self.items {
            (item.height, item.view) = (None, None);
        }
    }

    /// Whether messages stand closer together.
    pub fn set_dense(&mut self, dense: bool) {
        if std::mem::replace(&mut self.dense, dense) != dense {
            self.lay_out_again();
        }
    }

    pub fn show(&mut self, messages: Vec<Message>, has_older: bool, has_newer: bool, at: Option<Cursor>) {
        self.items = messages.into_iter().map(Item::new).collect();
        (self.has_older, self.has_newer, self.loading) = (has_older, has_newer, false);
        self.offset = 0.0;
        self.highlight = at.map(|cursor| cursor.id);
    }

    pub fn prepend(&mut self, messages: Vec<Message>, has_older: bool) {
        (self.has_older, self.loading) = (has_older, false);
        // The old first message may lose its date heading.
        if let Some(first) = self.items.first_mut() {
            (first.height, first.view) = (None, None);
        }
        self.items.splice(0..0, messages.into_iter().map(Item::new));
    }

    /// Adds newer messages. Someone reading further up stays where they are.
    pub fn append(&mut self, engine: &TextEngine, messages: Vec<Message>, has_newer: bool) -> Result<()> {
        (self.has_newer, self.loading) = (has_newer, false);
        let known = self.items.len();
        let last = self.items.last().map(|item| item.message.cursor());
        let new = messages.into_iter().filter(|m| last.is_none_or(|last| (m.time, m.id) > (last.time, last.id)));
        self.items.extend(new.map(Item::new));
        if self.offset > 1.0 || has_newer {
            for index in known..self.items.len() {
                self.offset += self.height(engine, index)?;
            }
        }
        Ok(())
    }

    /// How many of the newest messages to fetch for [`refresh`](Self::refresh).
    pub fn refresh_size(&self, page: u32) -> u32 {
        (self.items.len() as u32 + page).min(300)
    }

    /// Replaces the newest messages after a change: new ones, late ones that
    /// belong further up, and new ticks. The visible part does not jump.
    pub fn refresh(&mut self, engine: &TextEngine, messages: Vec<Message>, more: bool) -> Result<()> {
        if self.has_newer || self.loading {
            return Ok(());
        }
        let Some(first) = messages.first().map(Message::cursor) else { return Ok(()) };
        let newest = self.newest();
        let is_older = |item: &Item| {
            let at = item.message.cursor();
            (at.time, at.id) < (first.time, first.id)
        };
        let keep = self.items.iter().take_while(|item| is_older(item)).count();
        if keep == 0 {
            self.has_older = more;
        }
        let mut old = self.items.split_off(keep).into_iter().peekable();
        for message in messages {
            while old.next_if(|item| item.message.id != message.id && {
                let at = item.message.cursor();
                (at.time, at.id) < (message.time, message.id)
            }).is_some() {}
            match old.next_if(|item| item.message.id == message.id) {
                Some(item) if item.message == message => self.items.push(item),
                _ => self.items.push(Item::new(message)),
            }
        }
        if self.offset > 1.0 && let Some(newest) = newest {
            for index in (0..self.items.len()).rev() {
                let at = self.items[index].message.cursor();
                if (at.time, at.id) <= (newest.time, newest.id) {
                    break;
                }
                self.offset += self.height(engine, index)?;
            }
        }
        Ok(())
    }

    /// Whether the newest messages are in view.
    pub fn at_end(&self) -> bool {
        !self.has_newer && self.offset < 40.0
    }

    pub fn message(&self, message_id: i64) -> Option<&Message> {
        self.items.iter().map(|item| &item.message).find(|message| message.id == message_id)
    }

    /// The voice message to play after this one: the next from others, if
    /// nothing else was said between.
    pub fn next_voice(&self, message_id: i64) -> Option<i64> {
        let at = self.items.iter().position(|item| item.message.id == message_id)?;
        let (ended, next) = (&self.items[at].message, &self.items.get(at + 1)?.message);
        let plays = next.kind == Kind::Voice && !next.deleted && next.media.once == 0;
        (plays && !ended.outgoing && !next.outgoing).then_some(next.id)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some(strip) = self.strip.as_ref().filter(|strip| strip.area.contains(x, y)) {
            return Some(strip.hit(x));
        }
        for bubble in &self.bubbles {
            let message_id = bubble.message_id;
            if let Some(index) = bubble.reactions.iter().position(|chip| chip.contains(x, y)) {
                return Some(Hit::Reaction { message_id, index });
            }
            if bubble.sender.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::Sender { message_id });
            }
            if bubble.file.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::File { message_id });
            }
            if bubble.card.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::Card { message_id });
            }
            if bubble.quote.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::Quote { message_id });
            }
            if bubble.speed.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::Speed { message_id });
            }
            if let Some(index) = bubble.options.iter().position(|place| place.contains(x, y)) {
                return Some(Hit::Option { message_id, index });
            }
            if bubble.photo.is_some_and(|place| place.contains(x, y)) {
                return Some(Hit::Photo { message_id });
            }
        }
        let bubble = self.bubbles.iter().find(|bubble| bubble.area.contains(x, y))?;
        let message_id = bubble.message_id;
        Some(match bubble.voice.filter(|voice| voice.contains(x, y)) {
            Some(voice) if x < voice.x + WAVE_LEFT => Hit::Voice { message_id },
            Some(voice) => {
                let at = (x - voice.x - WAVE_LEFT) / (voice.width - WAVE_LEFT);
                Hit::Wave { message_id, at: at.clamp(0.0, 1.0) }
            }
            None => Hit::Message { message_id },
        })
    }

    /// The address of a link in the message text at this point.
    pub fn link_at(&self, x: f32, y: f32) -> Option<String> {
        self.in_text(x, y, |text, x, y| text.link_at(x, y).map(str::to_owned))
    }

    /// The person mentioned at this point.
    pub fn name_at(&self, x: f32, y: f32) -> Option<String> {
        self.in_text(x, y, |text, x, y| text.name_at(x, y).map(str::to_owned))
    }

    fn in_text(&self, x: f32, y: f32, find: impl Fn(&MessageText, f32, f32) -> Option<String>) -> Option<String> {
        if self.strip.as_ref().is_some_and(|strip| strip.area.contains(x, y)) {
            return None;
        }
        let bubble = self.bubbles.iter().find(|bubble| bubble.area.contains(x, y))?;
        let item = self.items.iter().find(|item| item.message.id == bubble.message_id)?;
        let text = &item.view.as_ref()?.text;
        find(text, x - bubble.text.0, y - bubble.text.1)
    }

    /// Notes the message under the mouse; returns whether it changed. Moving
    /// onto the strip itself keeps it open.
    pub fn set_hover(&mut self, at: Option<(f32, f32)>) -> bool {
        if let (Some((x, y)), Some(strip)) = (at, &self.strip)
            && strip.area.contains(x, y)
        {
            return false;
        }
        let hover = at.and_then(|(x, y)| {
            let found = self.bubbles.iter().find(|bubble| bubble.area.contains(x, y) && !bubble.deleted);
            found.map(|bubble| bubble.message_id)
        });
        let changed = std::mem::replace(&mut self.hover, hover) != hover;
        if changed {
            self.strip = None;
            self.strip_wanted = false;
        }
        changed
    }

    /// The mouse has rested: offers the reactions. Returns whether to redraw.
    pub fn rest(&mut self) -> bool {
        let wanted = self.hover.is_some() && !self.strip_wanted;
        self.strip_wanted |= wanted;
        wanted
    }

    /// Shows or stops showing that a file is on its way.
    pub fn set_busy(&mut self, message_id: i64, busy: bool) {
        let changed = if busy { self.busy.insert(message_id) } else { self.busy.remove(&message_id) };
        if changed && let Some(item) = self.items.iter_mut().find(|item| item.message.id == message_id) {
            item.view = None;
        }
    }

    pub fn set_progress(&mut self, message_id: i64, progress: Option<(f32, String)>) {
        match progress {
            Some(progress) => drop(self.progress.insert(message_id, progress)),
            None => drop(self.progress.remove(&message_id)),
        }
    }

    /// Messages on screen whose file has not been downloaded.
    pub fn without_file(&self) -> Vec<(i64, Kind, u64)> {
        let shown = self.bubbles.iter().filter(|bubble| !bubble.deleted);
        let messages = shown.filter_map(|bubble| self.message(bubble.message_id));
        let missing = messages.filter(|message| message.file.is_none() && message.kind != Kind::Text && message.media.once == 0);
        missing.map(|message| (message.id, message.kind, message.media.size)).collect()
    }

    /// Stickers on screen that are here, the newest first.
    pub fn stickers_shown(&self) -> Vec<(i64, String)> {
        let shown = self.bubbles.iter().filter_map(|bubble| self.message(bubble.message_id));
        let shown = shown.filter(|message| message.kind == Kind::Sticker && !message.deleted);
        let mut shown: Vec<_> =
            shown.filter_map(|message| Some((message.time, message.id, message.file.clone()?))).collect();
        shown.sort_by_key(|(time, id, _)| std::cmp::Reverse((*time, *id)));
        shown.into_iter().map(|(_, id, file)| (id, file)).collect()
    }

    pub fn hovered(&self) -> Option<&Message> {
        self.hover.and_then(|id| self.message(id))
    }

    /// The newest message here of which this is so.
    pub fn last_where(&self, wanted: impl Fn(&Message) -> bool) -> Option<&Message> {
        self.items.iter().rev().map(|item| &item.message).find(|message| wanted(message))
    }

    /// The message whose line this is, beside its bubble as well.
    pub fn message_at(&self, y: f32) -> Option<i64> {
        let bubble = self.bubbles.iter().find(|bubble| (bubble.area.y..bubble.area.bottom() + GAP).contains(&y));
        bubble.map(|bubble| bubble.message_id)
    }

    pub fn is_over_strip(&self, x: f32, y: f32) -> bool {
        self.strip.as_ref().is_some_and(|strip| strip.area.contains(x, y))
    }

    /// The message nearest the middle of the screen.
    pub fn in_middle(&self, area: Rect) -> Option<Cursor> {
        let middle = area.y + area.height / 2.0;
        let away = |bubble: &&Bubble| ((bubble.area.y + bubble.area.height / 2.0 - middle).abs() * 10.0) as i64;
        let bubble = self.bubbles.iter().min_by_key(away)?;
        self.message(bubble.message_id).map(Message::cursor)
    }

    pub fn oldest(&self) -> Option<Cursor> {
        self.items.first().map(|item| item.message.cursor())
    }

    pub fn newest(&self) -> Option<Cursor> {
        self.items.last().map(|item| item.message.cursor())
    }

    pub fn scroll_by(&mut self, delta: f32) {
        self.offset = (self.offset - delta).max(0.0);
    }

    pub fn wants_older(&self) -> bool {
        self.has_older && !self.loading && self.first_visible < 25
    }

    pub fn wants_newer(&self) -> bool {
        self.has_newer && !self.loading && self.offset < 600.0
    }

    /// Scrolls so the highlighted search match sits in the middle.
    pub fn reveal_highlight(&mut self, engine: &TextEngine, area: Rect) -> Result<()> {
        self.fit(area);
        let Some(at) = self.items.iter().position(|item| Some(item.message.id) == self.highlight) else {
            return Ok(());
        };
        let mut below = 0.0;
        for index in at + 1..self.items.len() {
            below += self.height(engine, index)?;
        }
        self.offset = (below - area.height / 2.0).max(0.0);
        Ok(())
    }

    fn fit(&mut self, area: Rect) {
        let max_text = (area.width * 0.72 - 24.0).clamp(120.0, 560.0).floor();
        if self.max_text != max_text {
            self.max_text = max_text;
            for item in &mut self.items {
                (item.height, item.view) = (None, None);
            }
        }
    }

    fn height(&mut self, engine: &TextEngine, index: usize) -> Result<f32> {
        if let Some(height) = self.items[index].height {
            return Ok(height);
        }
        self.lay_out(engine, index, clock::local(clock::now()))?;
        Ok(self.items[index].height.unwrap_or(0.0))
    }

    fn lay_out(&mut self, engine: &TextEngine, index: usize, today: Local) -> Result<()> {
        let started = std::time::Instant::now();
        let sent = clock::local(self.items[index].message.time);
        let new_day = index
            .checked_sub(1)
            .is_none_or(|before| !clock::local(self.items[before].message.time).same_day(sent));
        let same_writer = !new_day
            && index.checked_sub(1).is_some_and(|before| {
                self.items[before].message.sender == self.items[index].message.sender
            });
        let named = self.is_group && !same_writer;
        let item = &mut self.items[index];
        let sender = match named && !item.message.outgoing {
            true => Some(engine.label(&item.message.sender_name, Style::Strong, self.max_text)?),
            false => None,
        };
        let kind = match item.message.kind {
            Kind::Text | Kind::Voice | Kind::Photo | Kind::Sticker | Kind::File | Kind::Video => None,
            Kind::Event => Some(engine.label(&event_time(&item.message.media.extra, today), Style::Small, self.max_text)?),
            Kind::Poll if item.message.poll.as_ref().is_some_and(|poll| poll.right.is_some()) => Some(engine.label("Quiz", Style::Body, 100.0)?),
            kind => Some(engine.label(kind.label(), Style::Body, self.max_text)?),
        };
        let day = match new_day {
            true => Some(engine.label(&sent.day(today), Style::Small, 300.0)?),
            false => None,
        };
        let mut footer = String::new();
        if matches!(item.message.kind, Kind::Voice | Kind::Video) && item.message.media.seconds > 0 {
            footer = format!("{}  ·  ", clock::length(item.message.media.seconds));
        }
        footer += &sent.time();
        if item.message.outgoing {
            footer += match item.message.status {
                Status::Failed => "  ·  not sent",
                Status::Waiting => "  ·  waiting",
                Status::Sent => "  ·  sent",
                Status::Delivered => "  ·  delivered",
                Status::Read => "  ·  read",
            };
        }
        if item.message.forwarded {
            footer = format!("forwarded  ·  {footer}");
        }
        if item.message.remind_at > 0 {
            let at = clock::local(item.message.remind_at);
            let day = if at.same_day(today) { String::new() } else { format!("{} ", at.brief(today)) };
            footer = format!("reminder {day}{}  ·  {footer}", at.time());
        }
        if !item.message.labels.is_empty() {
            let names: Vec<&str> = item.message.labels.iter().map(|label| label.name.as_str()).collect();
            footer = format!("{}  ·  {footer}", names.join(", "));
        }
        if item.message.starred {
            footer = format!("★  ·  {footer}");
        }
        if item.message.edited {
            footer = format!("edited  ·  {footer}");
        }
        let quote = match &item.message.quote {
            Some(quote) => {
                let room = self.max_text.min(360.0);
                let line = quote.text.replace('\n', " ");
                Some((engine.label(&quote.sender_name, Style::Small, room)?, engine.label(&line, Style::Small, room)?))
            }
            None => None,
        };
        let media = &item.message.media;
        let once = item.message.media.once > 0;
        let photo = match item.message.kind {
            _ if once || item.message.deleted => None,
            Kind::Photo | Kind::Video => Some(photo_size(media.width, media.height, 300.0_f32.min(self.max_text))),
            Kind::Sticker => Some(photo_size(media.width, media.height, 150.0)),
            _ => None,
        };
        let file = match item.message.kind {
            _ if item.message.deleted => None,
            _ if once => Some(once_labels(engine, &item.message)?),
            Kind::Contact => Some(contact_labels(engine, &item.message)?),
            Kind::File => Some(file_labels(engine, &item.message, self.busy.contains(&item.message.id))?),
            _ => None,
        };
        let card = card_labels(engine, &item.message)?;
        let poll = poll_labels(engine, &item.message)?;
        let poll_height = poll.as_ref().map_or(0.0, |(options, _)| poll_height(options.len()));
        let mut reactions = Vec::new();
        for reaction in item.message.reactions.iter().take(6) {
            let text = match reaction.count {
                1 => reaction.emoji.clone(),
                count => format!("{} {count}", reaction.emoji),
            };
            reactions.push(engine.label(&text, Style::Small, 80.0)?);
        }
        // A caption stays as wide as its photo.
        let max_text = photo.map_or(self.max_text, |(width, _)| width.max(200.0));
        // Earlier versions stored a document's name as its text.
        let is_name = item.message.kind == Kind::File && item.message.text == item.message.media.name;
        // Said by the tile or the map already.
        let is_said = matches!(item.message.kind, Kind::Contact | Kind::Location) || once;
        let shown = if (is_name || is_said) && !item.message.deleted { "" } else { shown_text(&item.message) };
        let mut text = engine.layout_with(shown, &item.message.mentions, max_text)?;
        if shown.is_empty() {
            text.height = 0.0;
        }
        let voice = if item.message.kind == Kind::Voice { VOICE } else { 0.0 };
        let lines = LINE * (usize::from(sender.is_some()) + usize::from(kind.is_some())) as f32
            + if quote.is_some() { QUOTE } else { 0.0 }
            + photo.map_or(0.0, |(_, height)| height + 6.0)
            + if file.is_some() { FILE } else { 0.0 }
            + if card.is_some() { CARD } else { 0.0 }
            + poll_height
            + if reactions.is_empty() { 0.0 } else { CHIP - 6.0 };
        let footer = engine.label(&footer, Style::Small, 280.0)?;
        let heading = if day.is_some() { DAY } else { 0.0 };
        item.height = Some(heading + lines + voice + text.height + FOOTER + 14.0 + if self.dense { DENSE_GAP } else { GAP });
        item.view = Some(View { day, sender, kind, quote, photo, file, card, poll, reactions, text, footer });
        self.layout_time += started.elapsed();
        Ok(())
    }

    pub fn paint(
        &mut self,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
        playing: Option<Playing>,
    ) -> Result<()> {
        self.fit(area);
        self.bubbles.clear();
        let today = clock::local(clock::now());
        let visible = self.find_visible(engine, area)?;
        let Some((first, mut bottom)) = visible.first().zip(visible.last()).map(|(a, b)| (a.0, b.1)) else {
            return Ok(());
        };
        self.first_visible = first;
        let last = first + visible.len() - 1;
        for index in first..=last {
            if self.items[index].view.is_none() {
                self.lay_out(engine, index, today)?;
            }
        }
        let mut bubbles = Vec::with_capacity(visible.len());
        let tones: Vec<usize> = (first..=last)
            .map(|index| match self.is_group {
                true => self.tones.of(&self.items[index].message.sender),
                false => 0,
            })
            .collect();
        let hover = self.hover.filter(|_| self.strip_wanted);
        let mut strip = None;
        let surface = Surface { canvas, engine, images, art: &self.art, theme, area, is_group: self.is_group, moving: &self.moving, progress: &self.progress };
        canvas.clipped(area, || {
            for index in (first..=last).rev() {
                let item = &self.items[index];
                let top = bottom - item.height.unwrap_or(0.0);
                let playing = playing.filter(|playing| playing.message_id == item.message.id);
                let highlight = self.highlight == Some(item.message.id) || self.chosen.contains(&item.message.id);
                let marked = self.marked.filter(|marked| marked.message_id == item.message.id);
                let marked = marked.map(|marked| (marked.from, marked.to));
                bubbles.extend(paint_item(&surface, item, top, highlight, playing, tones[index - first], marked)?);
                bottom = top;
            }
            // Last, so it lies over the message above.
            if let Some(bubble) = bubbles.iter().find(|bubble| Some(bubble.message_id) == hover) {
                let over = Strip::over(bubble, area, self.quick.len());
                over.paint(&surface, &self.quick)?;
                strip = Some(over);
            }
            Ok(())
        })?;
        self.strip = strip;
        self.bubbles = bubbles;
        for (index, item) in self.items.iter_mut().enumerate() {
            if index + SPARE < first || index > last + SPARE {
                item.view = None;
            }
        }
        Ok(())
    }

    /// Visible messages, oldest first, each with its bottom edge.
    fn find_visible(&mut self, engine: &TextEngine, area: Rect) -> Result<Vec<(usize, f32)>> {
        // A second pass is needed only when scrolled past the first message.
        for _ in 0..2 {
            let mut visible = Vec::new();
            let mut bottom = area.bottom() - 10.0 + self.offset;
            let mut index = self.items.len();
            while index > 0 && bottom > area.y {
                index -= 1;
                let top = bottom - self.height(engine, index)?;
                if top < area.bottom() {
                    visible.push((index, bottom));
                }
                bottom = top;
            }
            let overshoot = bottom - (area.y + 10.0);
            if index == 0 && overshoot > 0.5 && self.offset > 0.0 {
                self.offset = (self.offset - overshoot).max(0.0);
                continue;
            }
            visible.reverse();
            return Ok(visible);
        }
        Ok(Vec::new())
    }
}

impl Item {
    fn new(message: Message) -> Self {
        Self { message, height: None, view: None }
    }
}

/// What every message is drawn with.
struct Surface<'a> {
    canvas: &'a Canvas,
    engine: &'a TextEngine,
    images: &'a Images,
    art: &'a EmojiArt,
    theme: &'a Theme,
    area: Rect,
    is_group: bool,
    moving: &'a HashMap<i64, Rc<Pixels>>,
    progress: &'a HashMap<i64, (f32, String)>,
}

fn paint_item(
    surface: &Surface,
    item: &Item,
    mut y: f32,
    highlight: bool,
    playing: Option<Playing>,
    tone: usize,
    marked: Option<((usize, u32), (usize, u32))>,
) -> Result<Option<Bubble>> {
    let Surface { canvas, engine, images, theme, area, is_group, .. } = *surface;
    let Some(view) = &item.view else { return Ok(None) };
    let message = &item.message;
    let is_voice = message.kind == Kind::Voice;
    let soft = if message.outgoing { theme.mine_muted } else { theme.muted };
    let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(soft)?);
    if let Some(day) = &view.day {
        let pill = Rect { x: area.x + (area.width - day.width) / 2.0 - 12.0, y: y + 6.0, width: day.width + 24.0, height: 25.0 };
        canvas.fill_rounded(pill, 10.0, theme.panel)?;
        day.draw(&canvas.target, pill.x + 12.0, y + 9.0, &muted);
        y += DAY;
    }
    let name_tone = avatar::name_color(tone, theme);
    let heads = [(&view.sender, name_tone), (&view.kind, soft)];
    let heads: Vec<_> = heads.into_iter().filter_map(|(label, tone)| Some((label.as_ref()?, tone))).collect();
    let widest = heads.iter().map(|(label, _)| label.width).fold(view.footer.width, f32::max);
    let quote_width = view.quote.as_ref().map_or(0.0, |(name, text)| name.width.max(text.width) + 20.0);
    let content = if is_voice { VOICE_WIDTH } else { view.text.width };
    let photo_width = view.photo.map_or(0.0, |(width, _)| width);
    let file_width = if view.file.is_some() { FILE_WIDTH } else { 0.0 };
    let card_width = if view.card.is_some() { CARD_WIDTH } else { 0.0 };
    let width = content.max(widest).max(quote_width).max(photo_width).max(file_width).max(card_width) + 24.0;
    let width = if view.poll.is_some() { width.max(CARD_WIDTH + 24.0) } else { width };
    // Beside another chat there may be less room than a card would like.
    let width = width.min(area.width - MARGIN - if is_group && !message.outgoing { MARGIN - 6.0 + FACE_ROOM } else { MARGIN });
    let voice_height = if is_voice { VOICE } else { 0.0 };
    let quote_height = if view.quote.is_some() { QUOTE } else { 0.0 };
    let photo_height = view.photo.map_or(0.0, |(_, height)| height + 6.0);
    let card_height = if view.card.is_some() { CARD } else { 0.0 };
    let file_height = if view.file.is_some() { FILE } else { 0.0 };
    let poll_height = view.poll.as_ref().map_or(0.0, |(options, _)| poll_height(options.len()));
    let height = heads.len() as f32 * LINE + poll_height + quote_height + photo_height + file_height + card_height + voice_height + view.text.height + FOOTER + 14.0;
    let x = if message.outgoing {
        area.x + area.width - MARGIN - width
    } else if is_group {
        area.x + MARGIN - 6.0 + FACE_ROOM
    } else {
        area.x + MARGIN
    };
    let sender = view.sender.is_some().then_some(Rect { x: area.x + MARGIN - 6.0, y, width: FACE, height: FACE });
    if let Some(face) = sender {
        avatar::paint(canvas, engine, images, &message.sender, &message.sender_name, face)?;
    }
    let bubble = Rect { x, y, width, height };
    if highlight {
        let ring = Rect { x: x - 2.0, y: y - 2.0, width: width + 4.0, height: height + 4.0 };
        canvas.fill_rounded(ring, 14.0, theme.accent)?;
    }
    // A sticker stands on its own, without a bubble.
    if message.kind != Kind::Sticker || message.deleted {
        canvas.fill_rounded(bubble, 12.0, if message.outgoing { theme.mine } else { theme.theirs })?;
    }
    for (label, tone) in heads {
        label.draw(&canvas.target, x + 12.0, y + 6.0, &canvas.brush(tone)?);
        y += LINE;
    }
    let mut quote = None;
    if let Some((name, text)) = &view.quote {
        let place = Rect { x: x + 12.0, y: y + 8.0, width: width - 24.0, height: QUOTE - 6.0 };
        canvas.fill_rounded(place, 8.0, if message.outgoing { theme.quote_mine } else { theme.quote_theirs })?;
        let tone = if message.outgoing { theme.quote_name } else { theme.accent };
        canvas.fill_rounded(Rect { width: 3.0, ..place }, 1.5, tone)?;
        name.draw(&canvas.target, place.x + 12.0, place.y + 3.0, &canvas.brush(tone)?);
        text.draw(&canvas.target, place.x + 12.0, place.y + 20.0, &muted);
        quote = Some(place);
        y += QUOTE;
    }
    let mut photo = None;
    if let Some((photo_width, photo_height)) = view.photo {
        let place = Rect { x: x + 12.0, y: y + 10.0, width: photo_width, height: photo_height };
        paint_photo(surface, message, place)?;
        photo = Some(place);
        y += photo_height + 6.0;
    }
    let mut file = None;
    if let Some([ending, name, detail]) = &view.file {
        let place = Rect { x: x + 12.0, y: y + 8.0, width: width - 24.0, height: FILE - 8.0 };
        canvas.fill_rounded(place, 7.0, if message.outgoing { theme.quote_mine } else { theme.quote_theirs })?;
        let tile = Rect { x: place.x + 6.0, y: place.y + 5.0, width: 36.0, height: 36.0 };
        canvas.fill_rounded(tile, 7.0, theme.accent)?;
        ending.draw(&canvas.target, tile.x + (tile.width - ending.width) / 2.0, tile.y + 10.0, &canvas.brush(theme.on_accent)?);
        name.draw(&canvas.target, place.x + 52.0, place.y + 3.0, &ink);
        match surface.progress.get(&message.id) {
            Some((part, words)) => {
                engine.label(words, Style::Small, place.width - 60.0)?.draw(&canvas.target, place.x + 52.0, place.y + 23.0, &muted);
                paint_bar(canvas, theme, Rect { x: place.x + 52.0, y: place.bottom() - 6.0, width: place.width - 60.0, height: 4.0 }, *part)?;
            }
            None => detail.draw(&canvas.target, place.x + 52.0, place.y + 25.0, &muted),
        }
        file = Some(place);
        y += FILE;
    }
    let mut card = None;
    if let Some([title, detail, site]) = &view.card {
        let place = Rect { x: x + 12.0, y: y + 8.0, width: width - 24.0, height: CARD - 10.0 };
        canvas.fill_rounded(place, 7.0, if message.outgoing { theme.quote_mine } else { theme.quote_theirs })?;
        let picture = if message.has_thumb { images.get(&Key::Preview(message.id)) } else { None };
        let mut left = place.x + 12.0;
        if let Some(picture) = picture {
            canvas.picture(Rect { x: place.x + 6.0, y: place.y + 6.0, width: 54.0, height: 54.0 }, 6.0, picture)?;
            left = place.x + 70.0;
        }
        title.draw(&canvas.target, left, place.y + 3.0, &ink);
        detail.draw(&canvas.target, left, place.y + 25.0, &muted);
        site.draw(&canvas.target, left, place.y + 43.0, &canvas.brush(if message.outgoing { theme.quote_name } else { theme.accent })?);
        card = Some(place);
        y += CARD;
    }
    let mut voice = None;
    if is_voice {
        let place = Rect { x: x + 12.0, y: y + 4.0, width: width - 24.0, height: VOICE };
        paint_voice(canvas, engine, theme, item, place, playing)?;
        voice = Some(place);
        y += VOICE;
    }
    // A short Arabic reply still sits at the right edge of a wider bubble.
    let text_x = if view.text.starts_right { x + width - 12.0 - view.text.width } else { x + 12.0 };
    let text = (text_x, y + 6.0);
    for name in view.text.names() {
        for [left, top, width, height] in &name.boxes {
            let pill = Rect { x: text.0 + left - 2.0, y: text.1 + top + 1.0, width: width + 4.0, height: height - 2.0 };
            canvas.fill_rounded(pill, 5.0, if name.is_me { theme.mention_me } else { theme.mention })?;
        }
    }
    if let Some((from, to)) = marked {
        for [left, top, width, height] in view.text.marked_boxes(from, to) {
            let place = Rect { x: text.0 + left, y: text.1 + top, width, height };
            canvas.fill(place, if theme.dark { 0x3D6C9C } else { 0x9CC7F2 })?;
        }
    }
    view.text.draw(&canvas.target, text.0, text.1, if message.deleted { &muted } else { &ink });
    let mut options = Vec::new();
    let mut below = y + 8.0 + view.text.height;
    if let (Some((labels, total)), Some(poll)) = (&view.poll, &message.poll) {
        for ((name, count), option) in labels.iter().zip(&poll.options) {
            let place = Rect { x: x + 12.0, y: below + 4.0, width: width - 24.0, height: OPTION - 6.0 };
            canvas.fill_rounded(place, 8.0, if message.outgoing { theme.quote_mine } else { theme.quote_theirs })?;
            let mark = Rect { x: place.x + 10.0, y: place.y + 8.0, width: 18.0, height: 18.0 };
            canvas.fill_rounded(mark, 6.0, if option.mine { theme.accent } else { theme.line })?;
            if option.mine {
                let tick = engine.label("✓", Style::Small, 18.0)?;
                tick.draw(&canvas.target, mark.x + (18.0 - tick.width) / 2.0, mark.y + 1.0, &canvas.brush(theme.on_accent)?);
            }
            name.draw(&canvas.target, place.x + 38.0, place.y + 6.0, &ink);
            count.draw(&canvas.target, place.x + place.width - count.width - 10.0, place.y + 8.0, &muted);
            let bar = Rect { x: place.x + 38.0, y: place.bottom() - 7.0, width: place.width - 48.0, height: 3.0 };
            canvas.fill_rounded(bar, 1.5, theme.line)?;
            if option.votes > 0 {
                let share = option.votes as f32 / poll.voters.max(1) as f32;
                canvas.fill_rounded(Rect { width: bar.width * share.min(1.0), ..bar }, 1.5, theme.accent)?;
            }
            options.push(place);
            below += OPTION;
        }
        total.draw(&canvas.target, x + 14.0, below + 5.0, &muted);
        below += LINE;
    }
    let mut speed = None;
    if let Some(playing) = playing.filter(|_| is_voice) {
        let place = Rect { x: x + 12.0, y: below - 1.0, width: 44.0, height: 20.0 };
        canvas.fill_rounded(place, 7.0, if playing.speed > 100 { theme.accent } else { theme.selected })?;
        let text = match playing.speed {
            150 => "1.5×",
            200 => "2×",
            _ => "1×",
        };
        let label = engine.label(text, Style::Small, 40.0)?;
        let tone = canvas.brush(if playing.speed > 100 { theme.on_accent } else { theme.ink })?;
        label.draw(&canvas.target, place.x + (44.0 - label.width) / 2.0, place.y + 1.5, &tone);
        speed = Some(place);
    }
    view.footer.draw(&canvas.target, x + width - 12.0 - view.footer.width, below, &muted);

    let mut reactions = Vec::with_capacity(view.reactions.len());
    let mut chip_x = x + 8.0;
    for (label, reaction) in view.reactions.iter().zip(&message.reactions) {
        let chip = Rect { x: chip_x, y: bubble.bottom() - 6.0, width: label.width + 14.0, height: CHIP - 2.0 };
        let edge = Rect { x: chip.x - 1.0, y: chip.y - 1.0, width: chip.width + 2.0, height: chip.height + 2.0 };
        canvas.fill_rounded(edge, 9.0, if reaction.mine { theme.accent } else { theme.page })?;
        canvas.fill_rounded(chip, 8.0, theme.selected)?;
        label.draw(&canvas.target, chip.x + 7.0, chip.y + 3.0, &ink);
        reactions.push(chip);
        chip_x += chip.width + 5.0;
    }

    Ok(Some(Bubble { message_id: message.id, area: bubble, voice, photo, file, card, options, speed, quote, sender, reactions, text, outgoing: message.outgoing, deleted: message.deleted }))
}

type PollLabels = (Vec<(Label, Label)>, Label);

fn poll_height(options: usize) -> f32 {
    options as f32 * OPTION + LINE
}

/// When an event is, on its bubble.
fn event_time(extra: &str, today: clock::Local) -> String {
    let Some((start, end, off)) = parts::event(extra) else { return "Event".into() };
    if off {
        return "This event was called off".into();
    }
    let (from, to) = (clock::local(start), clock::local(end));
    let mut text = format!("Event  ·  {}, {}", from.day(today), from.time());
    if end > start {
        text += &if from.same_day(to) { format!(" to {}", to.time()) } else { format!(" to {}, {}", to.day(today), to.time()) };
    }
    text
}

fn poll_labels(engine: &TextEngine, message: &Message) -> Result<Option<PollLabels>> {
    let Some(poll) = message.poll.as_ref().filter(|_| !message.deleted) else { return Ok(None) };
    let mut options = Vec::with_capacity(poll.options.len());
    // The right answer shows once there is nothing left to guess.
    let is_known = message.outgoing || poll.options.iter().any(|option| option.mine);
    for (at, option) in poll.options.iter().enumerate() {
        let mark = match poll.right.filter(|_| is_known) {
            Some(right) if right == at => "  ✅",
            Some(_) if option.mine => "  ❌",
            _ => "",
        };
        let count = engine.label(&option.votes.to_string(), Style::Small, 40.0)?;
        options.push((engine.label(&format!("{}{mark}", option.text), Style::Body, CARD_WIDTH - 90.0)?, count));
    }
    let voters = if poll.voters == 1 { "1 vote".into() } else { format!("{} votes", poll.voters) };
    let how = if message.kind == Kind::Event { "Will you come?" } else if poll.most == 1 { "Choose one" } else { "Choose any" };
    Ok(Some((options, engine.label(&format!("{how}  ·  {voters}"), Style::Small, 200.0)?)))
}

fn tile(engine: &TextEngine, mark: &str, name: &str, detail: &str) -> Result<[Label; 3]> {
    Ok([
        engine.label(mark, Style::Small, 36.0)?,
        engine.label(name, Style::Body, FILE_WIDTH - 62.0)?,
        engine.label(detail, Style::Small, FILE_WIDTH - 62.0)?,
    ])
}

fn once_labels(engine: &TextEngine, message: &Message) -> Result<[Label; 3]> {
    let name = match message.kind {
        Kind::Video => "Video to see once",
        Kind::Voice | Kind::Audio => "Voice message to hear once",
        _ => "Photo to see once",
    };
    let detail = match message.media.once {
        _ if message.outgoing => "Sent",
        ONCE => "Click to open. It opens one time",
        ONCE_ON_PHONE => "WhatsApp opens this on your phone only",
        _ => "Opened",
    };
    tile(engine, "1", name, detail)
}

fn contact_labels(engine: &TextEngine, message: &Message) -> Result<[Label; 3]> {
    let cards = parts::cards(&message.media.extra);
    let mark = cards.first().and_then(|card| card.name.chars().next()).unwrap_or('#').to_string();
    let (name, detail) = match &cards[..] {
        [card] if card.jid.is_empty() => (card.name.clone(), format!("{}  ·  not on WhatsApp", card.number)),
        [card] => (card.name.clone(), format!("{}  ·  Message", card.number)),
        [first, ..] => (first.name.clone(), format!("and {} more. Click to choose", cards.len() - 1)),
        [] => ("Contact".into(), String::new()),
    };
    tile(engine, &mark, &name, &detail)
}

fn card_labels(engine: &TextEngine, message: &Message) -> Result<Option<[Label; 3]>> {
    let media = &message.media;
    if message.kind == Kind::Location && !message.deleted {
        let room = CARD_WIDTH - if message.has_thumb { 82.0 } else { 24.0 };
        return Ok(Some([
            engine.label(&media.title, Style::Strong, room)?,
            engine.label(&media.detail, Style::Small, room)?,
            engine.label("Open the map", Style::Small, room)?,
        ]));
    }
    if message.kind != Kind::Text || media.title.is_empty() || message.deleted {
        return Ok(None);
    }
    let address = first_web(&message.text).map(|link| link.address).unwrap_or_default();
    let room = CARD_WIDTH - if message.has_thumb { 82.0 } else { 24.0 };
    Ok(Some([
        engine.label(&media.title, Style::Strong, room)?,
        engine.label(&media.detail, Style::Small, room)?,
        engine.label(pages::host(&address), Style::Small, room)?,
    ]))
}

fn file_labels(engine: &TextEngine, message: &Message, busy: bool) -> Result<[Label; 3]> {
    let name = &message.media.name;
    let ending = files::extension(name).to_uppercase();
    let ending = if ending.is_empty() { "FILE" } else { &ending[..ending.len().min(4)] };
    let action = match (busy, message.file.is_some(), files::is_program(name)) {
        (true, ..) => "Downloading…",
        (_, true, false) => "Open",
        (_, _, true) => "Program: save only",
        _ => "Download and open",
    };
    let detail = format!("{}  ·  {action}", files::size_text(message.media.size));
    Ok([
        engine.label(ending, Style::Small, 36.0)?,
        engine.label(
            &if name.is_empty() { "Document".into() } else { files::shown_name(name) },
            Style::Body,
            FILE_WIDTH - 62.0,
        )?,
        engine.label(&detail, Style::Small, FILE_WIDTH - 62.0)?,
    ])
}

/// Fits a photo into a square of `longest`, but never too thin to click.
fn photo_size(width: u32, height: u32, longest: f32) -> (f32, f32) {
    if width == 0 || height == 0 {
        return (longest * 0.8, longest * 0.6);
    }
    let scale = longest / width.max(height) as f32;
    let side = |length: u32| (length as f32 * scale).max(longest * 0.35).round();
    (side(width), side(height))
}

fn paint_photo(surface: &Surface, message: &Message, place: Rect) -> Result<()> {
    let Surface { canvas, engine, images, theme, moving, .. } = *surface;
    if message.kind == Kind::Sticker {
        let still = || images.sticker(message.id, message.file.as_deref());
        match moving.get(&message.id).map(|frame| &**frame).or_else(still) {
            Some(picture) => canvas.picture(place.fit(picture.width, picture.height), 0.0, picture)?,
            None => canvas.fill_rounded(place, 14.0, theme.selected)?,
        }
        if message.media.seconds > 0 {
            // This one speaks when it is clicked.
            let mark = Rect { x: place.x + place.width - 30.0, y: place.y, width: 30.0, height: 30.0 };
            canvas.fill_rounded(mark, 10.0, theme.accent)?;
            let symbol = engine.label(icon::SOUND, Style::Icon, 30.0)?;
            symbol.draw(&canvas.target, mark.x + (30.0 - symbol.width) / 2.0, mark.y + 6.0, &canvas.brush(theme.on_accent)?);
        }
        return Ok(());
    }
    let is_video = message.kind == Kind::Video;
    let full = message.file.as_ref().filter(|_| !is_video).and_then(|_| images.get(&Key::Photo(message.id)));
    let shown = match full {
        Some(photo) => Some(photo),
        None if message.has_thumb => images.get(&Key::Preview(message.id)),
        None => None,
    };
    match shown {
        Some(picture) => canvas.picture(place, 5.0, picture)?,
        None => canvas.fill_rounded(place, 5.0, theme.selected)?,
    }
    let (x, y) = (place.x + place.width / 2.0, place.y + place.height / 2.0);
    if let Some((part, words)) = surface.progress.get(&message.id) {
        // How far it is, in place of the mark that starts it.
        let words = engine.label(words, Style::Small, place.width - 24.0)?;
        let width = (words.width + 24.0).max(110.0).min(place.width);
        let badge = Rect { x: x - width / 2.0, y: y - 20.0, width, height: 40.0 };
        canvas.fill_rounded(badge, 12.0, 0x0B0F15)?;
        words.draw(&canvas.target, x - words.width / 2.0, badge.y + 5.0, &canvas.brush(0xFFFFFF)?);
        return paint_bar(canvas, theme, Rect { x: badge.x + 12.0, y: badge.bottom() - 11.0, width: badge.width - 24.0, height: 5.0 }, *part);
    }
    if is_video {
        // A video always says so, here or not yet.
        paint_play(canvas, engine, theme, place)?;
        let mut words = clock::length(message.media.seconds);
        if message.file.is_none() && message.media.size > 0 {
            words = format!("{words}  ·  {}", files::size_text(message.media.size));
        }
        let words = engine.label(&words, Style::Small, place.width - 50.0)?;
        let badge = Rect { x: place.x + 8.0, y: place.bottom() - 30.0, width: words.width + 38.0, height: 22.0 };
        canvas.fill_rounded(badge, 7.0, 0x0B0F15)?;
        let light = canvas.brush(0xFFFFFF)?;
        engine.label(icon::VIDEO, Style::Icon, 24.0)?.draw(&canvas.target, badge.x + 7.0, badge.y + 2.0, &light);
        words.draw(&canvas.target, badge.x + 30.0, badge.y + 2.0, &light);
    } else if message.file.is_none() {
        canvas.fill_rounded(Rect { x: x - 19.0, y: y - 19.0, width: 38.0, height: 38.0 }, 11.0, theme.accent)?;
        let symbol = engine.label(icon::DOWNLOAD, Style::Icon, 30.0)?;
        symbol.draw(&canvas.target, x - symbol.width / 2.0, y - 9.0, &canvas.brush(theme.on_accent)?);
    }
    Ok(())
}

fn paint_bar(canvas: &Canvas, theme: &Theme, bar: Rect, part: f32) -> Result<()> {
    canvas.fill_rounded(bar, bar.height / 2.0, theme.line)?;
    canvas.fill_rounded(Rect { width: (bar.width * part.clamp(0.0, 1.0)).max(bar.height), ..bar }, bar.height / 2.0, theme.accent)
}

/// The mark every video carries in its middle.
pub fn paint_play(canvas: &Canvas, engine: &TextEngine, theme: &Theme, place: Rect) -> Result<()> {
    let side = (place.width.min(place.height) * 0.42).clamp(30.0, 58.0);
    let (x, y) = (place.x + (place.width - side) / 2.0, place.y + (place.height - side) / 2.0);
    canvas.fill_rounded(Rect { x: x - 3.0, y: y - 3.0, width: side + 6.0, height: side + 6.0 }, side / 2.0 + 3.0, 0xFFFFFF)?;
    canvas.fill_rounded(Rect { x, y, width: side, height: side }, side / 2.0, theme.accent)?;
    let symbol = engine.label(icon::PLAY_FULL, Style::Icon, 40.0)?;
    // The shape's weight is on its left, so it sits a little right.
    let (x, y) = (x + (side - symbol.width) / 2.0 + 1.5, y + side / 2.0 - 9.0);
    symbol.draw(&canvas.target, x, y, &canvas.brush(theme.on_accent)?);
    Ok(())
}

fn paint_voice(
    canvas: &Canvas,
    engine: &TextEngine,
    theme: &Theme,
    item: &Item,
    area: Rect,
    playing: Option<Playing>,
) -> Result<()> {
    let button = Rect { x: area.x, y: area.y + 4.0, width: 36.0, height: 36.0 };
    canvas.fill_rounded(button, 11.0, theme.accent)?;
    let symbol = match playing {
        Some(playing) if !playing.paused => icon::PAUSE,
        None if item.message.file.is_none() => icon::DOWNLOAD,
        _ => icon::PLAY,
    };
    let symbol = engine.label(symbol, Style::Icon, 30.0)?;
    let at = button.x + (button.width - symbol.width) / 2.0;
    symbol.draw(&canvas.target, at, button.y + 9.0, &canvas.brush(theme.on_accent)?);

    let wave = &item.message.media.waveform;
    let bars = 50;
    let step = (area.width - WAVE_LEFT) / bars as f32;
    let progress = playing.map_or(0.0, |playing| playing.progress);
    for bar in 0..bars {
        let loud = wave.get(bar * wave.len() / bars).copied().unwrap_or(0) as f32 / 100.0;
        let height = 3.0 + loud.min(1.0) * 27.0;
        let heard = (bar as f32 + 0.5) / bars as f32 <= progress;
        let shape = Rect {
            x: area.x + WAVE_LEFT + bar as f32 * step,
            y: area.y + (VOICE - height) / 2.0,
            width: step * 0.55,
            height,
        };
        canvas.fill_rounded(shape, 1.2, if heard { theme.accent } else { theme.muted })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct2D::{D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Factory};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::*;
    use crate::store::{Media, Reaction};
    use crate::text::mentions::Mention;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, width: 700.0, height: 600.0 };

    fn surface() -> Canvas {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            Canvas::new(&factory, 700, 600, 96.0).unwrap()
        }
    }

    fn message(id: i64, sender: &str, text: &str) -> Message {
        Message {
            id,
            chat_id: 1,
            sender: sender.into(),
            remote_id: id.to_string(),
            time: 1_700_000_000 + id,
            outgoing: sender == "me",
            status: Status::Read,
            text: text.into(),
            kind: Kind::Text,
            sender_name: sender.into(),
            edited: false,
            deleted: false,
            forwarded: false,
            mentions: Vec::new(),
            quote: None,
            file: None,
            has_thumb: false,
            media: Media::default(),
            expires: 0,
            starred: false,
            remind_at: 0,
            poll: None,
            labels: Vec::new(),
            reactions: Vec::new(),
        }
    }

    struct Chat {
        canvas: Canvas,
        engine: TextEngine,
        conversation: Conversation,
    }

    impl Chat {
        fn new(messages: Vec<Message>) -> Self {
            let mut conversation = Conversation { quick: super::super::emoji::quick(Vec::new()), ..Default::default() };
            conversation.open(1, true);
            conversation.show(messages, false, false, None);
            let mut chat = Self { canvas: surface(), engine: TextEngine::new(15.0).unwrap(), conversation };
            chat.draw();
            chat
        }

        fn draw(&mut self) {
            let (images, theme) = (Images::default(), Theme::from_system());
            unsafe { self.canvas.target.BeginDraw() };
            self.conversation.paint(&self.canvas, &self.engine, &images, &theme, AREA, None).unwrap();
            unsafe { self.canvas.target.EndDraw(None, None).unwrap() };
        }

        /// Everything that can be clicked, searched point by point.
        fn found(&self) -> Vec<Hit> {
            let mut found = Vec::new();
            for y in (0..600).step_by(4) {
                for x in (0..700).step_by(4) {
                    if let Some(hit) = self.conversation.hit(x as f32, y as f32)
                        && !found.contains(&hit)
                    {
                        found.push(hit);
                    }
                }
            }
            found
        }

        fn hover(&mut self, message_id: i64) {
            let bubble = self.conversation.bubbles.iter().find(|bubble| bubble.message_id == message_id).unwrap();
            let at = (bubble.area.x + 10.0, bubble.area.bottom() - 4.0);
            assert!(self.conversation.set_hover(Some(at)));
            self.draw();
            assert!(self.conversation.strip.is_none(), "not before the mouse rests");
            assert!(self.conversation.rest());
            self.draw();
        }
    }

    #[test]
    fn resting_offers_reactions_and_reply_for_that_message_only() {
        let mut chat = Chat::new(vec![message(1, "a", "hi"), message(2, "b", "yes"), message(3, "me", "ok")]);
        let offers = |chat: &Chat| -> Vec<Hit> {
            let is_offer = |hit: &Hit| matches!(hit, Hit::React { .. } | Hit::Reply { .. } | Hit::Quick { .. });
            chat.found().into_iter().filter(is_offer).collect()
        };
        assert!(offers(&chat).is_empty());
        for message_id in [1, 2, 3] {
            chat.hover(message_id);
            let mut expected: Vec<Hit> = (0..6).map(|index| Hit::Quick { message_id, index }).collect();
            expected.extend([Hit::React { message_id }, Hit::Reply { message_id }]);
            assert_eq!(offers(&chat), expected);
            // Moving onto the strip must not close it.
            let strip = chat.conversation.strip.as_ref().unwrap().area;
            assert!(!chat.conversation.set_hover(Some((strip.x + 5.0, strip.y + 5.0))));
            assert!(chat.conversation.set_hover(None));
            chat.draw();
            assert!(offers(&chat).is_empty());
        }
    }

    #[test]
    fn a_link_card_can_be_clicked() {
        let mut linked = message(1, "a", "https://a.co/x");
        (linked.media.title, linked.media.detail) = ("عنوان الصفحة".into(), "وصف".into());
        assert!(Chat::new(vec![linked]).found().contains(&Hit::Card { message_id: 1 }));
        assert!(!Chat::new(vec![message(1, "a", "https://a.co/x")]).found().contains(&Hit::Card { message_id: 1 }));
    }

    #[test]
    fn a_document_can_be_clicked_and_programs_only_saved() {
        let mut file = message(1, "a", "");
        file.kind = Kind::File;
        (file.media.name, file.media.size) = ("تقرير.pdf".into(), 2_300_000);
        assert!(Chat::new(vec![file]).found().contains(&Hit::File { message_id: 1 }));
    }

    #[test]
    fn a_mentioned_name_opens_that_person() {
        let mut named = message(1, "a", "يا @966500000001 شوف @966500000001");
        named.mentions = vec![Mention {
            number: "966500000001".into(),
            jid: "sara".into(),
            name: "Sara Ahmed".into(),
            is_me: false,
        }];
        let chat = Chat::new(vec![named, message(2, "a", "Sara Ahmed")]);
        let bubble = |id: i64| chat.conversation.bubbles.iter().find(|b| b.message_id == id).unwrap().area;
        let share = |place: Rect| {
            let (mut on, mut all) = (0, 0);
            for x in (0..place.width as i32).step_by(3) {
                for y in (0..place.height as i32).step_by(3) {
                    all += 1;
                    let found = chat.conversation.name_at(place.x + x as f32, place.y + y as f32);
                    on += usize::from(found.as_deref() == Some("sara"));
                }
            }
            on as f32 / all as f32
        };
        assert!((0.1..0.8).contains(&share(bubble(1))), "{}", share(bubble(1)));
        assert_eq!(share(bubble(2)), 0.0, "typed words are not a mention");
    }

    #[test]
    fn a_link_can_be_clicked_where_it_is_shown() {
        let chat = Chat::new(vec![message(1, "a", "شوف https://a.co/x الان"), message(2, "a", "بدون رابط")]);
        let mut found = Vec::new();
        for y in (0..600).step_by(3) {
            for x in (0..700).step_by(3) {
                if let Some(address) = chat.conversation.link_at(x as f32, y as f32) {
                    found.push((x, address));
                }
            }
        }
        assert!(found.iter().all(|(_, address)| address == "https://a.co/x"));
        let (first, last) = (found.iter().map(|f| f.0).min().unwrap(), found.iter().map(|f| f.0).max().unwrap());
        let bubble = chat.conversation.bubbles.iter().find(|bubble| bubble.message_id == 1).unwrap().area;
        assert!(first as f32 > bubble.x + 15.0 && (last as f32) < bubble.x + bubble.width - 15.0, "only the link itself");
    }

    #[test]
    fn reactions_and_senders_can_be_clicked() {
        let mut liked = message(2, "b", "a longer message with room below");
        let reaction = |emoji: &str| Reaction { emoji: emoji.into(), count: 2, mine: false };
        liked.reactions = vec![reaction("👍"), reaction("😂")];
        let found = Chat::new(vec![message(1, "a", "hi"), liked, message(3, "b", "again")]).found();
        for index in [0, 1] {
            assert!(found.contains(&Hit::Reaction { message_id: 2, index }));
        }
        assert!(found.contains(&Hit::Sender { message_id: 1 }) && found.contains(&Hit::Sender { message_id: 2 }));
        assert!(!found.contains(&Hit::Sender { message_id: 3 }), "named once in a row");
    }

    #[test]
    fn deleted_messages_offer_nothing() {
        let mut gone = message(1, "a", "");
        gone.deleted = true;
        let mut chat = Chat::new(vec![gone]);
        let place = chat.conversation.bubbles[0].area;
        assert!(!chat.conversation.set_hover(Some((place.x + 5.0, place.y + 5.0))));
        assert!(!chat.conversation.rest());
        chat.draw();
        assert!(!chat.found().iter().any(|hit| matches!(hit, Hit::React { .. } | Hit::Reply { .. })));
    }
}

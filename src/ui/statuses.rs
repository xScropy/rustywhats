//! Statuses: the list of people, looking at one, and making your own.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::clock;
use super::conversation::Playing;
use super::emoji::Quick;
use super::emoji_art::EmojiArt;
use super::images::{Images, Key};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;
use crate::store::statuses::{Audience, Author};
use crate::store::{Kind, Message, Status};

/// Grounds for text statuses, all readable under white.
pub const TINTS: [u32; 7] = [0x3F6C8F, 0x8A4B2A, 0x4F6B34, 0x6E4478, 0x24696A, 0x9A3F57, 0x2B3444];
/// The picture shown while writing about it.
pub const ATTACHED: Key = Key::Preview(-7);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Write,
    PickFile,
    Author(usize),
    Next,
    Previous,
    /// Plays a video or shows it is still coming.
    Watch,
    Viewers,
    Delete,
    Quick(usize),
    Send,
    Tint(usize),
    People,
}

pub enum Mode {
    List,
    /// One person's statuses; `sender` stays right when the list changes.
    View { sender: String, at: usize },
    New { tint: usize, has_picture: bool },
}

pub struct StatusPage {
    pub mode: Mode,
    /// Larger letters, for text statuses.
    big: TextEngine,
    scroll: f32,
}

/// What the page is drawn from.
pub struct Shown<'a> {
    pub authors: &'a [Author],
    pub own: Option<&'a Person>,
    /// Who will see a new one; nothing until it is known or chosen.
    pub audience: Option<&'a (Audience, Vec<String>)>,
    /// Whether the user picked those people, the phone not having said.
    pub picked: bool,
    /// Reactions offered with one click.
    pub quick: &'a Quick,
    pub art: &'a EmojiArt,
    /// A spoken status that is being heard.
    pub playing: Option<Playing>,
}

const ROW: f32 = 74.0;
const TOP: f32 = 132.0;
const FOOT: f32 = 74.0;
const HEAD: f32 = 84.0;

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 18.0, width: 40.0, height: 40.0 }
}

fn column(area: Rect) -> Rect {
    let width = (area.width - 40.0).clamp(100.0, 500.0);
    Rect { x: area.x + (area.width - width) / 2.0, width, ..area }
}

fn list(area: Rect) -> Rect {
    Rect { y: area.y + TOP, height: (area.height - TOP).max(0.0), ..column(area) }
}

fn write_button(area: Rect) -> Rect {
    let column = column(area);
    Rect { y: area.y + 66.0, width: (column.width - 10.0) / 2.0, height: 44.0, ..column }
}

fn file_button(area: Rect) -> Rect {
    let write = write_button(area);
    Rect { x: write.x + write.width + 10.0, ..write }
}

/// Where the status itself is shown.
fn stage(area: Rect) -> Rect {
    Rect {
        x: area.x + 20.0,
        y: area.y + HEAD,
        width: area.width - 40.0,
        height: (area.height - HEAD - FOOT).max(1.0),
    }
}

fn foot(area: Rect) -> Rect {
    Rect { x: area.x + 20.0, y: area.bottom() - FOOT + 14.0, width: area.width - 40.0, height: 46.0 }
}

/// Quick reactions sit left of the reply box.
fn quick(area: Rect, index: usize) -> Rect {
    let foot = foot(area);
    Rect { x: foot.x + index as f32 * 42.0, width: 42.0, ..foot }
}

fn reply_box(area: Rect) -> Rect {
    let foot = foot(area);
    let left = super::emoji::QUICK.len() as f32 * 42.0 + 8.0;
    Rect { x: foot.x + left, width: (foot.width - left - 56.0).max(20.0), ..foot }
}

fn send_button(area: Rect) -> Rect {
    let foot = foot(area);
    Rect { x: foot.x + foot.width - 46.0, width: 46.0, ..foot }
}

fn half_button(area: Rect, right: bool) -> Rect {
    let foot = column(foot(area));
    let width = (foot.width - 10.0) / 2.0;
    Rect { x: if right { foot.x + width + 10.0 } else { foot.x }, width, ..foot }
}

/// The coloured card a new status is written on.
fn paper(area: Rect) -> Rect {
    let column = column(area);
    Rect { y: area.y + HEAD, height: (area.height - HEAD - 200.0).clamp(90.0, 330.0), ..column }
}

fn tint_place(area: Rect, index: usize) -> Rect {
    let paper = paper(area);
    Rect { x: paper.x + index as f32 * 42.0, y: paper.bottom() + 14.0, width: 32.0, height: 32.0 }
}

fn people_row(area: Rect) -> Rect {
    let paper = paper(area);
    Rect { y: paper.bottom() + 60.0, height: 46.0, ..paper }
}

fn post_button(area: Rect) -> Rect {
    let row = people_row(area);
    Rect { y: row.bottom() + 12.0, ..row }
}

impl StatusPage {
    pub fn new() -> Result<Self> {
        Ok(Self { mode: Mode::List, big: TextEngine::new(25.0)?, scroll: 0.0 })
    }

    /// The status being looked at.
    pub fn current<'a>(&self, authors: &'a [Author]) -> Option<(&'a Author, &'a Message)> {
        let Mode::View { sender, at } = &self.mode else { return None };
        let author = authors.iter().find(|author| author.items[0].sender == *sender)?;
        Some((author, author.items.get(*at).or(author.items.last())?))
    }

    /// Where the text box goes, if this page needs one.
    pub fn field_area(&self, authors: &[Author], area: Rect) -> Option<Rect> {
        match &self.mode {
            Mode::List => None,
            Mode::View { .. } => {
                let (author, _) = self.current(authors)?;
                let place = reply_box(area);
                (!author.is_me).then_some(Rect { x: place.x + 14.0, y: place.y + 12.0, width: place.width - 28.0, height: 26.0 })
            }
            Mode::New { has_picture: true, .. } => {
                let paper = paper(area);
                Some(Rect { x: paper.x + 16.0, y: paper.bottom() - 40.0, width: paper.width - 32.0, height: 28.0 })
            }
            Mode::New { .. } => {
                let paper = paper(area);
                Some(Rect { x: paper.x + 24.0, y: paper.y + 24.0, width: paper.width - 48.0, height: paper.height - 48.0 })
            }
        }
    }

    /// The colours behind and in that box.
    pub fn field_colors(&self, theme: &Theme) -> (u32, u32) {
        match self.mode {
            Mode::New { tint, has_picture: false } => (0xFFFFFF, TINTS[tint]),
            _ => (theme.ink, theme.field),
        }
    }

    pub fn scroll_by(&mut self, delta: f32, authors: &[Author], area: Rect) {
        if matches!(self.mode, Mode::List) {
            let limit = (authors.len() as f32 * ROW + 20.0 - list(area).height).max(0.0);
            self.scroll = (self.scroll + delta).clamp(0.0, limit);
        }
    }

    pub fn hit(&self, x: f32, y: f32, shown: &Shown, area: Rect) -> Option<Press> {
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        match &self.mode {
            Mode::List => {
                if write_button(area).contains(x, y) {
                    return Some(Press::Write);
                }
                if file_button(area).contains(x, y) {
                    return Some(Press::PickFile);
                }
                let list = list(area);
                let row = ((y - list.y + self.scroll) / ROW) as usize;
                (list.contains(x, y) && row < shown.authors.len()).then_some(Press::Author(row))
            }
            Mode::View { .. } => {
                let (author, item) = self.current(shown.authors)?;
                if author.is_me {
                    if half_button(area, false).contains(x, y) {
                        return Some(Press::Viewers);
                    }
                    if half_button(area, true).contains(x, y) {
                        return Some(Press::Delete);
                    }
                } else {
                    if let Some(index) = (0..shown.quick.len()).find(|index| quick(area, *index).contains(x, y)) {
                        return Some(Press::Quick(index));
                    }
                    if send_button(area).contains(x, y) {
                        return Some(Press::Send);
                    }
                }
                let stage = stage(area);
                if !stage.contains(x, y) {
                    return None;
                }
                // The outer thirds turn the page, the middle plays a video.
                match (x - stage.x) / stage.width {
                    part if part < 0.33 => Some(Press::Previous),
                    part if part < 0.67 && matches!(item.kind, Kind::Video | Kind::Voice) => Some(Press::Watch),
                    _ => Some(Press::Next),
                }
            }
            Mode::New { has_picture, .. } => {
                if !has_picture && let Some(tint) = (0..TINTS.len()).find(|index| tint_place(area, *index).contains(x, y)) {
                    return Some(Press::Tint(tint));
                }
                if people_row(area).contains(x, y) && (shown.audience.is_none() || shown.picked) {
                    return Some(Press::People);
                }
                post_button(area).contains(x, y).then_some(Press::Send)
            }
        }
    }

    pub fn paint(
        &self,
        shown: &Shown,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
    ) -> Result<()> {
        match &self.mode {
            Mode::List => self.paint_list(shown, canvas, engine, images, theme, area)?,
            Mode::View { .. } => self.paint_view(shown, canvas, engine, images, theme, area)?,
            Mode::New { tint, has_picture } => {
                paint_new(shown, canvas, engine, images, theme, area, *tint, *has_picture)?;
            }
        }
        let place = close(area);
        let tone = if matches!(self.mode, Mode::View { .. }) { 0xE8ECF2 } else { theme.muted };
        let symbol = engine.label(icon::CLOSE, Style::Icon, 30.0)?;
        symbol.draw(&canvas.target, place.x + 11.0, place.y + 10.0, &canvas.brush(tone)?);
        Ok(())
    }

    fn paint_list(
        &self,
        shown: &Shown,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
    ) -> Result<()> {
        let (ink, muted, accent) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?, canvas.brush(theme.accent)?);
        let target = &canvas.target;
        engine.label("Statuses", Style::Strong, 300.0)?.draw(target, column(area).x, area.y + 28.0, &ink);
        for (place, name, main) in [(write_button(area), "Write one", true), (file_button(area), "Photo or video", false)] {
            canvas.fill_rounded(place, 12.0, if main { theme.accent } else { theme.selected })?;
            let label = engine.label(name, Style::Body, place.width - 10.0)?;
            let tone = canvas.brush(if main { theme.on_accent } else { theme.ink })?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 11.0, &tone);
        }
        let list = list(area);
        if shown.authors.is_empty() {
            let text = "Nothing in the last 24 hours";
            let label = engine.label(text, Style::Body, list.width)?;
            label.draw(target, list.x + (list.width - label.width) / 2.0, list.y + 50.0, &muted);
            return Ok(());
        }
        let today = clock::local(clock::now());
        canvas.clipped(list, || {
            for (index, author) in shown.authors.iter().enumerate() {
                let y = list.y + index as f32 * ROW - self.scroll;
                if y + ROW < list.y || y > list.bottom() {
                    continue;
                }
                let row = Rect { y, height: ROW - 8.0, ..list };
                canvas.fill_rounded(row, 14.0, theme.panel)?;
                let face = Rect { x: row.x + 12.0, y: row.y + 10.0, width: 46.0, height: 46.0 };
                let ring = Rect { x: face.x - 3.0, y: face.y - 3.0, width: 52.0, height: 52.0 };
                canvas.fill_rounded(ring, 26.0, if author.has_new() { theme.accent } else { theme.line })?;
                let own = shown.own.filter(|_| author.is_me);
                let (jid, name) = match own {
                    Some(own) => (own.jid.as_str(), own.name()),
                    None => (author.person.jid.as_str(), author.person.name()),
                };
                avatar::paint(canvas, engine, images, jid, &name, face)?;
                let title = if author.is_me { "My status" } else { &name };
                engine.label(title, Style::Strong, row.width - 170.0)?.draw(target, row.x + 74.0, row.y + 11.0, &ink);
                let new = author.items.iter().filter(|item| item.status != Status::Read).count();
                let detail = match (author.is_me, author.has_new()) {
                    (true, _) => format!("{} posted", author.items.len()),
                    (false, true) => format!("{new} new"),
                    (false, false) if author.muted => "Muted".into(),
                    (false, false) => "Seen".into(),
                };
                let tone = if author.has_new() { &accent } else { &muted };
                engine.label(&detail, Style::Small, 200.0)?.draw(target, row.x + 74.0, row.y + 36.0, tone);
                let time = author.items.last().map_or(0, |item| item.time);
                let time = engine.label(&clock::local(time).brief(today), Style::Small, 90.0)?;
                time.draw(target, row.x + row.width - time.width - 16.0, row.y + 14.0, &muted);
            }
            Ok(())
        })
    }

    fn paint_view(
        &self,
        shown: &Shown,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
    ) -> Result<()> {
        canvas.fill(area, 0x0B0F15)?;
        let (light, soft) = (canvas.brush(0xE8ECF2)?, canvas.brush(0x9AA8BA)?);
        let target = &canvas.target;
        let Some((author, item)) = self.current(shown.authors) else {
            let label = engine.label("This status is no longer there", Style::Body, area.width)?;
            label.draw(target, area.x + (area.width - label.width) / 2.0, area.y + area.height / 2.0, &soft);
            return Ok(());
        };
        let count = author.items.len() as f32;
        let at = author.items.iter().position(|other| other.id == item.id).unwrap_or(0);
        let step = (area.width - 40.0) / count;
        for index in 0..author.items.len() {
            let part = Rect { x: area.x + 20.0 + index as f32 * step, y: area.y + 10.0, width: (step - 4.0).max(1.0), height: 3.0 };
            canvas.fill_rounded(part, 1.5, if index <= at { theme.accent } else { 0x2A3646 })?;
        }
        let own = shown.own.filter(|_| author.is_me);
        let person = own.unwrap_or(&author.person);
        let face = Rect { x: area.x + 20.0, y: area.y + 24.0, width: 44.0, height: 44.0 };
        avatar::paint(canvas, engine, images, &person.jid, &person.name(), face)?;
        let name = if author.is_me { "My status".into() } else { person.name() };
        engine.label(&name, Style::Strong, area.width - 160.0)?.draw(target, face.x + 56.0, face.y + 1.0, &light);
        let (when, today) = (clock::local(item.time), clock::local(clock::now()));
        let mut time = if when.same_day(today) { when.time() } else { format!("Yesterday, {}", when.time()) };
        if item.status == Status::Waiting {
            time += "  ·  sending";
        } else if item.status == Status::Failed {
            time += "  ·  not sent";
        }
        engine.label(&time, Style::Small, 260.0)?.draw(target, face.x + 56.0, face.y + 24.0, &soft);

        let stage = stage(area);
        canvas.clipped(stage, || self.paint_item(shown, canvas, engine, images, theme, item, stage))?;

        if author.is_me {
            let seen = item.reactions.iter().map(|reaction| reaction.emoji.as_str()).collect::<String>();
            let seen = if seen.is_empty() { "Who saw it".to_owned() } else { format!("Who saw it  {seen}") };
            for (right, name) in [(false, seen.as_str()), (true, "Delete")] {
                let place = half_button(area, right);
                canvas.fill_rounded(place, 14.0, 0x253142)?;
                let label = engine.label(name, Style::Body, place.width - 10.0)?;
                label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 12.0, &light);
            }
            return Ok(());
        }
        for (index, emoji) in shown.quick.iter().enumerate() {
            let place = quick(area, index);
            if item.reactions.iter().any(|reaction| reaction.mine && reaction.emoji == *emoji) {
                canvas.fill_rounded(Rect { y: place.y + 2.0, height: 42.0, ..place }, 12.0, theme.accent)?;
            }
            shown.art.paint(canvas, engine, theme, emoji, place)?;
        }
        canvas.fill_rounded(reply_box(area), 14.0, theme.field)?;
        let send = send_button(area);
        canvas.fill_rounded(send, 14.0, theme.accent)?;
        let symbol = engine.label(icon::SEND, Style::Icon, 30.0)?;
        symbol.draw(target, send.x + (46.0 - symbol.width) / 2.0, send.y + 13.0, &canvas.brush(theme.on_accent)?);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_item(
        &self,
        shown: &Shown,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        item: &Message,
        stage: Rect,
    ) -> Result<()> {
        let light = canvas.brush(0xFFFFFF)?;
        if item.kind == Kind::Text {
            let tint = if item.media.tint == 0 { TINTS[0] } else { item.media.tint & 0xFF_FFFF };
            canvas.fill_rounded(stage, 18.0, tint)?;
            let text = self.big.layout_with(&item.text, &item.mentions, (stage.width - 80.0).max(40.0))?;
            let y = stage.y + ((stage.height - text.height) / 2.0).max(20.0);
            text.draw(&canvas.target, stage.x + (stage.width - text.width) / 2.0, y, &light);
            return Ok(());
        }
        let large = item.file.as_ref().filter(|_| item.kind == Kind::Photo);
        let large = large.and_then(|file| images.get(&Key::Large(file.clone())));
        let picture = large.or_else(|| if item.has_thumb { images.get(&Key::Preview(item.id)) } else { None });
        let room = if item.text.is_empty() { stage } else { Rect { height: stage.height - 58.0, ..stage } };
        let playing = shown.playing.filter(|playing| playing.message_id == item.id);
        match (picture, item.kind) {
            (_, Kind::Voice) => {
                let tint = if item.media.tint == 0 { TINTS[0] } else { item.media.tint & 0xFF_FFFF };
                canvas.fill_rounded(room, 18.0, tint)?;
                let line = Rect { x: room.x + room.width * 0.2, y: room.y + room.height / 2.0 + 56.0, width: room.width * 0.6, height: 4.0 };
                canvas.fill_rounded(line, 2.0, 0xC8D2DE)?;
                let progress = playing.map_or(0.0, |playing| playing.progress.clamp(0.0, 1.0));
                canvas.fill_rounded(Rect { width: line.width * progress, ..line }, 2.0, theme.accent)?;
                let length = engine.label(&clock::length(item.media.seconds), Style::Body, line.width)?;
                length.draw(&canvas.target, room.x + (room.width - length.width) / 2.0, line.y + 14.0, &light);
            }
            (Some(picture), _) => canvas.picture(room.fit(picture.width, picture.height), 12.0, picture)?,
            (None, Kind::Audio) => {
                let label = engine.label("Voice status. Listen to it on your phone.", Style::Body, room.width)?;
                label.draw(&canvas.target, room.x + (room.width - label.width) / 2.0, room.y + room.height / 2.0, &light);
            }
            (None, _) => {
                let label = engine.label("Opening…", Style::Body, room.width)?;
                label.draw(&canvas.target, room.x + (room.width - label.width) / 2.0, room.y + room.height / 2.0, &light);
            }
        }
        if matches!(item.kind, Kind::Video | Kind::Voice) {
            let button = Rect { x: room.x + room.width / 2.0 - 32.0, y: room.y + room.height / 2.0 - 32.0, width: 64.0, height: 64.0 };
            canvas.fill_rounded(button, 20.0, theme.accent)?;
            let symbol = engine.label(if playing.is_some_and(|playing| !playing.paused) { icon::PAUSE } else { icon::PLAY }, Style::Icon, 40.0)?;
            symbol.draw(&canvas.target, button.x + (64.0 - symbol.width) / 2.0, button.y + 22.0, &canvas.brush(theme.on_accent)?);
        }
        if !item.text.is_empty() {
            let text = engine.layout_with(&item.text, &item.mentions, (stage.width - 60.0).max(40.0))?;
            text.draw(&canvas.target, stage.x + (stage.width - text.width) / 2.0, room.bottom() + 8.0, &light);
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_new(
    shown: &Shown,
    canvas: &Canvas,
    engine: &TextEngine,
    images: &Images,
    theme: &Theme,
    area: Rect,
    tint: usize,
    has_picture: bool,
) -> Result<()> {
    let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
    let target = &canvas.target;
    engine.label("New status", Style::Strong, 300.0)?.draw(target, column(area).x, area.y + 28.0, &ink);
    let paper = paper(area);
    if has_picture {
        canvas.fill_rounded(paper, 18.0, theme.field)?;
        let room = Rect { x: paper.x + 12.0, y: paper.y + 12.0, width: paper.width - 24.0, height: paper.height - 62.0 };
        if let Some(picture) = images.get(&ATTACHED) {
            canvas.picture(room.fit(picture.width, picture.height), 10.0, picture)?;
        }
        let hint = engine.label("Add a caption above if you like", Style::Small, paper.width)?;
        hint.draw(target, paper.x, paper.bottom() + 20.0, &muted);
    } else {
        canvas.fill_rounded(paper, 18.0, TINTS[tint])?;
        for (index, color) in TINTS.into_iter().enumerate() {
            let place = tint_place(area, index);
            if index == tint {
                let ring = Rect { x: place.x - 3.0, y: place.y - 3.0, width: 38.0, height: 38.0 };
                canvas.fill_rounded(ring, 12.0, theme.accent)?;
            }
            canvas.fill_rounded(place, 10.0, color)?;
        }
    }
    let row = people_row(area);
    canvas.fill_rounded(row, 12.0, theme.panel)?;
    let text = match shown.audience {
        None => "Choose who will see it".to_owned(),
        Some((_, people)) if shown.picked => match people.len() {
            1 => "1 person you chose  ·  Change".into(),
            count => format!("{count} people you chose  ·  Change"),
        },
        Some((Audience::Contacts, people)) => format!("Your {} contacts, as set on your phone", people.len()),
        Some((Audience::ContactsExcept, people)) => format!("{} contacts, without those left out on your phone", people.len()),
        Some((Audience::Only, people)) => format!("Only {} people, as set on your phone", people.len()),
    };
    engine.label(&text, Style::Body, row.width - 32.0)?.draw(target, row.x + 16.0, row.y + 12.0, &ink);
    let post = post_button(area);
    let ready = shown.audience.is_some_and(|(_, people)| !people.is_empty());
    canvas.fill_rounded(post, 12.0, if ready { theme.accent } else { theme.selected })?;
    let label = engine.label("Post", Style::Strong, post.width)?;
    let tone = if ready { canvas.brush(theme.on_accent)? } else { muted };
    label.draw(target, post.x + (post.width - label.width) / 2.0, post.y + 11.0, &tone);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 408.0, y: 0.0, width: 640.0, height: 720.0 };

    fn authors() -> Vec<Author> {
        let mut store = crate::store::Store::in_memory().unwrap();
        let chat_id = store.status_chat().unwrap();
        let of = |sender: &str, time: i64| crate::store::NewMessage {
            chat_id,
            sender: sender.into(),
            remote_id: format!("{sender}{time}"),
            time,
            outgoing: sender == "me",
            text: "نص".into(),
            ..Default::default()
        };
        store.insert_messages(&[of("me", 5), of("a@s.whatsapp.net", 6), of("a@s.whatsapp.net", 7)]).unwrap();
        store.statuses(10).unwrap()
    }

    fn middle(place: Rect) -> (f32, f32) {
        (place.x + place.width / 2.0, place.y + place.height / 2.0)
    }

    #[test]
    fn only_your_own_status_offers_viewers_and_deleting() {
        let authors = authors();
        let offered = super::super::emoji::quick(Vec::new());
        let shown = Shown { authors: &authors, own: None, audience: None, picked: false, quick: &offered, art: &EmojiArt::default(), playing: None };
        let mut page = StatusPage::new().unwrap();
        let press = |page: &StatusPage, place: Rect| {
            let (x, y) = middle(place);
            page.hit(x, y, &shown, AREA)
        };
        page.mode = Mode::View { sender: "me".into(), at: 0 };
        assert_eq!(press(&page, half_button(AREA, true)), Some(Press::Delete));
        assert!(page.field_area(&authors, AREA).is_none());
        page.mode = Mode::View { sender: "a@s.whatsapp.net".into(), at: 1 };
        assert_eq!(press(&page, quick(AREA, 2)), Some(Press::Quick(2)));
        assert_eq!(press(&page, send_button(AREA)), Some(Press::Send));
        assert!(page.field_area(&authors, AREA).is_some());
        assert_eq!(page.current(&authors).unwrap().1.time, 7);
        page.mode = Mode::View { sender: "gone".into(), at: 0 };
        assert!(page.current(&authors).is_none() && press(&page, send_button(AREA)).is_none());
    }

    #[test]
    fn the_phones_choice_of_people_cannot_be_changed_here() {
        let audience = (Audience::Contacts, vec!["a".to_owned()]);
        let mut page = StatusPage::new().unwrap();
        page.mode = Mode::New { tint: 0, has_picture: false };
        let (x, y) = middle(people_row(AREA));
        let hit = |audience, picked| page.hit(x, y, &Shown { authors: &[], own: None, audience, picked, quick: &Vec::new(), art: &EmojiArt::default(), playing: None }, AREA);
        assert_eq!(hit(None, false), Some(Press::People));
        assert_eq!(hit(Some(&audience), true), Some(Press::People));
        assert_eq!(hit(Some(&audience), false), None);
        assert!(post_button(AREA).bottom() < AREA.bottom(), "everything fits");
    }
}

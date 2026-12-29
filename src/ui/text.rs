//! Message text laid out with DirectWrite, one layout per paragraph.
//!
//! A DirectWrite layout has a single reading direction, so a message that mixes
//! Arabic and English lines needs one layout for each line.

use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, ID2D1Brush, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};
use windows_numerics::Vector2;

use std::ops::Range;

use super::emoji_font;
use crate::text::links;
use crate::text::look::{self, Look};
use crate::text::mentions::{self, Mention};
use crate::text::direction::{Direction, for_display, paragraph_direction, paragraphs};

const UNBOUNDED: f32 = 100_000.0;
pub const USUAL_FONT: &str = "Segoe UI";
/// Those worth offering, where Windows has them; all write Arabic well.
pub const FONTS: [&str; 9] =
    [USUAL_FONT, "Tahoma", "Arial", "Calibri", "Dubai", "Sakkal Majalla", "Simplified Arabic", "Traditional Arabic", "Times New Roman"];

#[derive(Clone)]
pub struct TextEngine {
    factory: IDWriteFactory,
    /// What people write, which may be larger than the rest.
    words: IDWriteTextFormat,
    body: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    small: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    emoji: IDWriteTextFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Body,
    Strong,
    Small,
    /// Windows' own symbol font; see [`icon`].
    Icon,
    /// Larger, for the emoji panel.
    Emoji,
}

/// Symbols from the fonts Windows supplies for app buttons.
pub mod icon {
    pub const MICROPHONE: &str = "\u{E720}";
    pub const SEND: &str = "\u{E724}";
    pub const CLEAR: &str = "\u{E894}";
    pub const BLUR: &str = "\u{E727}";
    pub const STOP: &str = "\u{E71A}";
    pub const SCREEN: &str = "\u{E7F4}";
    pub const PLACE: &str = "\u{E707}";
    pub const FLOAT: &str = "\u{E8A7}";
    pub const NARROW: &str = "\u{E71C}";
    pub const MENU: &str = "\u{E700}";
    pub const MORE: &str = "\u{E712}";
    pub const COLUMN: &str = "\u{E90D}";
    pub const FILE: &str = "\u{E8A5}";
    pub const HEADPHONES: &str = "\u{E7F6}";
    pub const PLAY: &str = "\u{E768}";
    /// The same shape, filled.
    pub const PLAY_FULL: &str = "\u{F5B0}";
    pub const SOUND: &str = "\u{E767}";
    /// A sign of the text font, for small places.
    pub const SOUND_SMALL: &str = "♪";
    pub const VIDEO: &str = "\u{E714}";
    pub const PAUSE: &str = "\u{E769}";
    pub const DELETE: &str = "\u{E74D}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const ADD: &str = "\u{E710}";
    pub const REPLY: &str = "\u{E97A}";
    pub const EMOJI: &str = "\u{E76E}";
    pub const PHOTO: &str = "\u{E91B}";
    pub const ATTACH: &str = "\u{E723}";
    pub const CLOSE: &str = "\u{E711}";
    pub const SEARCH: &str = "\u{E721}";
    pub const STATUSES: &str = "\u{E81C}";
    pub const CLOCK: &str = "\u{E823}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const PHONE: &str = "\u{E717}";
    pub const HANG_UP: &str = "\u{E778}";
    pub const MUTED: &str = "\u{EC54}";
    pub const CHATS: &str = "\u{E8BD}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const LINK: &str = "\u{E71B}";
    pub const PEOPLE: &str = "\u{E716}";
    pub const STAR: &str = "\u{E734}";
    pub const STAR_FULL: &str = "\u{E735}";
    pub const ARCHIVE: &str = "\u{E7B8}";
    pub const QUIET: &str = "\u{E7ED}";
    pub const PIN: &str = "\u{E718}";
    pub const UP: &str = "\u{E70E}";
    pub const DOWN: &str = "\u{E70D}";
    pub const DAY: &str = "\u{E787}";
    pub const SELECT: &str = "\u{E762}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const CROP: &str = "\u{E7A8}";
    pub const LETTERS: &str = "\u{E8D2}";
    pub const TURN: &str = "\u{E7AD}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const EXIT: &str = "\u{F3B1}";
    pub const LABEL: &str = "\u{E8EC}";
    pub const POLL: &str = "\u{E9D5}";
    pub const ADMIN: &str = "\u{EA18}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const BELL: &str = "\u{EA8F}";
    pub const DONE: &str = "\u{E73E}";
    pub const UNREAD: &str = "\u{E715}";
    pub const DETAILS: &str = "\u{E946}";
    pub const BLOCK: &str = "\u{E733}";
    pub const CUT: &str = "\u{E8C6}";
    pub const PASTE: &str = "\u{E77F}";
    pub const COPY: &str = "\u{E8C8}";
    pub const QUOTE: &str = "\u{E9B2}";
    pub const FORWARD: &str = "\u{E72D}";
    pub const EDIT: &str = "\u{E70F}";
    pub const SAVE: &str = "\u{E74E}";
    pub const HEART: &str = "\u{EB51}";
    pub const PERSON: &str = "\u{E77B}";
}

/// One trimmed line of text and its measured width.
pub struct Label {
    layout: IDWriteTextLayout,
    pub width: f32,
    pub trimmed: bool,
    units: u32,
}

pub struct MessageText {
    paragraphs: Vec<(f32, IDWriteTextLayout)>,
    /// Each paragraph as it is shown, in UTF-16.
    units: Vec<Vec<u16>>,
    links: Vec<PlacedLink>,
    names: Vec<PlacedName>,
    pub width: f32,
    pub height: f32,
    /// The first line reads right to left.
    pub starts_right: bool,
}

/// A mentioned person's name, and the boxes it covers (two if it wraps).
pub struct PlacedName {
    pub jid: String,
    pub is_me: bool,
    pub boxes: Vec<[f32; 4]>,
}

/// A link's place in one paragraph's displayed form, in UTF-16.
struct PlacedLink {
    paragraph: usize,
    units: Range<u32>,
    address: String,
}

impl TextEngine {
    pub fn new(font_size: f32) -> Result<Self> {
        Self::with(font_size, USUAL_FONT, font_size)
    }

    /// Whether Windows has a font of this name.
    pub fn has_font(&self, name: &str) -> bool {
        let mut fonts = None;
        let (mut index, mut exists) = (0, BOOL(0));
        unsafe {
            let found = self.factory.GetSystemFontCollection(&mut fonts, false).is_ok();
            found && fonts.is_some_and(|fonts| fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok()) && exists.as_bool()
        }
    }

    /// With a font of your choice, and messages in a size of their own.
    pub fn with(font_size: f32, family: &str, words: f32) -> Result<Self> {
        let family = HSTRING::from(family);
        let family = PCWSTR(family.as_ptr());
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |family: PCWSTR, weight, size| {
                factory.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("ar"),
                )
            };
            let body = format(family, DWRITE_FONT_WEIGHT_NORMAL, font_size)?;
            let words = format(family, DWRITE_FONT_WEIGHT_NORMAL, words)?;
            let strong = format(family, DWRITE_FONT_WEIGHT_SEMI_BOLD, font_size)?;
            let small = format(family, DWRITE_FONT_WEIGHT_NORMAL, (font_size * 0.78).round())?;
            let icon = format(icon_font(&factory)?, DWRITE_FONT_WEIGHT_NORMAL, font_size + 2.0)?;
            words.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            let emoji = match emoji_font::get(&factory) {
                Some(font) => {
                    for format in [&words, &body, &strong, &small] {
                        format.cast::<IDWriteTextFormat1>()?.SetFontFallback(&font.fallback)?;
                    }
                    factory.CreateTextFormat(
                        emoji_font::FAMILY,
                        &font.collection,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        font_size + 9.0,
                        w!("ar"),
                    )?
                }
                None => format(w!("Segoe UI Emoji"), DWRITE_FONT_WEIGHT_NORMAL, font_size + 11.0)?,
            };
            Ok(Self { factory, words, body, strong, small, icon, emoji })
        }
    }

    /// One line for lists and headings, cut with "…" at its reading end.
    ///
    /// It always starts at the left, so an Arabic name lines up with an English
    /// one above it, while the words inside keep their own order.
    pub fn label(&self, text: &str, style: Style, max_width: f32) -> Result<Label> {
        let direction = paragraph_direction(text).unwrap_or(Direction::Ltr);
        let max_width = max_width.max(1.0);
        let whole = self.label_line(text, direction, style, max_width)?;
        if direction == Direction::Ltr || !whole.trimmed {
            return Ok(whole);
        }
        // DirectWrite puts its "…" beside the last English word or number, in
        // the middle of an Arabic line. Cutting between words puts it at the end.
        let ends: Vec<usize> = text.match_indices(' ').map(|(at, _)| at).collect();
        let mut best = None;
        let (mut low, mut high) = (0, ends.len());
        while low < high {
            let middle = (low + high) / 2;
            let cut = format!("{}\u{200F}…", text[..ends[middle]].trim_end());
            let line = self.label_line(&cut, direction, style, max_width)?;
            if line.trimmed {
                high = middle;
            } else {
                best = Some(line);
                low = middle + 1;
            }
        }
        Ok(best.unwrap_or(whole))
    }

    /// One line of any size, for writing on a photo.
    pub fn sized(&self, text: &str, size: f32) -> Result<Label> {
        let direction = paragraph_direction(text).unwrap_or(Direction::Ltr);
        let units: Vec<u16> = for_display(text, direction).encode_utf16().collect();
        unsafe {
            let layout = self.factory.CreateTextLayout(&units, &self.strong, UNBOUNDED, UNBOUNDED)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            layout.SetFontSize(size, DWRITE_TEXT_RANGE { startPosition: 0, length: units.len() as u32 })?;
            if direction == Direction::Rtl {
                layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(Label { layout, width: metrics.width, trimmed: false, units: units.len() as u32 })
        }
    }

    fn label_line(&self, text: &str, direction: Direction, style: Style, max_width: f32) -> Result<Label> {
        let units: Vec<u16> = for_display(text, direction).encode_utf16().collect();
        let format = match style {
            Style::Body => &self.body,
            Style::Strong => &self.strong,
            Style::Small => &self.small,
            Style::Icon => &self.icon,
            Style::Emoji => &self.emoji,
        };
        unsafe {
            let layout = self.factory.CreateTextLayout(&units, format, max_width, UNBOUNDED)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let mut full = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut full)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            layout.SetTrimming(&trimming, &self.factory.CreateEllipsisTrimmingSign(&layout)?)?;
            if direction == Direction::Rtl {
                layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let trimmed = full.width > max_width;
            Ok(Label { layout, width: metrics.width.min(max_width), trimmed, units: units.len() as u32 })
        }
    }

    /// Lays `text` out within `max_width`, then shrinks to the widest line so
    /// right-to-left lines align to the bubble's edge, not the window's.
    pub fn layout(&self, text: &str, max_width: f32) -> Result<MessageText> {
        self.layout_with(text, &[], max_width)
    }

    /// The same, showing mentioned people by name.
    pub fn layout_with(&self, text: &str, mentions: &[Mention], max_width: f32) -> Result<MessageText> {
        let named;
        let text = if mentions.is_empty() {
            text
        } else {
            named = mentions::with_names(text, mentions);
            &named
        };
        let mut ranges = Vec::new();
        let mut laid_out = Vec::new();
        let mut placed = Vec::new();
        let mut all_units = Vec::new();
        let (mut width, mut height) = (0f32, 0f32);
        let paragraphs = paragraphs(text);
        let starts_right = paragraphs.first().is_some_and(|p| p.direction == Direction::Rtl);
        for paragraph in paragraphs {
            let shown = for_display(&text[paragraph.range], paragraph.direction);
            let (shown, looks) = look::read(&shown);
            let units: Vec<u16> = shown.encode_utf16().collect();
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let layout = unsafe {
                let layout =
                    self.factory
                        .CreateTextLayout(&units, &self.words, max_width, UNBOUNDED)?;
                layout.SetReadingDirection(match paragraph.direction {
                    Direction::Ltr => DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
                    Direction::Rtl => DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
                })?;
                // "Leading" is the right edge for right-to-left paragraphs.
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
                layout.GetMetrics(&mut metrics)?;
                layout
            };
            for (range, look) in looks {
                let count = |text: &str| text.encode_utf16().count() as u32;
                let range = DWRITE_TEXT_RANGE { startPosition: count(&shown[..range.start]), length: count(&shown[range]) };
                unsafe {
                    match look {
                        Look::Bold => layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range)?,
                        Look::Slanted => layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?,
                        Look::Struck => layout.SetStrikethrough(true, range)?,
                        Look::Plain => layout.SetFontFamilyName(w!("Consolas"), range)?,
                    }
                    layout.GetMetrics(&mut metrics)?;
                }
            }
            for mention in mentions {
                // The marks around a name tell it from the same words typed.
                let wanted = format!("@{}\u{202C}", mention.name);
                for (at, _) in shown.match_indices(&wanted) {
                    let start = shown[..at].encode_utf16().count() as u32;
                    let length = wanted.encode_utf16().count() as u32 - 1;
                    let range = DWRITE_TEXT_RANGE { startPosition: start, length };
                    unsafe {
                        layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range)?;
                        layout.GetMetrics(&mut metrics)?;
                    }
                    ranges.push((laid_out.len(), range, mention));
                }
            }
            for link in links::find(&shown) {
                let count = |text: &str| text.encode_utf16().count() as u32;
                let start = count(&shown[..link.range.start]);
                let units = start..start + count(&shown[link.range]);
                let range = DWRITE_TEXT_RANGE { startPosition: units.start, length: units.end - units.start };
                unsafe { layout.SetUnderline(true, range)? };
                placed.push(PlacedLink { paragraph: laid_out.len(), units, address: link.address });
            }
            laid_out.push((height, layout));
            all_units.push(units);
            width = width.max(metrics.width);
            height += metrics.height;
        }
        // Rounding up keeps the narrower box from wrapping a line again.
        let width = (width.ceil() + 1.0).min(max_width);
        for (_, layout) in &laid_out {
            unsafe { layout.SetMaxWidth(width)? };
        }
        let mut names = Vec::new();
        for (paragraph, range, mention) in ranges {
            let (top, layout): &(f32, IDWriteTextLayout) = &laid_out[paragraph];
            let mut hits = [DWRITE_HIT_TEST_METRICS::default(); 6];
            let mut count = 0;
            unsafe {
                layout.HitTestTextRange(range.startPosition, range.length, 0.0, *top, Some(&mut hits), &mut count)?;
            }
            let boxes = hits.iter().take(count as usize).map(|hit| [hit.left, hit.top, hit.width, hit.height]).collect();
            names.push(PlacedName { jid: mention.jid.clone(), is_me: mention.is_me, boxes });
        }
        Ok(MessageText { paragraphs: laid_out, units: all_units, links: placed, names, width, height: height.ceil(), starts_right })
    }
}

/// Windows 11 has the newer symbol font; Windows 10 the older one.
unsafe fn icon_font(factory: &IDWriteFactory) -> Result<PCWSTR> {
    let newer = w!("Segoe Fluent Icons");
    let mut fonts = None;
    let (mut index, mut exists) = (0, BOOL(0));
    unsafe {
        factory.GetSystemFontCollection(&mut fonts, false)?;
        if let Some(fonts) = fonts {
            fonts.FindFamilyName(newer, &mut index, &mut exists)?;
        }
    }
    Ok(if exists.as_bool() { newer } else { w!("Segoe MDL2 Assets") })
}

impl MessageText {
    /// Left edge of the character at `offset` (UTF-16) in one paragraph's
    /// displayed form, see [`for_display`].
    pub fn character_left(&self, paragraph: usize, offset: u32) -> Result<f32> {
        let (mut x, mut y) = (0f32, 0f32);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            self.paragraphs[paragraph].1.HitTestTextPosition(
                offset, false, &mut x, &mut y, &mut hit,
            )?;
        }
        Ok(hit.left)
    }

    pub fn names(&self) -> &[PlacedName] {
        &self.names
    }

    /// The place between letters nearest to a point measured from the text's
    /// corner: a paragraph and a position in it.
    pub fn position_at(&self, x: f32, y: f32) -> Option<(usize, u32)> {
        let paragraph = self.paragraphs.iter().rposition(|(top, _)| *top <= y).unwrap_or(0);
        let (top, layout) = self.paragraphs.get(paragraph)?;
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        unsafe { layout.HitTestPoint(x, y - top, &mut trailing, &mut inside, &mut hit).ok()? };
        let at = hit.textPosition + if trailing.as_bool() { hit.length } else { 0 };
        Some((paragraph, at.min(self.units[paragraph].len() as u32)))
    }

    /// The parts of paragraphs between two places, in order.
    fn between(&self, a: (usize, u32), b: (usize, u32)) -> impl Iterator<Item = (usize, u32, u32)> {
        let (from, to) = if a <= b { (a, b) } else { (b, a) };
        let units = self.units.iter().enumerate().skip(from.0).take_while(move |(at, _)| *at <= to.0);
        units.map(move |(at, units)| {
            let length = units.len() as u32;
            let start = if at == from.0 { from.1.min(length) } else { 0 };
            (at, start, if at == to.0 { to.1.min(length) } else { length }.max(start))
        })
    }

    /// Where the ground of marked text goes.
    pub fn marked_boxes(&self, a: (usize, u32), b: (usize, u32)) -> Vec<[f32; 4]> {
        let mut boxes = Vec::new();
        for (at, start, end) in self.between(a, b).filter(|(_, start, end)| end > start) {
            let (top, layout) = &self.paragraphs[at];
            let mut hits = vec![DWRITE_HIT_TEST_METRICS::default(); 64];
            let mut count = 0;
            // Text of both directions gives several boxes to a line.
            let mut done = unsafe { layout.HitTestTextRange(start, end - start, 0.0, *top, Some(&mut hits), &mut count) };
            if done.is_err() && count as usize > hits.len() {
                hits.resize(count as usize, DWRITE_HIT_TEST_METRICS::default());
                done = unsafe { layout.HitTestTextRange(start, end - start, 0.0, *top, Some(&mut hits), &mut count) };
            }
            if done.is_ok() {
                boxes.extend(hits.iter().take(count as usize).map(|hit| [hit.left, hit.top, hit.width, hit.height]));
            }
        }
        boxes
    }

    /// The words between two places, without the marks that only steer how
    /// they are shown.
    pub fn marked_text(&self, a: (usize, u32), b: (usize, u32)) -> String {
        let part = |(at, start, end): (usize, u32, u32)| {
            let text = String::from_utf16_lossy(&self.units[at][start as usize..end as usize]);
            text.replace(['\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'], "")
        };
        self.between(a, b).map(part).collect::<Vec<_>>().join("\n")
    }

    /// The person whose name is at a point measured from the text's corner.
    pub fn name_at(&self, x: f32, y: f32) -> Option<&str> {
        let inside = |[left, top, width, height]: &[f32; 4]| {
            (*left..left + width).contains(&x) && (*top..top + height).contains(&y)
        };
        self.names.iter().find(|name| name.boxes.iter().any(inside)).map(|name| name.jid.as_str())
    }

    /// The address of the link at a point measured from the text's corner.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        let paragraph = self.paragraphs.iter().rposition(|(top, _)| *top <= y)?;
        let (top, layout) = &self.paragraphs[paragraph];
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        unsafe { layout.HitTestPoint(x, y - top, &mut trailing, &mut inside, &mut hit).ok()? };
        if !inside.as_bool() {
            return None;
        }
        let link = self.links.iter().find(|link| link.paragraph == paragraph && link.units.contains(&hit.textPosition));
        link.map(|link| link.address.as_str())
    }

    pub fn draw(&self, target: &ID2D1RenderTarget, x: f32, y: f32, brush: &ID2D1Brush) {
        for (offset, layout) in &self.paragraphs {
            unsafe {
                target.DrawTextLayout(
                    Vector2 { x, y: y + offset },
                    layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
        }
    }
}

impl Label {
    /// Length of the displayed form in UTF-16.
    pub fn units(&self) -> u32 {
        self.units
    }

    /// Left edge of the character at `offset` (UTF-16) in the displayed form.
    pub fn left_edge(&self, offset: u32) -> Result<f32> {
        let (mut x, mut y) = (0f32, 0f32);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        unsafe { self.layout.HitTestTextPosition(offset, false, &mut x, &mut y, &mut hit)? };
        Ok(hit.left)
    }

    pub fn draw(&self, target: &ID2D1RenderTarget, x: f32, y: f32, brush: &ID2D1Brush) {
        unsafe {
            target.DrawTextLayout(
                Vector2 { x, y },
                &self.layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }
}

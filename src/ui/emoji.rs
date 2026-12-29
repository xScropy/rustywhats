//! The emoji panel, for writing and for reacting.

use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::emoji_art::EmojiArt;
use super::images::{Images, Pixels};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::stickers::{Section, Sticker};

/// Reactions offered with one click.
pub type Quick = Vec<String>;

/// Offered until you have your own favourites.
pub const QUICK: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

/// Every emoji the panel offers, the usual ones first.
pub fn all() -> impl Iterator<Item = &'static str> {
    USUAL.split(' ').chain(GROUPS.iter().flat_map(|(_, emoji)| emoji.split(' ')))
}

/// The emoji used most, filled up with the usual ones.
fn filled(mut used: Vec<String>, usual: impl Iterator<Item = &'static str>, count: usize) -> Vec<String> {
    used.truncate(count);
    for emoji in usual {
        if used.len() == count {
            break;
        }
        if !used.iter().any(|other| other == emoji) {
            used.push(emoji.to_owned());
        }
    }
    used
}

pub fn quick(used: Vec<String>) -> Quick {
    filled(used, QUICK.into_iter(), QUICK.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Write,
    React { message_id: i64 },
}

const USUAL: &str = "👍 ❤️ 😂 😮 😢 🙏 🔥 👏 🌹 🤲 💯 🎉 😭 😍 🥰 🤍 👌 💪";
const GROUPS: [(&str, &str); 7] = [
    ("Faces", "😀 😃 😄 😁 😆 😅 🤣 😊 😇 🙂 🙃 😉 😌 😍 🥰 😘 😗 😙 😚 😋 😛 😝 😜 🤪 🤨 🧐 🤓 😎 🥳 😏 😒 😞 😔 😟 😕 🙁 😣 😖 😫 😩 🥺 😭 😤 😠 😡 🤬 🤯 😳 🥵 🥶 😱 😨 😰 😥 😓 🤗 🤔 🤭 🤫 🤥 😶 😐 😑 😬 🙄 😯 😦 😧 😲 🥱 😴 🤤 😪 😵 🤐 🥴 🤢 🤮 🤧 😷 🤒 🤕 😈 💀 👻 🤖 😺 😸 😹 😻 😽 🙈 🙉 🙊"),
    ("Hands and people", "👋 🤚 ✋ 👌 🤏 ✌️ 🤞 🤟 🤘 🤙 👈 👉 👆 👇 ☝️ 👎 ✊ 👊 🤛 🤜 🙌 👐 🤝 ✍️ 💅 💪 👀 🧠 👂 👄 👶 👦 👧 👨 👩 🧔 👴 👵 🧕 👳 👮 👷 👩‍⚕️ 👨‍🎓 👩‍🏫 👨‍🍳 👨‍💻 🤷 🤦 🙋 🙅 🙆 💁 🚶 🏃 👨‍👩‍👧‍👦"),
    ("Hearts and signs", "🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 ✨ ⭐ 🌟 💫 💥 💢 💦 💤 ✅ ☑️ ✔️ ❌ ❗ ❓ ‼️ ⚠️ 🚫 ♻️ 🔴 🟠 🟡 🟢 🔵 🟣 ⚫ ⚪ 🕌 🕋 📿 ☪️"),
    ("Nature and food", "🌸 🌺 🌷 🌻 💐 🌴 🌵 🍀 🍁 🌙 ☀️ 🌤️ ☁️ 🌧️ ⛈️ ❄️ 🌈 🌊 🐶 🐱 🐰 🦊 🐻 🐼 🦁 🐪 🐎 🐑 🐦 🦅 🦋 🐝 🐢 🐟 🍎 🍊 🍋 🍌 🍉 🍇 🍓 🥭 🍍 🥑 🍅 🥔 🍞 🧀 🥚 🍗 🍔 🍟 🍕 🌮 🥗 🍚 🍜 🍰 🎂 🍫 🍩 🍪 ☕ 🍵 🥤 🧃"),
    ("Activities and travel", "⚽ 🏀 🏐 🎾 🏓 🥊 🏊 🚴 🏆 🥇 🎮 🎲 🧩 🎨 🎬 🎤 🎧 🎁 🎈 🎊 🚗 🚕 🚌 🚑 🚒 🚚 🏍️ 🚲 ✈️ 🚀 🚢 🚆 🏠 🏢 🏥 🏫 🏖️ ⛰️ 🏕️ 🗺️ 📍"),
    ("Objects", "📱 💻 ⌨️ 🖨️ 📷 📹 📞 ⏰ ⌛ 🔋 💡 🔦 💰 💵 💳 💎 🔑 🔒 🔓 🔨 🔧 ⚙️ 🧲 💊 💉 🩺 🧹 🧺 🛒 📦 📫 📝 ✏️ 📚 📖 📅 📊 📈 📉 📌 📎 ✂️ 🗑️ 🔍 🔔 🔕"),
    ("Flags", "🇪🇬 🇸🇦 🇦🇪 🇰🇼 🇶🇦 🇧🇭 🇴🇲 🇾🇪 🇮🇶 🇯🇴 🇵🇸 🇱🇧 🇸🇾 🇱🇾 🇹🇳 🇩🇿 🇲🇦 🇸🇩 🇲🇷 🇸🇴 🇩🇯 🇰🇲 🇹🇷 🇵🇰 🇮🇩 🇲🇾 🇮🇳 🇬🇧 🇺🇸 🇨🇦 🇫🇷 🇩🇪 🇮🇹 🇪🇸 🇵🇹 🇳🇱 🇧🇪 🇸🇪 🇳🇴 🇨🇭 🇦🇹 🇬🇷 🇷🇺 🇺🇦 🇨🇳 🇯🇵 🇰🇷 🇧🇷 🇦🇷 🇲🇽 🇦🇺 🇿🇦 🇳🇬 🏁 🚩 🏳️"),
];

const CELL: f32 = 44.0;
const HEADING: f32 = 30.0;
const PADDING: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Emoji,
    Stickers,
}

/// What a click in the panel chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Emoji(&'static str),
    /// One of those you use most, by its place.
    Often(usize),
    Tab(Tab),
    /// A sticker, by its place in the list.
    Sticker(usize),
    MakeSticker,
}

const TABS: f32 = 38.0;
const STICKER: f32 = 92.0;

pub struct EmojiPanel {
    pub purpose: Purpose,
    pub tab: Tab,
    pub stickers: Vec<Sticker>,
    pub often: Vec<String>,
    scroll: f32,
}

impl EmojiPanel {
    /// `used` are the emoji you react with, the most used first.
    pub fn new(purpose: Purpose, used: Vec<String>) -> Self {
        let often = filled(used, USUAL.split(' '), 18);
        Self { purpose, tab: Tab::Emoji, stickers: Vec::new(), often, scroll: 0.0 }
    }

    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.scroll = 0.0;
    }

    /// Sits above the message box.
    pub fn area(messages: Rect) -> Rect {
        let (width, height) = ((messages.width - 32.0).min(420.0), (messages.height - 16.0).min(330.0));
        Rect { x: messages.x + messages.width - width - 16.0, y: messages.bottom() - height - 4.0, width, height }
    }

    /// Reactions are emoji only, so that panel has no tabs.
    fn tabs(&self) -> f32 {
        if self.purpose == Purpose::Write { TABS } else { 0.0 }
    }

    fn content(&self, area: Rect) -> Rect {
        Rect { y: area.y + self.tabs(), height: area.height - self.tabs(), ..area }
    }

    /// Every sticker with its place, measured from the start of the list,
    /// after the button that makes one; and the line over each part.
    fn sticker_places(&self, area: Rect) -> (Vec<Rect>, Vec<(&'static str, f32)>) {
        let columns = (((area.width - 2.0 * PADDING) / STICKER) as usize).max(1);
        let side = (area.width - 2.0 * PADDING) / columns as f32;
        let cell = |column: usize, y: f32| Rect { x: PADDING + column as f32 * side, y, width: side, height: STICKER };
        let (mut places, mut lines) = (vec![cell(0, 6.0)], Vec::new());
        let (mut y, mut column, mut part) = (6.0, 1, None);
        for sticker in &self.stickers {
            if part != Some(sticker.section) {
                part = Some(sticker.section);
                y += STICKER;
                let name = match sticker.section {
                    Section::Favorites => "Favourites",
                    Section::Recent => "Just used",
                    Section::Saved => "Saved here",
                };
                lines.push((name, y));
                (y, column) = (y + HEADING, 0);
            } else if column == columns {
                (y, column) = (y + STICKER, 0);
            }
            places.push(cell(column, y));
            column += 1;
        }
        (places, lines)
    }

    /// The stickers in view now that are here, with their files.
    pub fn stickers_shown(&self, area: Rect) -> Vec<(i64, String)> {
        if self.tab != Tab::Stickers || self.purpose != Purpose::Write {
            return Vec::new();
        }
        let area = self.content(area);
        let (places, _) = self.sticker_places(area);
        let shown = places.iter().skip(1).zip(&self.stickers);
        let shown = shown.filter(|(cell, _)| cell.bottom() > self.scroll && cell.y < self.scroll + area.height);
        shown.filter_map(|(_, sticker)| Some((sticker.message_id, sticker.file.clone()?))).collect()
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect) {
        let area = self.content(area);
        let mut height = 0.0;
        match self.tab {
            Tab::Emoji => self.place(area.width, |_, cell| height = cell.bottom()),
            Tab::Stickers => height = self.sticker_places(area).0.last().map_or(0.0, Rect::bottom),
        }
        self.scroll = (self.scroll + delta).clamp(0.0, (height + PADDING - area.height).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Pick> {
        if y < area.y + self.tabs() {
            let is_left = x < area.x + area.width / 2.0;
            return Some(Pick::Tab(if is_left { Tab::Emoji } else { Tab::Stickers }));
        }
        let area = self.content(area);
        let (x, y) = (x - area.x, y - area.y + self.scroll);
        if self.tab == Tab::Stickers {
            let found = self.sticker_places(area).0.iter().position(|cell| cell.contains(x, y))?;
            return Some(match found {
                0 => Pick::MakeSticker,
                index => Pick::Sticker(index - 1),
            });
        }
        let mut found = None;
        self.place(area.width, |item, cell| {
            if !cell.contains(x, y) {
                return;
            }
            match item {
                Item::Emoji(emoji) => found = Some(Pick::Emoji(emoji)),
                Item::Often(index) => found = Some(Pick::Often(index)),
                Item::Heading(_) => {}
            }
        });
        found
    }

    /// `moving` holds the current picture of the stickers that move.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
        moving: &HashMap<i64, Rc<Pixels>>,
        art: &EmojiArt,
    ) -> Result<()> {
        let edge = Rect { x: area.x - 1.0, y: area.y - 1.0, width: area.width + 2.0, height: area.height + 2.0 };
        canvas.fill_rounded(edge, 15.0, theme.line)?;
        canvas.fill_rounded(area, 14.0, theme.panel)?;
        if self.tabs() > 0.0 {
            let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
            let half = area.width / 2.0;
            for (index, (tab, name)) in [(Tab::Emoji, "Emoji"), (Tab::Stickers, "Stickers")].into_iter().enumerate() {
                let label = engine.label(name, Style::Body, half)?;
                let x = area.x + index as f32 * half + (half - label.width) / 2.0;
                label.draw(&canvas.target, x, area.y + 8.0, if tab == self.tab { &ink } else { &muted });
                if tab == self.tab {
                    let line = Rect { x, y: area.y + TABS - 5.0, width: label.width, height: 3.0 };
                    canvas.fill_rounded(line, 1.5, theme.accent)?;
                }
            }
        }
        let area = self.content(area);
        if self.tab == Tab::Stickers {
            return canvas.clipped(area, || self.paint_stickers(canvas, engine, images, theme, area, moving));
        }
        let muted = canvas.brush(theme.muted)?;
        canvas.clipped(area, || {
            let mut result = Ok(());
            self.place(area.width, |item, cell| {
                let cell = Rect { x: area.x + cell.x, y: area.y + cell.y - self.scroll, ..cell };
                if result.is_err() || cell.bottom() < area.y || cell.y > area.bottom() {
                    return;
                }
                // Those still being drawn are left out; they come by themselves.
                let draw = |emoji: &str| match art.has(emoji) || !Self::knows(emoji) {
                    true => art.paint(canvas, engine, theme, emoji, cell),
                    false => Ok(()),
                };
                result = match item {
                    Item::Heading(name) => engine
                        .label(name, Style::Small, area.width)
                        .map(|label| label.draw(&canvas.target, cell.x, cell.y + 8.0, &muted)),
                    Item::Emoji(emoji) => draw(emoji),
                    Item::Often(index) => draw(&self.often[index]),
                };
            });
            result
        })
    }

    fn knows(emoji: &str) -> bool {
        all().any(|known| known == emoji)
    }

    fn paint_stickers(
        &self,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
        moving: &HashMap<i64, Rc<Pixels>>,
    ) -> Result<()> {
        let muted = canvas.brush(theme.muted)?;
        let (places, lines) = self.sticker_places(area);
        for (name, y) in lines {
            let y = area.y + y - self.scroll;
            engine.label(name, Style::Small, area.width - 30.0)?.draw(&canvas.target, area.x + PADDING + 4.0, y + 8.0, &muted);
        }
        for (index, cell) in places.into_iter().enumerate() {
            let cell = Rect { x: area.x + cell.x + 5.0, y: area.y + cell.y - self.scroll + 5.0, width: cell.width - 10.0, height: STICKER - 10.0 };
            if cell.bottom() < area.y || cell.y > area.bottom() {
                continue;
            }
            let Some(sticker) = index.checked_sub(1).map(|index| &self.stickers[index]) else {
                canvas.fill_rounded(cell, 10.0, theme.selected)?;
                let plus = engine.label(icon::ADD, Style::Icon, 40.0)?;
                plus.draw(&canvas.target, cell.x + (cell.width - plus.width) / 2.0, cell.y + 20.0, &canvas.brush(theme.accent)?);
                let text = engine.label("From a photo", Style::Small, cell.width)?;
                text.draw(&canvas.target, cell.x + (cell.width - text.width) / 2.0, cell.y + 50.0, &muted);
                continue;
            };
            let still = || images.sticker(sticker.message_id, sticker.file.as_deref());
            let shown = moving.get(&sticker.message_id).map(|frame| &**frame).or_else(still);
            match shown {
                Some(picture) => canvas.picture(cell.fit(picture.width, picture.height), 0.0, picture)?,
                None => canvas.fill_rounded(cell, 10.0, theme.selected)?,
            }
            if sticker.speaks {
                let mark = Rect { x: cell.x + cell.width - 21.0, y: cell.y, width: 23.0, height: 23.0 };
                canvas.fill_rounded(mark, 8.0, theme.accent)?;
                let symbol = engine.label(icon::SOUND_SMALL, Style::Small, 20.0)?;
                symbol.draw(&canvas.target, mark.x + (23.0 - symbol.width) / 2.0, mark.y + 3.0, &canvas.brush(theme.on_accent)?);
            }
        }
        Ok(())
    }
}

enum Item {
    Heading(&'static str),
    Emoji(&'static str),
    Often(usize),
}

impl EmojiPanel {
    /// Visits every item with its place, measured from the panel's corner.
    fn place(&self, width: f32, mut visit: impl FnMut(Item, Rect)) {
        let columns = (((width - 2.0 * PADDING) / CELL) as usize).max(1);
        let mut y = 4.0;
        visit(Item::Heading("You use most"), Rect { x: PADDING + 4.0, y, width, height: HEADING });
        y += HEADING;
        for index in 0..self.often.len() {
            let (x, row) = (PADDING + (index % columns) as f32 * CELL, (index / columns) as f32 * CELL);
            visit(Item::Often(index), Rect { x, y: y + row, width: CELL, height: CELL });
        }
        y += self.often.len().div_ceil(columns) as f32 * CELL;
        for (name, emojis) in GROUPS {
            visit(Item::Heading(name), Rect { x: PADDING + 4.0, y, width, height: HEADING });
            y += HEADING;
            let mut count = 0;
            for (at, emoji) in emojis.split(' ').enumerate() {
                let x = PADDING + (at % columns) as f32 * CELL;
                let row = (at / columns) as f32 * CELL;
                visit(Item::Emoji(emoji), Rect { x, y: y + row, width: CELL, height: CELL });
                count = at + 1;
            }
            y += count.div_ceil(columns) as f32 * CELL;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sticker_can_be_clicked_where_it_is_drawn() {
        let area = Rect { x: 300.0, y: 200.0, width: 420.0, height: 330.0 };
        let mut panel = EmojiPanel::new(Purpose::Write, Vec::new());
        let section = |id| match id {
            0..3 => Section::Favorites,
            3..12 => Section::Recent,
            _ => Section::Saved,
        };
        let sticker = |id| Sticker { message_id: id, hash: id.to_string(), favorite: false, speaks: false, file: Some(id.to_string()), section: section(id) };
        panel.stickers = (0..23).map(sticker).collect();
        assert_eq!(panel.hit(700.0, 210.0, area), Some(Pick::Tab(Tab::Stickers)));
        panel.show(Tab::Stickers);
        for index in 0..=23 {
            panel.scroll = 0.0;
            let (places, lines) = panel.sticker_places(panel.content(area));
            assert_eq!((places.len(), lines.len()), (24, 3));
            let cell = places[index];
            panel.scroll_by(cell.y - 40.0, area);
            let (x, y) = (area.x + cell.x + 30.0, area.y + TABS + cell.y - panel.scroll + 40.0);
            assert!(area.contains(x, y), "{index} can be scrolled into view");
            let expected = index.checked_sub(1).map_or(Pick::MakeSticker, Pick::Sticker);
            assert_eq!(panel.hit(x, y, area), Some(expected));
            assert!(index == 0 || panel.stickers_shown(area).iter().any(|(id, _)| *id == index as i64 - 1));
        }
        assert!(panel.stickers_shown(area).len() < 23, "only those in view move");
    }

    #[test]
    fn your_own_favourites_come_first_and_none_twice() {
        let used = || vec!["😭".to_owned(), "❤️".to_owned()];
        assert_eq!(quick(used()), ["😭", "❤️", "👍", "😂", "😮", "😢"]);
        assert_eq!(quick(Vec::new()), QUICK);
        let panel = EmojiPanel::new(Purpose::React { message_id: 1 }, used());
        assert_eq!((panel.often.len(), panel.often[0].as_str()), (18, "😭"));
        let area = Rect { x: 0.0, y: 0.0, width: 420.0, height: 330.0 };
        assert_eq!(panel.hit(PADDING + 20.0, HEADING + 20.0, area), Some(Pick::Often(0)));
    }

    /// Every emoji the panel offers is one drawing of the font.
    #[test]
    fn the_font_has_every_emoji_offered() {
        let engine = TextEngine::new(15.0).unwrap();
        let one = engine.label("😂", Style::Emoji, 400.0).unwrap().width;
        for emoji in all() {
            let width = engine.label(emoji, Style::Emoji, 400.0).unwrap().width;
            assert!((width - one).abs() < 2.0, "{emoji} is {width} wide, not {one}");
        }
    }

    #[test]
    #[ignore]
    fn one_emoji_speed() {
        let canvas = super::super::canvas::tests_surface(1350, 900, 120.0);
        let ink = canvas.brush(0xFFFFFF).unwrap();
        for size in [15.0, 26.0] {
            let engine = TextEngine::new(size).unwrap();
            for emoji in ["😂", "😂", "😂", "❤️", "❤️", "👍", "👍", "🙏", "ا", "ا"] {
                let begun = std::time::Instant::now();
                let label = engine.label(emoji, Style::Body, 90.0).unwrap();
                let made = begun.elapsed();
                unsafe { canvas.target.BeginDraw() };
                label.draw(&canvas.target, 40.0, 40.0, &ink);
                unsafe { canvas.target.EndDraw(None, None).unwrap() };
                println!("size {size} {}: layout {:.2} ms, drawing {:.2} ms", emoji.escape_unicode(), made.as_secs_f32() * 1e3, (begun.elapsed() - made).as_secs_f32() * 1e3);
            }
        }
    }

    /// `cargo test --profile measure --lib emoji_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn emoji_speed() {
        let theme = Theme::from_system();
        let canvas = super::super::canvas::tests_surface(1350, 900, 120.0);
        let engine = TextEngine::new(15.0).unwrap();
        let area = Rect { x: 300.0, y: 200.0, width: 420.0, height: 330.0 };
        let mut panel = EmojiPanel::new(Purpose::Write, Vec::new());
        let (send, receive) = std::sync::mpsc::channel();
        let folder = std::env::temp_dir().join("rustywhats-emoji-speed");
        std::fs::create_dir_all(&folder).unwrap();
        let mut wanted: Vec<String> = all().map(str::to_owned).collect();
        wanted.sort();
        wanted.dedup();
        let (mut art, mut id) = (EmojiArt::default(), 0);
        for round in ["drawing", "reading"] {
            let (send, begun) = (send.clone(), std::time::Instant::now());
            super::super::emoji_art::start(&folder, 120.0, wanted.clone(), move |drawn| drop(send.send(drawn)));
            let mut count = 0;
            while count < wanted.len() {
                let drawn = receive.recv().unwrap();
                count += drawn.len();
                art.add(drawn, || { id += 1; id });
            }
            println!("{round} {count}: {:.0} ms", begun.elapsed().as_secs_f32() * 1000.0);
            // The file is written just after the last part is handed over.
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        // As in the running program, where text has been drawn before.
        for style in [Style::Body, Style::Small] {
            engine.label("Warm أ", style, 90.0).unwrap();
        }
        panel.show(Tab::Stickers);
        panel.show(Tab::Emoji);
        let time = |panel: &EmojiPanel| {
            let begun = std::time::Instant::now();
            unsafe { canvas.target.BeginDraw() };
            panel.paint(&canvas, &engine, &Images::default(), &theme, area, &HashMap::new(), &art).unwrap();
            unsafe { canvas.target.EndDraw(None, None).unwrap() };
            begun.elapsed().as_secs_f32() * 1000.0
        };
        println!("opening {:.1} ms, again {:.1} ms", time(&panel), time(&panel));
        let mut first: Vec<f32> = (0..25).map(|_| { panel.scroll_by(90.0, area); time(&panel) }).collect();
        let mut again: Vec<f32> = (0..25).map(|_| { panel.scroll_by(-90.0, area); time(&panel) }).collect();
        first.sort_by(f32::total_cmp);
        again.sort_by(f32::total_cmp);
        println!("scrolling: first time {:.1} worst {:.1} ms, later {:.1} worst {:.1} ms", first[12], first[24], again[12], again[24]);
    }

    #[test]
    fn every_emoji_can_be_clicked_where_it_is_drawn() {
        let area = Rect { x: 300.0, y: 200.0, width: 420.0, height: 300.0 };
        let mut places = Vec::new();
        EmojiPanel::new(Purpose::Write, Vec::new()).place(area.width, |item, cell| {
            if let Item::Emoji(emoji) = item {
                places.push((emoji, cell));
            }
        });
        assert!(places.len() > 300);
        for (emoji, cell) in places {
            let mut panel = EmojiPanel::new(Purpose::Write, Vec::new());
            panel.scroll_by(cell.y - 50.0, area);
            let y = area.y + TABS + cell.y - panel.scroll + CELL / 2.0;
            assert!(area.contains(area.x + cell.x, y), "{emoji} can be scrolled into view");
            assert_eq!(panel.hit(area.x + cell.x + CELL / 2.0, y, area), Some(Pick::Emoji(emoji)));
        }
    }
}

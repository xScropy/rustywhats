//! The settings page: the look, what RustyWhats may do by itself, and accounts.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{FONTS, Style, TextEngine, USUAL_FONT, icon};
use super::theme::{Colors, Look, Theme};
use crate::accounts::Accounts;
use crate::store::{self, Kind, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Photos,
    Videos,
    Voice,
    Files,
    Stickers,
    Alerts,
    AlertText,
    Reactions,
    Tray,
    Motion,
    Typing,
    Details,
    Previews,
    KeepArchived,
    Spelling,
    Compact,
}

/// Larger files wait for a click, whatever is switched on.
const LARGEST: u64 = 25_000_000;
const COUNT: usize = 16;
/// Each with its name, where it is stored, and whether it starts on.
const ALL: [(Switch, &str, &str, bool); COUNT] = [
    (Switch::Photos, "Photos", "auto.photos", false),
    (Switch::Videos, "Videos", "auto.videos", false),
    (Switch::Voice, "Voice messages", "auto.voice", true),
    (Switch::Files, "Files", "auto.files", false),
    (Switch::Stickers, "Stickers", "auto.stickers", true),
    (Switch::Alerts, "Tell me about new messages", "alerts", true),
    (Switch::AlertText, "Show the message in the notice", "alerts.text", true),
    (Switch::Reactions, "Tell me about reactions", "alerts.reactions", true),
    (Switch::Tray, "Keep running beside the clock when closed", "tray", true),
    (Switch::Motion, "Moving stickers move by themselves", "motion", true),
    (Switch::Typing, "Show others when I am typing", "typing", true),
    (Switch::Details, "Details beside the chat, where there is room", "details", true),
    (Switch::Previews, "Links I send show a preview", "account.previews", true),
    (Switch::KeepArchived, "Archived chats stay archived", "account.keep_archived", true),
    (Switch::Spelling, "Underline words that look wrong", "spelling", true),
    (Switch::Compact, "Compact: chats and messages closer together", "compact", false),
];
const SIZE: &str = "size";
/// In percent, with how each is stored and shown.
const SIZES: [(u32, &str, &str); 6] =
    [(80, "80", "80%"), (90, "90", "90%"), (100, "100", "100%"), (110, "110", "110%"), (125, "125", "125%"), (150, "150", "150%")];
/// Of messages alone.
const WORDS: [f32; 5] = [13.0, 15.0, 17.0, 20.0, 24.0];
const COLORS: [(Colors, &str, &str); 3] =
    [(Colors::Green, "green", "WhatsApp"), (Colors::Blue, "blue", "Blue"), (Colors::Orange, "orange", "Orange")];
/// How long messages of new chats stay.
const LASTS: [(u32, &str); 4] = [(0, "Off"), (86_400, "24 hours"), (604_800, "7 days"), (7_776_000, "90 days")];
const LOOK: &str = "look";
const LOOKS: [(Look, &str); 3] = [(Look::System, "Like Windows"), (Look::Light, "Light"), (Look::Dark, "Dark")];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    on: [bool; COUNT],
    pub look: Look,
    /// How large everything is drawn, in percent.
    pub size: u32,
    pub colors: Colors,
    pub lasts: u32,
    pub font: String,
    /// Size of what people write.
    pub words: f32,
    /// Widths chosen for the columns.
    pub side: Option<f32>,
    pub beside: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { on: ALL.map(|(.., starts_on)| starts_on), look: Look::System, size: 100, colors: Colors::Green, lasts: 0, font: USUAL_FONT.into(), words: 15.0, side: None, beside: None }
    }
}

impl Settings {
    pub fn load(store: &Store) -> store::Result<Self> {
        let mut settings = Self::default();
        for (switch, _, key, _) in ALL {
            if let Some(value) = store.setting(key)? {
                settings.on[switch as usize] = value == "1";
            }
        }
        let size = store.setting(SIZE)?;
        settings.size = SIZES.iter().find(|(_, kept, _)| size.as_deref() == Some(kept)).map_or(100, |(size, ..)| *size);
        let colors = store.setting("colors")?;
        let kept = COLORS.iter().find(|(_, kept, _)| colors.as_deref() == Some(kept));
        settings.colors = kept.map_or(Colors::Green, |(colors, ..)| *colors);
        let own = colors.as_deref().and_then(|color| color.strip_prefix('#')).and_then(|color| u32::from_str_radix(color, 16).ok());
        if let Some(own) = own {
            settings.colors = Colors::Own(own & 0xFF_FFFF);
        }
        if let Some(font) = store.setting("font")?.filter(|font| FONTS.contains(&font.as_str())) {
            settings.font = font;
        }
        let number = |name| -> store::Result<Option<f32>> { Ok(store.setting(name)?.and_then(|value| value.parse().ok())) };
        settings.words = number("words")?.filter(|size| WORDS.contains(size)).unwrap_or(15.0);
        settings.side = number("side.width")?.filter(|width| *width > 100.0);
        settings.beside = number("beside.width")?.filter(|width| *width > 100.0);
        settings.lasts = store.setting("account.lasts")?.and_then(|seconds| seconds.parse().ok()).unwrap_or(0);
        let look = store.setting(LOOK)?;
        settings.look = match look.as_deref() {
            Some("light") => Look::Light,
            Some("dark") => Look::Dark,
            _ => Look::System,
        };
        Ok(settings)
    }

    pub fn is_on(&self, switch: Switch) -> bool {
        self.on[switch as usize]
    }

    /// Changes one and returns how to store it.
    pub fn flip(&mut self, switch: Switch) -> (&'static str, &'static str) {
        let value = &mut self.on[switch as usize];
        *value = !*value;
        (ALL[switch as usize].2, if *value { "1" } else { "0" })
    }

    pub fn set_look(&mut self, look: Look) -> (&'static str, &'static str) {
        self.look = look;
        let value = match look {
            Look::System => "system",
            Look::Light => "light",
            Look::Dark => "dark",
        };
        (LOOK, value)
    }

    pub fn set_colors(&mut self, colors: Colors) -> (&'static str, &'static str) {
        self.colors = colors;
        ("colors", COLORS.iter().find(|(one, ..)| *one == colors).map_or("green", |(_, kept, _)| kept))
    }

    /// Takes the nearest size there is.
    pub fn set_size(&mut self, wanted: u32) -> (&'static str, &'static str) {
        let (size, kept, _) = SIZES.into_iter().min_by_key(|(size, ..)| size.abs_diff(wanted)).unwrap_or(SIZES[2]);
        self.size = size;
        (SIZE, kept)
    }

    /// The next larger or smaller size, or the usual one for 0.
    pub fn size_after(&self, step: isize) -> u32 {
        let at = SIZES.iter().position(|(size, ..)| *size == self.size).unwrap_or(2);
        if step == 0 { 100 } else { SIZES[at.saturating_add_signed(step).min(SIZES.len() - 1)].0 }
    }

    /// Whether a file comes by itself, without a click.
    pub fn fetches(&self, kind: Kind, size: u64) -> bool {
        let switch = match kind {
            Kind::Photo => Switch::Photos,
            Kind::Video => Switch::Videos,
            Kind::Voice | Kind::Audio => Switch::Voice,
            Kind::File => Switch::Files,
            Kind::Sticker => Switch::Stickers,
            _ => return false,
        };
        self.is_on(switch) && size <= LARGEST
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Close,
    Flip(Switch),
    Look(Look),
    Size(u32),
    Colors(Colors),
    Lasts(u32),
    /// Size of the words in messages.
    Words(f32),
    /// Questions for one of many.
    Font,
    OwnColor,
    Background,
    SaveFolder,
    /// Opens another account, by its place in the list.
    Account(usize),
    AddAccount,
    /// Asks what to do with the chats before logging out.
    AskLogOut,
    LogOut { delete_chats: bool },
    StayLoggedIn,
}

#[derive(Default)]
pub struct SettingsPage {
    scroll: f32,
    pub leaving: bool,
}

/// What the page is drawn from.
pub struct Shown<'a> {
    pub settings: &'a Settings,
    /// Missing where there is no real account, as in tests.
    pub accounts: Option<&'a Accounts>,
    pub can_log_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Heading(&'static str),
    Note(&'static str),
    Looks,
    Sizes,
    Colors,
    Lasts,
    Words,
    Switch(Switch),
    Account(usize),
    Button(&'static str, Press),
}

impl Item {
    fn height(self) -> f32 {
        match self {
            Self::Heading(_) => 52.0,
            Self::Note(_) => 28.0,
            Self::Account(_) => 66.0,
            _ => 54.0,
        }
    }
}

const TOP: f32 = 60.0;

fn column(area: Rect) -> Rect {
    let width = (area.width - 40.0).clamp(100.0, 480.0);
    Rect { x: area.x + (area.width - width) / 2.0, y: area.y + TOP, width, height: (area.height - TOP).max(0.0) }
}

fn close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
}

fn part_place(row: Rect, index: usize, count: usize) -> Rect {
    let width = row.width / count as f32;
    Rect { x: row.x + index as f32 * width + 4.0, y: row.y + 4.0, width: width - 8.0, height: row.height - 8.0 }
}

impl SettingsPage {
    fn items(&self, shown: &Shown) -> Vec<Item> {
        let mut items = vec![
            Item::Heading("Look"),
            Item::Looks,
            Item::Colors,
            Item::Button("A colour of my own…", Press::OwnColor),
            Item::Button("Picture behind the messages…", Press::Background),
            Item::Button("Font…", Press::Font),
            Item::Note("Size of the words in messages"),
            Item::Words,
            Item::Note("Size of everything. Ctrl with + or - changes it too."),
            Item::Sizes,
            Item::Switch(Switch::Compact),
            Item::Switch(Switch::Details),
            Item::Switch(Switch::Motion),
            Item::Switch(Switch::Spelling),
            Item::Heading("Notices"),
        ];
        items.extend([Switch::Alerts, Switch::AlertText, Switch::Reactions, Switch::Tray].map(Item::Switch));
        items.push(Item::Heading("Privacy"));
        items.push(Item::Switch(Switch::Typing));
        items.push(Item::Heading("WhatsApp, on your phone too"));
        items.extend([Switch::Previews, Switch::KeepArchived].map(Item::Switch));
        items.push(Item::Note("Messages of new chats disappear after"));
        items.push(Item::Lasts);
        items.push(Item::Heading("Download by itself"));
        items.push(Item::Note("For messages on screen, up to 25 MB each. The rest wait for a click."));
        items.extend(
            [Switch::Photos, Switch::Videos, Switch::Voice, Switch::Files, Switch::Stickers].map(Item::Switch),
        );
        items.push(Item::Button("Where files are saved, and what is on its way…", Press::SaveFolder));
        let Some(accounts) = shown.accounts else { return items };
        items.push(Item::Heading("Accounts"));
        items.push(Item::Note("Only the open account sends and receives. Click another to change to it."));
        items.extend((0..accounts.list().len()).map(Item::Account));
        items.push(Item::Button("Add another account", Press::AddAccount));
        if self.leaving {
            items.push(Item::Heading("Log out of this account?"));
            items.push(Item::Note("Your phone keeps everything. You can link this computer again later."));
            items.push(Item::Button("Log out and keep the chats on this computer", Press::LogOut { delete_chats: false }));
            items.push(Item::Button("Log out and delete the chats from this computer", Press::LogOut { delete_chats: true }));
            items.push(Item::Button("Stay logged in", Press::StayLoggedIn));
        } else if shown.can_log_out {
            items.push(Item::Button("Log out…", Press::AskLogOut));
        }
        items
    }

    /// Each line with its place in the window.
    fn places(&self, shown: &Shown, area: Rect) -> Vec<(Item, Rect)> {
        let column = column(area);
        let mut y = column.y - self.scroll;
        self.items(shown)
            .into_iter()
            .map(|item| {
                let place = Rect { y, height: item.height() - 6.0, ..column };
                y += item.height();
                (item, place)
            })
            .collect()
    }

    pub fn scroll_by(&mut self, delta: f32, shown: &Shown, area: Rect) {
        let height: f32 = self.items(shown).into_iter().map(Item::height).sum();
        self.scroll = (self.scroll + delta).clamp(0.0, (height + 24.0 - column(area).height).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, shown: &Shown, area: Rect) -> Option<Press> {
        if close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if !column(area).contains(x, y) {
            return None;
        }
        let (item, place) = self.places(shown, area).into_iter().find(|(_, place)| place.contains(x, y))?;
        match item {
            Item::Switch(switch) => Some(Press::Flip(switch)),
            Item::Account(index) => {
                let is_open = shown.accounts.is_some_and(|accounts| accounts.open_index() == index);
                (!is_open).then_some(Press::Account(index))
            }
            Item::Button(_, press) => Some(press),
            Item::Looks => LOOKS
                .iter()
                .enumerate()
                .find(|(index, _)| part_place(place, *index, LOOKS.len()).contains(x, y))
                .map(|(_, (look, _))| Press::Look(*look)),
            Item::Colors => COLORS
                .into_iter()
                .enumerate()
                .find(|(index, _)| part_place(place, *index, COLORS.len()).contains(x, y))
                .map(|(_, (colors, ..))| Press::Colors(colors)),
            Item::Words => WORDS
                .into_iter()
                .enumerate()
                .find(|(index, _)| part_place(place, *index, WORDS.len()).contains(x, y))
                .map(|(_, size)| Press::Words(size)),
            Item::Lasts => LASTS
                .into_iter()
                .enumerate()
                .find(|(index, _)| part_place(place, *index, LASTS.len()).contains(x, y))
                .map(|(_, (seconds, _))| Press::Lasts(seconds)),
            Item::Sizes => SIZES
                .iter()
                .enumerate()
                .find(|(index, _)| part_place(place, *index, SIZES.len()).contains(x, y))
                .map(|(_, (size, ..))| Press::Size(*size)),
            Item::Heading(_) | Item::Note(_) => None,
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
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let (accent, on_accent) = (canvas.brush(theme.accent)?, canvas.brush(theme.on_accent)?);
        let target = &canvas.target;
        let column = column(area);
        engine.label("Settings", Style::Strong, column.width)?.draw(target, column.x, area.y + 22.0, &ink);
        let place = close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 10.0, &muted);
        let list = Rect { x: area.x, width: area.width, ..column };
        let paint_part = |part: Rect, name: &str, chosen: bool| -> Result<()> {
            if chosen {
                canvas.fill_rounded(part, 9.0, theme.accent)?;
            }
            let label = engine.label(name, Style::Body, part.width - 8.0)?;
            let x = part.x + (part.width - label.width) / 2.0;
            label.draw(target, x, part.y + 9.0, if chosen { &on_accent } else { &ink });
            Ok(())
        };
        canvas.clipped(list, || {
            for (item, place) in self.places(shown, area) {
                if place.bottom() < list.y || place.y > list.bottom() {
                    continue;
                }
                match item {
                    Item::Heading(text) => {
                        engine.label(text, Style::Strong, place.width)?.draw(target, place.x, place.y + 20.0, &accent);
                    }
                    Item::Note(text) => {
                        engine.label(text, Style::Small, place.width)?.draw(target, place.x, place.y, &muted);
                    }
                    Item::Looks => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        for (index, (look, name)) in LOOKS.into_iter().enumerate() {
                            paint_part(part_place(place, index, LOOKS.len()), name, look == shown.settings.look)?;
                        }
                    }
                    Item::Colors => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        for (index, (colors, _, name)) in COLORS.into_iter().enumerate() {
                            paint_part(part_place(place, index, COLORS.len()), name, colors == shown.settings.colors)?;
                        }
                    }
                    Item::Words => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        for (index, (size, name)) in WORDS.into_iter().zip(["Small", "Usual", "Large", "Larger", "Largest"]).enumerate() {
                            paint_part(part_place(place, index, WORDS.len()), name, size == shown.settings.words)?;
                        }
                    }
                    Item::Lasts => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        for (index, (seconds, name)) in LASTS.into_iter().enumerate() {
                            paint_part(part_place(place, index, LASTS.len()), name, seconds == shown.settings.lasts)?;
                        }
                    }
                    Item::Sizes => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        for (index, (size, _, name)) in SIZES.into_iter().enumerate() {
                            paint_part(part_place(place, index, SIZES.len()), name, size == shown.settings.size)?;
                        }
                    }
                    Item::Switch(switch) => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        let name = engine.label(ALL[switch as usize].1, Style::Body, place.width - 90.0)?;
                        name.draw(target, place.x + 16.0, place.y + 13.0, &ink);
                        paint_switch(canvas, theme, place, shown.settings.is_on(switch))?;
                    }
                    Item::Account(index) => {
                        let Some(accounts) = shown.accounts else { continue };
                        let account = &accounts.list()[index];
                        let is_open = index == accounts.open_index();
                        canvas.fill_rounded(place, 12.0, if is_open { theme.selected } else { theme.panel })?;
                        let name = if account.jid.is_empty() { "Not linked yet" } else { &account.name };
                        let face = Rect { x: place.x + 12.0, y: place.y + 10.0, width: 40.0, height: 40.0 };
                        avatar::paint(canvas, engine, images, &account.jid, name, face)?;
                        engine.label(name, Style::Body, place.width - 170.0)?.draw(target, place.x + 66.0, place.y + 9.0, &ink);
                        let number = account.jid.split_once("@s.").map_or(String::new(), |(digits, _)| format!("+{digits}"));
                        let detail = engine.label(&number, Style::Small, place.width - 170.0)?;
                        detail.draw(target, place.x + 66.0, place.y + 32.0, &muted);
                        if is_open {
                            let label = engine.label("Open", Style::Small, 80.0)?;
                            label.draw(target, place.x + place.width - label.width - 16.0, place.y + 21.0, &accent);
                        }
                    }
                    Item::Button(text, press) => {
                        canvas.fill_rounded(place, 12.0, theme.panel)?;
                        let deletes = press == Press::LogOut { delete_chats: true };
                        let tone = canvas.brush(if deletes { theme.recording } else { theme.ink })?;
                        engine.label(text, Style::Body, place.width - 32.0)?.draw(target, place.x + 16.0, place.y + 13.0, &tone);
                    }
                }
            }
            Ok(())
        })
    }
}

pub(super) fn paint_switch(canvas: &Canvas, theme: &Theme, row: Rect, on: bool) -> Result<()> {
    let track = Rect { x: row.x + row.width - 58.0, y: row.y + 13.0, width: 42.0, height: 22.0 };
    canvas.fill_rounded(track, 8.0, if on { theme.accent } else { theme.line })?;
    let x = if on { track.x + track.width - 20.0 } else { track.x + 3.0 };
    let knob = Rect { x, y: track.y + 3.0, width: 17.0, height: 16.0 };
    canvas.fill_rounded(knob, 6.0, if on { theme.on_accent } else { theme.muted })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 300.0, y: 0.0, width: 500.0, height: 600.0 };

    #[test]
    fn choices_are_kept_and_large_files_wait() {
        let mut store = Store::in_memory().unwrap();
        let mut settings = Settings::load(&store).unwrap();
        assert!(settings.fetches(Kind::Voice, 0) && !settings.fetches(Kind::Photo, 0));
        for (key, value) in [settings.flip(Switch::Photos), settings.flip(Switch::Voice), settings.set_look(Look::Dark), settings.set_size(124), settings.set_colors(Colors::Orange)] {
            store.set_setting(key, value).unwrap();
        }
        assert_eq!(Settings::load(&store).unwrap(), settings);
        store.set_setting("colors", "#7f3fbf").unwrap();
        store.set_setting("font", "No such font").unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!((loaded.colors, loaded.font.as_str()), (Colors::Own(0x7F3FBF), USUAL_FONT));
        assert_eq!((settings.size, settings.size_after(1), settings.size_after(-1), settings.size_after(0)), (125, 150, 110, 100));
        settings.set_size(150);
        assert_eq!(settings.size_after(1), 150, "no larger than the largest");
        assert!(settings.fetches(Kind::Photo, LARGEST) && !settings.fetches(Kind::Photo, LARGEST + 1));
        assert!(!settings.fetches(Kind::Voice, 0) && !settings.fetches(Kind::Text, 0));
    }

    /// Scrolls through the page and collects everything a click can do.
    fn presses(page: &mut SettingsPage, shown: &Shown) -> Vec<Press> {
        let mut found = Vec::new();
        for _ in 0..60 {
            for y in (TOP as i32 + 2..598).step_by(8) {
                for x in (320..790).step_by(30) {
                    if let Some(press) = page.hit(x as f32, y as f32, shown, AREA)
                        && !found.contains(&press)
                    {
                        found.push(press);
                    }
                }
            }
            page.scroll_by(60.0, shown, AREA);
        }
        found
    }

    #[test]
    fn everything_can_be_reached_and_logging_out_asks_first() {
        for (index, (switch, ..)) in ALL.into_iter().enumerate() {
            assert_eq!(switch as usize, index, "the list follows the enum");
        }
        let accounts = Accounts::load(std::env::temp_dir().join("rustywhats-no-such-folder"));
        let settings = Settings::default();
        let shown = Shown { settings: &settings, accounts: Some(&accounts), can_log_out: true };
        let mut page = SettingsPage::default();
        let found = presses(&mut page, &shown);
        assert!(ALL.iter().all(|(switch, ..)| found.contains(&Press::Flip(*switch))));
        assert!(LOOKS.iter().all(|(look, _)| found.contains(&Press::Look(*look))));
        assert!(WORDS.iter().all(|size| found.contains(&Press::Words(*size))));
        assert!([Press::Font, Press::OwnColor, Press::Background].iter().all(|press| found.contains(press)));
        assert!(LASTS.iter().all(|(seconds, _)| found.contains(&Press::Lasts(*seconds))));
        assert!(COLORS.iter().all(|(colors, ..)| found.contains(&Press::Colors(*colors))));
        assert!(SIZES.iter().all(|(size, ..)| found.contains(&Press::Size(*size))));
        assert!(found.contains(&Press::AddAccount) && found.contains(&Press::AskLogOut));
        assert!(!found.contains(&Press::Account(0)), "the open account has nothing to change to");
        assert!(!found.iter().any(|press| matches!(press, Press::LogOut { .. })));
        page.leaving = true;
        let found = presses(&mut page, &shown);
        assert!(found.contains(&Press::LogOut { delete_chats: false }) && found.contains(&Press::StayLoggedIn));
    }
}

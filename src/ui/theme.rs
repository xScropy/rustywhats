//! RustyWhats's own colours, in a light and a dark set.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub page: u32,
    pub panel: u32,
    /// The strip on the far left, and boxes to type in.
    pub rail: u32,
    pub field: u32,
    pub selected: u32,
    pub line: u32,
    pub mine: u32,
    pub theirs: u32,
    pub recording: u32,
    pub quote_mine: u32,
    /// The time and other small things in your bubbles.
    pub mine_muted: u32,
    /// The name in an answer of yours.
    pub quote_name: u32,
    pub quote_theirs: u32,
    /// Behind a name in a message, and behind your own.
    pub mention: u32,
    pub mention_me: u32,
}

const LIGHT_ORANGE: Theme = Theme {
    dark: false,
    ink: 0x1E2A3A,
    muted: 0x5B6B80,
    accent: 0xB4611C,
    on_accent: 0xFFFFFF,
    page: 0xF1F3F7,
    panel: 0xFBFCFD,
    rail: 0xE4E9F0,
    field: 0xE8ECF2,
    selected: 0xDDE4ED,
    line: 0xDFE5EC,
    mine: 0xF6DDB0,
    theirs: 0xFFFFFF,
    recording: 0xC0392B,
    quote_mine: 0xEDCF98,
    mine_muted: 0x5B6B80,
    quote_name: 0x8A4710,
    quote_theirs: 0xEEF2F6,
    mention: 0xCFE0F2,
    mention_me: 0xFFC97A,
};

const DARK_ORANGE: Theme = Theme {
    dark: true,
    ink: 0xE8ECF2,
    muted: 0x9AA8BA,
    accent: 0xE5A04C,
    on_accent: 0x1B1206,
    page: 0x141B25,
    panel: 0x1A2330,
    rail: 0x10161F,
    field: 0x243041,
    selected: 0x2C3A4C,
    line: 0x2A3646,
    mine: 0x5C4522,
    theirs: 0x253142,
    recording: 0xF0705F,
    quote_mine: 0x4A3618,
    mine_muted: 0x9AA8BA,
    quote_name: 0xE5A04C,
    quote_theirs: 0x1D2735,
    mention: 0x33506E,
    mention_me: 0x9A5B1C,
};

const LIGHT_BLUE: Theme = Theme {
    accent: 0x2A7ABF,
    page: 0xE7EDF3,
    panel: 0xFFFFFF,
    rail: 0xDCE5EE,
    field: 0xEEF2F6,
    selected: 0xD5E6F6,
    line: 0xDCE3EA,
    mine: 0xD9ECFC,
    quote_mine: 0xC3DEF5,
    mine_muted: 0x50667D,
    quote_name: 0x1F659F,
    mention_me: 0xA9D2F5,
    ..LIGHT_ORANGE
};

const DARK_BLUE: Theme = Theme {
    ink: 0xF1F5F9,
    muted: 0x8B9DB0,
    accent: 0x4A90D2,
    on_accent: 0xFFFFFF,
    page: 0x0E1621,
    panel: 0x17212B,
    rail: 0x0D141D,
    field: 0x232E3C,
    selected: 0x2B4763,
    line: 0x101A25,
    mine: 0x2B5278,
    theirs: 0x182533,
    quote_mine: 0x234666,
    mine_muted: 0xA9C4DE,
    quote_name: 0x8FC7F7,
    quote_theirs: 0x213040,
    mention: 0x2C4D6E,
    mention_me: 0x35689A,
    ..DARK_ORANGE
};

const LIGHT_GREEN: Theme = Theme {
    ink: 0x111B21,
    muted: 0x5F6F79,
    accent: 0x008069,
    page: 0xEFEAE2,
    panel: 0xFFFFFF,
    rail: 0xF0F2F5,
    field: 0xF0F2F5,
    selected: 0xE3E8EB,
    line: 0xE1E5E8,
    mine: 0xD9FDD3,
    quote_mine: 0xCBF0C5,
    mine_muted: 0x556B5E,
    quote_name: 0x06705C,
    quote_theirs: 0xF3F5F6,
    mention: 0xD3E9F7,
    mention_me: 0xA6E5C3,
    ..LIGHT_ORANGE
};

const DARK_GREEN: Theme = Theme {
    ink: 0xE9EDEF,
    muted: 0x8D9DA7,
    accent: 0x00A884,
    on_accent: 0x081318,
    page: 0x0B141A,
    panel: 0x111B21,
    rail: 0x0A1217,
    field: 0x202C33,
    selected: 0x2A3942,
    line: 0x222E35,
    mine: 0x005C4B,
    theirs: 0x202C33,
    quote_mine: 0x034C3F,
    mine_muted: 0xA3C7BF,
    quote_name: 0x3FDDB4,
    quote_theirs: 0x18242A,
    mention: 0x1F4A5C,
    mention_me: 0x0A7A63,
    ..DARK_ORANGE
};

/// Which set to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colors {
    /// Those people know from WhatsApp.
    Green,
    Blue,
    Orange,
    /// Made around a colour of your choice.
    Own(u32),
}

impl Theme {
    pub fn choose(look: Look, colors: Colors) -> Self {
        let dark = match look {
            Look::System => system_is_dark(),
            Look::Light => false,
            Look::Dark => true,
        };
        match (dark, colors) {
            (false, Colors::Green) => LIGHT_GREEN,
            (true, Colors::Green) => DARK_GREEN,
            (false, Colors::Blue) => LIGHT_BLUE,
            (true, Colors::Blue) => DARK_BLUE,
            (false, Colors::Orange) => LIGHT_ORANGE,
            (true, Colors::Orange) => DARK_ORANGE,
            (dark, Colors::Own(color)) => around(color, dark),
        }
    }

    pub fn from_system() -> Self {
        Self::choose(Look::System, Colors::Green)
    }
}

/// How bright a colour looks, from 0 to 1.
fn brightness(rgb: u32) -> f32 {
    let part = |shift: u32| ((rgb >> shift & 0xFF) as f32 / 255.0).powf(2.2);
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
}

/// How well two colours can be told apart, from 1 to 21.
fn contrast(one: u32, other: u32) -> f32 {
    let (one, other) = (brightness(one) + 0.05, brightness(other) + 0.05);
    one.max(other) / one.min(other)
}

fn mix(one: u32, other: u32, part: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |rgb, shift| {
        let (a, b) = ((one >> shift & 0xFF) as f32, (other >> shift & 0xFF) as f32);
        rgb | ((a + (b - a) * part).round() as u32) << shift
    })
}

/// Everything coloured comes from one colour, made lighter or darker until
/// it can be read on the panels.
fn around(color: u32, dark: bool) -> Theme {
    let base = if dark { DARK_GREEN } else { LIGHT_GREEN };
    let away = if dark { 0xFFFFFF } else { 0x000000 };
    let accent = (0..=10).map(|step| mix(color, away, step as f32 * 0.08)).find(|tone| contrast(*tone, base.panel) >= 4.0);
    let accent = accent.unwrap_or(base.ink);
    let on_accent = if contrast(accent, 0xFFFFFF) >= 3.0 { 0xFFFFFF } else { 0x101418 };
    // As strong as the words on it allow.
    let mine = (0..=5).map(|step| mix(accent, base.panel, if dark { 0.62 } else { 0.80 } + step as f32 * 0.04)).find(|mine| contrast(base.ink, *mine) >= 5.0);
    let mine = mine.unwrap_or(base.theirs);
    Theme {
        accent,
        on_accent,
        mine,
        quote_mine: mix(mine, base.panel, if dark { 0.25 } else { 0.0 }).min(if dark { u32::MAX } else { mix(mine, 0x000000, 0.06) }),
        quote_name: mix(accent, away, 0.35),
        mine_muted: mix(base.ink, mine, 0.35),
        mention: mix(accent, base.panel, 0.7),
        mention_me: mix(accent, base.panel, 0.45),
        ..base
    }
}

impl Theme {
    /// The same in another colour, for one chat.
    pub fn colored(&self, color: u32) -> Self {
        around(color, self.dark)
    }
}

/// The Windows "app mode" setting.
fn system_is_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && light == 0
}

pub fn color(rgb: u32) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r: channel(16), g: channel(8), b: channel(0), a: 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_colour_gives_a_look_that_can_be_read() {
        for color in [0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x7F3FBF, 0x808080] {
            for dark in [false, true] {
                let theme = around(color, dark);
                let pairs = [
                    ("accent", theme.accent, theme.panel, 3.9),
                    ("on accent", theme.on_accent, theme.accent, 2.9),
                    ("mine", theme.ink, theme.mine, 4.5),
                    ("small", theme.mine_muted, theme.mine, 2.8),
                    ("name", theme.quote_name, theme.quote_mine, 2.8),
                ];
                for (what, one, other, least) in pairs {
                    assert!(contrast(one, other) >= least, "{what} of {color:06x} dark {dark}: {}", contrast(one, other));
                }
            }
        }
    }
}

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
    pub quote_theirs: u32,
    /// Behind a name in a message, and behind your own.
    pub mention: u32,
    pub mention_me: u32,
}

const LIGHT: Theme = Theme {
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
    quote_theirs: 0xEEF2F6,
    mention: 0xCFE0F2,
    mention_me: 0xFFC97A,
};

const DARK: Theme = Theme {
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
    quote_theirs: 0x1D2735,
    mention: 0x33506E,
    mention_me: 0x9A5B1C,
};

/// Which set to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    System,
    Light,
    Dark,
}

impl Theme {
    pub fn choose(look: Look) -> Self {
        match look {
            Look::System => Self::from_system(),
            Look::Light => LIGHT,
            Look::Dark => DARK,
        }
    }

    /// Follows the Windows "app mode" setting.
    pub fn from_system() -> Self {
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
        if read.is_ok() && light == 0 { DARK } else { LIGHT }
    }
}

pub fn color(rgb: u32) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r: channel(16), g: channel(8), b: channel(0), a: 1.0 }
}

//! Google's Noto emoji, used in place of the ones Windows has. The font is
//! part of the program, so nothing is installed.

use std::sync::OnceLock;

use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, PCWSTR, Result, w};

static FONT: &[u8] = include_bytes!("../../assets/NotoColorEmoji.ttf");
pub const FAMILY: PCWSTR = w!("Noto Color Emoji");

/// Where emoji are found among the characters. Anything here the font does not
/// have, such as arrows and ticks, is looked for in Windows' fonts next.
const RANGES: [(u32, u32); 9] = [
    (0x1F000, 0x1FAFF),
    (0x2600, 0x27BF),
    (0x2300, 0x23FF),
    (0x2B00, 0x2BFF),
    (0x2194, 0x21AA),
    (0x25AA, 0x25FE),
    (0x2934, 0x2935),
    (0xFE0F, 0xFE0F),
    (0xE0020, 0xE007F),
];
/// The drawings fill their space more than letters do.
const SCALE: f32 = 0.92;

pub struct EmojiFont {
    pub collection: IDWriteFontCollection,
    pub fallback: IDWriteFontFallback,
}

// DirectWrite's shared objects may be used from any thread.
unsafe impl Send for EmojiFont {}
unsafe impl Sync for EmojiFont {}

/// The font, ready to use, or nothing on a Windows too old for it.
pub fn get(factory: &IDWriteFactory) -> Option<&'static EmojiFont> {
    static LOADED: OnceLock<Option<EmojiFont>> = OnceLock::new();
    LOADED.get_or_init(|| unsafe { load(factory) }.ok()).as_ref()
}

unsafe fn load(factory: &IDWriteFactory) -> Result<EmojiFont> {
    unsafe {
        let factory: IDWriteFactory5 = factory.cast()?;
        let loader = factory.CreateInMemoryFontFileLoader()?;
        factory.RegisterFontFileLoader(&loader)?;
        // Naming an owner keeps Windows from copying the font: it is part of
        // the program and stays where it is.
        let file = loader.CreateInMemoryFontFileReference(&factory, FONT.as_ptr().cast(), FONT.len() as u32, &factory)?;
        let set = factory.CreateFontSetBuilder()?;
        set.AddFontFile(&file)?;
        let collection = factory.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?;
        let fallback = factory.CreateFontFallbackBuilder()?;
        let ranges = RANGES.map(|(first, last)| DWRITE_UNICODE_RANGE { first, last });
        fallback.AddMapping(&ranges, &[FAMILY.as_ptr()], &collection, None, None, SCALE)?;
        fallback.AddMappings(&factory.GetSystemFontFallback()?)?;
        Ok(EmojiFont { collection: collection.cast()?, fallback: fallback.CreateFontFallback()? })
    }
}

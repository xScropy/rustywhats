//! How people and groups look: their picture, or a coloured tile with their
//! initial, and a name colour that stays the same everywhere.

use std::collections::HashMap;

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::images::{Images, Key};
use super::text::{Style, TextEngine};
use super::theme::Theme;

/// Tiles, readable under white text.
const TILES: [u32; 8] =
    [0x3F6C8F, 0x8A5A44, 0x5B6F3E, 0x7A4F7C, 0x2F7472, 0x9A5B2B, 0x4F5B93, 0x96485A];
/// Names on light and dark bubbles, far enough apart to tell people by colour.
const NAMES_LIGHT: [u32; 8] =
    [0x1F6FA8, 0xB0431E, 0x4C7A12, 0x8A3FA0, 0x0F7F7A, 0x9A6400, 0x4A55C0, 0xB8306A];
const NAMES_DARK: [u32; 8] =
    [0x7CC4F5, 0xF59A7A, 0xA9D46A, 0xD9A0F0, 0x6ADBD2, 0xF0C05A, 0xA9B2FF, 0xFF9AC0];

/// The same address always gives the same number, on every computer.
fn pick(jid: &str) -> usize {
    let hash = jid.bytes().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01B3)
    });
    (hash >> 32) as usize % TILES.len()
}

pub fn name_color(tone: usize, theme: &Theme) -> u32 {
    let names = if theme.dark { NAMES_DARK } else { NAMES_LIGHT };
    names[tone % names.len()]
}

/// Hands out colours in a group: each person keeps theirs, and no two share
/// one until all are taken.
#[derive(Default)]
pub struct Tones(HashMap<String, usize>);

impl Tones {
    pub fn of(&mut self, jid: &str) -> usize {
        if let Some(tone) = self.0.get(jid) {
            return *tone;
        }
        let count = NAMES_DARK.len();
        let mut used = vec![0; count];
        self.0.values().for_each(|tone| used[*tone] += 1);
        // Their usual colour if it is among the least used, else the next.
        let least = used.iter().min().copied().unwrap_or(0);
        let first = pick(jid);
        let tone = (0..count).map(|step| (first + step) % count).find(|tone| used[*tone] == least).unwrap_or(first);
        self.0.insert(jid.to_owned(), tone);
        tone
    }
}

pub fn paint(
    canvas: &Canvas,
    engine: &TextEngine,
    images: &Images,
    jid: &str,
    name: &str,
    place: Rect,
) -> Result<()> {
    let radius = (place.width * 0.24).round();
    if let Some(picture) = images.get(&Key::Profile(jid.to_owned())) {
        return canvas.picture(place, radius, picture);
    }
    canvas.fill_rounded(place, radius, TILES[pick(jid)])?;
    let initial = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('#').to_uppercase().to_string();
    let style = if place.width < 36.0 { Style::Small } else { Style::Strong };
    let line = if place.width < 36.0 { 16.0 } else { 21.0 };
    let label = engine.label(&initial, style, place.width)?;
    let (x, y) = (place.x + (place.width - label.width) / 2.0, place.y + (place.height - line) / 2.0);
    label.draw(&canvas.target, x, y, &canvas.brush(0xFFFFFF)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_in_a_group_do_not_share_a_colour_until_all_are_used() {
        let mut tones = Tones::default();
        let people: Vec<String> = (0..16).map(|n| format!("9665000000{n:02}@s.whatsapp.net")).collect();
        let given: Vec<usize> = people.iter().map(|jid| tones.of(jid)).collect();
        for half in given.chunks(8) {
            let mut half = half.to_vec();
            half.sort();
            assert_eq!(half, (0..8).collect::<Vec<_>>());
        }
        assert_eq!(given, people.iter().map(|jid| tones.of(jid)).collect::<Vec<_>>());
    }
}

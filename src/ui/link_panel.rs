//! The screen for linking a phone.

use qrcodegen::{QrCode, QrCodeEcc};
use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::text::{Style, TextEngine};
use super::theme::Theme;

const STEPS: [&str; 3] = [
    "1.  Open WhatsApp on your phone",
    "2.  Go to Settings, then Linked devices",
    "3.  Tap Link a device and scan this code",
];
const CODE: f32 = 264.0;
/// Scanners need clear space around the code.
const QUIET: f32 = 18.0;

pub enum LinkPanel {
    Code(Box<QrCode>),
    Expired,
}

impl LinkPanel {
    pub fn code(text: &str) -> Option<Self> {
        QrCode::encode_text(text, QrCodeEcc::Low).ok().map(|code| Self::Code(Box::new(code)))
    }

    /// Where a click asks for a new code.
    pub fn button(area: Rect) -> Rect {
        let card = card(area);
        Rect { x: card.x + (CODE - 170.0) / 2.0, y: card.y + (CODE - 40.0) / 2.0, width: 170.0, height: 40.0 }
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let card = card(area);
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let center = area.x + area.width / 2.0;
        let title = engine.label("Link your phone to RustyWhats", Style::Strong, area.width)?;
        title.draw(&canvas.target, center - title.width / 2.0, card.y - 44.0, &ink);
        match self {
            Self::Code(code) => {
                // Always dark on white, whatever the theme: phones expect it.
                canvas.fill_rounded(card, 12.0, 0xFFFFFF)?;
                paint_code(canvas, code, card)?;
            }
            Self::Expired => {
                canvas.fill_rounded(card, 12.0, theme.panel)?;
                let button = Self::button(area);
                canvas.fill_rounded(button, 8.0, theme.accent)?;
                let label = engine.label("Show a new code", Style::Strong, button.width)?;
                let x = button.x + (button.width - label.width) / 2.0;
                label.draw(&canvas.target, x, button.y + 9.0, &canvas.brush(theme.on_accent)?);
            }
        }
        for (index, step) in STEPS.iter().enumerate() {
            let label = engine.label(step, Style::Body, area.width - 20.0)?;
            label.draw(&canvas.target, card.x, card.bottom() + 18.0 + index as f32 * 24.0, &muted);
        }
        Ok(())
    }
}

fn card(area: Rect) -> Rect {
    Rect {
        x: (area.x + (area.width - CODE) / 2.0).round(),
        y: (area.y + (area.height - CODE) / 2.0 - 20.0).round().max(area.y + 50.0),
        width: CODE,
        height: CODE,
    }
}

fn paint_code(canvas: &Canvas, code: &QrCode, card: Rect) -> Result<()> {
    let size = code.size();
    // Whole pixels only, so every square is equally wide.
    let unit = canvas.whole_pixels((CODE - 2.0 * QUIET) / size as f32);
    let origin = |start: f32| canvas.whole_pixels(start + (CODE - unit * size as f32) / 2.0);
    let (left, top) = (origin(card.x), origin(card.y));
    canvas.sharp(|| {
        for y in 0..size {
            let mut x = 0;
            while x < size {
                let start = x;
                while x < size && code.get_module(x, y) {
                    x += 1;
                }
                if x > start {
                    let square = Rect {
                        x: left + start as f32 * unit,
                        y: top + y as f32 * unit,
                        width: (x - start) as f32 * unit,
                        height: unit,
                    };
                    canvas.fill(square, 0x101820)?;
                }
                x += 1;
            }
        }
        Ok(())
    })
}

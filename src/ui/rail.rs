//! The strip of places on the far left.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::people::Person;

pub const WIDTH: f32 = 68.0;
const CELL: f32 = 48.0;
const STEP: f32 = 56.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chats,
    Statuses,
    Calls,
    Starred,
    Settings,
    Me,
}

const TOP: [(Place, &str); 4] = [
    (Place::Chats, icon::CHATS),
    (Place::Statuses, icon::STATUSES),
    (Place::Calls, icon::PHONE),
    (Place::Starred, icon::STAR),
];

fn cell(area: Rect, place: Place) -> Rect {
    let x = area.x + (area.width - CELL) / 2.0;
    let from_top = |index: usize| area.y + 12.0 + index as f32 * STEP;
    let y = match place {
        Place::Settings => area.bottom() - 12.0 - CELL - STEP,
        Place::Me => area.bottom() - 12.0 - CELL,
        other => from_top(TOP.iter().position(|(place, _)| *place == other).unwrap_or(0)),
    };
    Rect { x, y, width: CELL, height: CELL }
}

pub fn hit(x: f32, y: f32, area: Rect) -> Option<Place> {
    let places = TOP.iter().map(|(place, _)| *place).chain([Place::Settings, Place::Me]);
    places.into_iter().find(|place| cell(area, *place).contains(x, y))
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    canvas: &Canvas,
    engine: &TextEngine,
    images: &Images,
    theme: &Theme,
    area: Rect,
    chosen: Place,
    unread: usize,
    new_statuses: bool,
    own: Option<&Person>,
) -> Result<()> {
    canvas.fill(area, theme.rail)?;
    for (place, symbol) in TOP.into_iter().chain([(Place::Settings, icon::SETTINGS)]) {
        let cell = cell(area, place);
        let is_chosen = place == chosen;
        if is_chosen {
            canvas.fill_rounded(cell, 14.0, if theme.dark { theme.selected } else { theme.panel })?;
        }
        let symbol = engine.label(symbol, Style::Icon, CELL)?;
        let tone = canvas.brush(if is_chosen { theme.accent } else { theme.muted })?;
        symbol.draw(&canvas.target, cell.x + (CELL - symbol.width) / 2.0, cell.y + 14.0, &tone);
        if place == Place::Statuses && new_statuses {
            canvas.fill_rounded(Rect { x: cell.x + CELL - 12.0, y: cell.y + 6.0, width: 10.0, height: 10.0 }, 4.0, theme.accent)?;
        }
        if place == Place::Chats && unread > 0 {
            let count = engine.label(&unread.min(99).to_string(), Style::Small, 40.0)?;
            let width = (count.width + 10.0).max(18.0);
            let badge = Rect { x: cell.x + CELL - width + 4.0, y: cell.y - 1.0, width, height: 18.0 };
            canvas.fill_rounded(badge, 8.0, theme.accent)?;
            count.draw(&canvas.target, badge.x + (width - count.width) / 2.0, badge.y + 1.0, &canvas.brush(theme.on_accent)?);
        }
    }
    let Some(own) = own else { return Ok(()) };
    let cell = cell(area, Place::Me);
    if chosen == Place::Me {
        canvas.fill_rounded(cell, 14.0, theme.accent)?;
    }
    let face = Rect { x: cell.x + 4.0, y: cell.y + 4.0, width: CELL - 8.0, height: CELL - 8.0 };
    avatar::paint(canvas, engine, images, &own.jid, &own.name(), face)
}

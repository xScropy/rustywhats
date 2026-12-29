//! Changing a photo before it is sent: cutting it, drawing and writing on it,
//! and turning it. Places on the photo are kept as parts of its width and
//! height, so what is seen here fits the full-size photo as well.

use windows::Win32::Graphics::Direct2D::{D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Factory};
use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::images::Pixels;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;

const DARK: u32 = 0x0B0F15;
const LIGHT: u32 = 0xE8ECF2;
const COLORS: [u32; 7] = [0xFFFFFF, 0x111111, 0xE5383B, 0xF48C06, 0xFFD60A, 0x2DC653, 0x3A86FF];
const TOP: f32 = 60.0;
const BOTTOM: f32 = 62.0;
/// Of the photo's longest side.
const LINE: f32 = 0.009;
const LETTERS: f32 = 0.055;
/// The least that can be left of a side.
const LEAST: f32 = 0.08;
const GRIP: f32 = 22.0;
/// Side of the blocks a blurred part is made of. Letters and faces must be
/// gone, not only hard to read.
const BLOCK: f32 = 0.028;

type Point = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Crop,
    Draw,
    Write,
    /// Makes a part unreadable.
    Blur,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Done,
    Tool(Tool),
    Turn,
    Undo,
    Color(usize),
    /// On the photo: a drag starts.
    Photo,
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
enum Mark {
    Line { points: Vec<Point>, color: u32 },
    Text { at: Point, text: String, color: u32 },
    /// Between two corners.
    Blur { from: Point, to: Point },
}

/// What was done to a photo. The part kept is left, top, right and bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Edits {
    turns: u8,
    crop: [f32; 4],
    marks: Vec<Mark>,
}

impl Default for Edits {
    fn default() -> Self {
        Self { turns: 0, crop: [0.0, 0.0, 1.0, 1.0], marks: Vec::new() }
    }
}

impl Edits {
    /// Turns everything a quarter to the right.
    fn turn(&mut self) {
        let turned = |(x, y): Point| (1.0 - y, x);
        self.turns = (self.turns + 1) % 4;
        let [left, top, right, bottom] = self.crop;
        self.crop = [1.0 - bottom, left, 1.0 - top, right];
        for mark in &mut self.marks {
            match mark {
                Mark::Line { points, .. } => points.iter_mut().for_each(|point| *point = turned(*point)),
                Mark::Text { at, .. } => *at = turned(*at),
                Mark::Blur { from, to } => (*from, *to) = (turned(*from), turned(*to)),
            }
        }
    }
}

enum Drag {
    /// Which side of the crop moves, across and down: 0, 1, or none.
    Crop(Option<usize>, Option<usize>),
    /// The whole crop, from where it was taken.
    Move(Point),
    Line,
    Text(usize, Point),
    Blur,
}

pub struct Editor {
    /// Which of the attached photos this is.
    pub index: usize,
    picture: Option<Pixels>,
    pub edits: Edits,
    pub tool: Tool,
    color: usize,
    drag: Option<Drag>,
}

/// The photo turned a quarter to the right.
fn turned(picture: &Pixels) -> Pixels {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let mut data = vec![0; picture.data.len()];
    for y in 0..height {
        for x in 0..width {
            let (from, to) = ((y * width + x) * 4, (x * height + height - 1 - y) * 4);
            data[to..to + 4].copy_from_slice(&picture.data[from..from + 4]);
        }
    }
    // Another number, so no copy of the old one is drawn.
    Pixels { id: picture.id ^ (1 << 62) | 1 << 61, width: picture.height, height: picture.width, data }
}

/// The average colour of a part of the picture, given in parts of its sides.
fn average(picture: &Pixels, (left, top): Point, (right, bottom): Point) -> u32 {
    let side = |part: f32, length: u32| ((part.clamp(0.0, 1.0) * length as f32) as u32).min(length - 1);
    let (columns, rows) = (side(left, picture.width)..=side(right, picture.width), side(top, picture.height)..=side(bottom, picture.height));
    let step = |range: &std::ops::RangeInclusive<u32>| ((range.end() - range.start()) / 12 + 1) as usize;
    let (mut sum, mut count) = ([0u32; 3], 0);
    for y in rows.clone().step_by(step(&rows)) {
        for x in columns.clone().step_by(step(&columns)) {
            let at = ((y * picture.width + x) * 4) as usize;
            for (total, value) in sum.iter_mut().zip(&picture.data[at..at + 3]) {
                *total += u32::from(*value);
            }
            count += 1;
        }
    }
    let [blue, green, red] = sum.map(|total| total / count.max(1));
    red << 16 | green << 8 | blue
}

fn draw_blur(canvas: &Canvas, picture: &Pixels, from: Point, to: Point, place: Rect) -> Result<()> {
    let (left, right) = (from.0.min(to.0), from.0.max(to.0));
    let (top, bottom) = (from.1.min(to.1), from.1.max(to.1));
    let block = place.width.max(place.height) * BLOCK;
    let (wide, high) = (block / place.width, block / place.height);
    canvas.sharp(|| {
        let mut y = top;
        while y < bottom {
            let mut x = left;
            while x < right {
                let end = ((x + wide).min(right), (y + high).min(bottom));
                let color = average(picture, (x, y), end);
                // A little over each other, so nothing shows between them.
                let cell = Rect {
                    x: place.x + x * place.width,
                    y: place.y + y * place.height,
                    width: (end.0 - x) * place.width + 1.0,
                    height: (end.1 - y) * place.height + 1.0,
                };
                canvas.fill(cell, color)?;
                x += wide;
            }
            y += high;
        }
        Ok(())
    })
}

fn draw_marks(canvas: &Canvas, engine: &TextEngine, picture: &Pixels, edits: &Edits, place: Rect) -> Result<()> {
    let longest = place.width.max(place.height);
    let on = |(x, y): Point| (place.x + x * place.width, place.y + y * place.height);
    for mark in &edits.marks {
        match mark {
            Mark::Blur { from, to } => draw_blur(canvas, picture, *from, *to, place)?,
            Mark::Line { points, color } => {
                let points: Vec<Point> = points.iter().map(|point| on(*point)).collect();
                canvas.line(&points, longest * LINE, *color)?;
            }
            Mark::Text { at, text, color } => {
                let label = engine.sized(text, longest * LETTERS)?;
                let (x, y) = on(*at);
                let (x, y) = (x - label.width / 2.0, y - longest * LETTERS * 0.7);
                // Readable on any photo.
                let shade = if *color == COLORS[1] { 0xFFFFFF } else { 0x111111 };
                let off = longest * 0.0018;
                for (right, down) in [(-off, 0.0), (off, 0.0), (0.0, -off), (0.0, off)] {
                    label.draw(&canvas.target, x + right, y + down, &canvas.brush(shade)?);
                }
                label.draw(&canvas.target, x, y, &canvas.brush(*color)?);
            }
        }
    }
    Ok(())
}

/// The photo as it was changed, at its full size. Belongs on the thread that
/// reads pictures.
pub fn finish(mut picture: Pixels, edits: &Edits) -> Result<Pixels> {
    for _ in 0..edits.turns {
        picture = turned(&picture);
    }
    let [left, top, right, bottom] = edits.crop;
    let (width, height) = (picture.width as f32, picture.height as f32);
    let size = |part: f32, side: f32| (part * side).round().max(1.0) as u32;
    let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
    let canvas = Canvas::new(&factory, size(right - left, width), size(bottom - top, height), 96.0)?;
    let place = Rect { x: -(left * width).round(), y: -(top * height).round(), width, height };
    let engine = TextEngine::new(16.0)?;
    unsafe { canvas.target.BeginDraw() };
    let drawn = canvas.picture(place, 0.0, &picture).and_then(|()| draw_marks(&canvas, &engine, &picture, edits, place));
    unsafe { canvas.target.EndDraw(None, None)? };
    drawn?;
    let data = canvas.with_pixels(|pixels, stride| {
        let row = canvas.width as usize * 4;
        let mut data: Vec<u8> = pixels.chunks(stride as usize).take(canvas.height as usize).flat_map(|line| &line[..row]).copied().collect();
        data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[3] = 255);
        Ok(data)
    })?;
    Ok(Pixels { id: 0, width: canvas.width, height: canvas.height, data })
}

impl Editor {
    pub fn new(index: usize) -> Self {
        Self { index, picture: None, edits: Edits::default(), tool: Tool::Crop, color: 2, drag: None }
    }

    pub fn show(&mut self, picture: Pixels) {
        self.picture = Some(picture);
    }

    pub fn is_changed(&self) -> bool {
        self.edits != Edits::default()
    }

    /// The photo on the page, as large as fits.
    fn photo(&self, area: Rect) -> Option<Rect> {
        let picture = self.picture.as_ref()?;
        let room = Rect {
            x: area.x + 28.0,
            y: area.y + TOP + 6.0,
            width: (area.width - 56.0).max(1.0),
            height: (area.height - TOP - BOTTOM - 12.0).max(1.0),
        };
        Some(room.fit(picture.width, picture.height))
    }

    fn crop_area(&self, photo: Rect) -> Rect {
        let [left, top, right, bottom] = self.edits.crop;
        Rect {
            x: photo.x + left * photo.width,
            y: photo.y + top * photo.height,
            width: (right - left) * photo.width,
            height: (bottom - top) * photo.height,
        }
    }

    fn buttons(area: Rect) -> [(Rect, Press, &'static str); 6] {
        let place = |at: usize| Rect { x: area.x + 20.0 + at as f32 * 50.0, y: area.y + 12.0, width: 44.0, height: 40.0 };
        [
            (place(0), Press::Tool(Tool::Crop), icon::CROP),
            (place(1), Press::Tool(Tool::Draw), icon::EDIT),
            (place(2), Press::Tool(Tool::Write), icon::LETTERS),
            (place(3), Press::Tool(Tool::Blur), icon::BLUR),
            (place(4), Press::Turn, icon::TURN),
            (place(5), Press::Undo, icon::UNDO),
        ]
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
    }

    fn done(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 146.0, y: area.y + 13.0, width: 84.0, height: 36.0 }
    }

    fn color_place(area: Rect, at: usize) -> Rect {
        Rect { x: area.x + 28.0 + at as f32 * 36.0, y: area.bottom() - 46.0, width: 28.0, height: 28.0 }
    }

    /// Where the box for new letters goes, while they are being written.
    pub fn field_area(&self, area: Rect) -> Option<Rect> {
        let ground = Self::field_ground(area);
        let place = Rect { x: ground.x + 12.0, y: ground.y + 7.0, width: (ground.width - 24.0).max(1.0), height: 24.0 };
        (self.tool == Tool::Write).then_some(place)
    }

    fn field_ground(area: Rect) -> Rect {
        let x = Self::color_place(area, COLORS.len()).x + 8.0;
        Rect { x, y: area.bottom() - 51.0, width: (area.x + area.width - 28.0 - x).max(60.0), height: 38.0 }
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Press {
        if Self::close(area).contains(x, y) {
            return Press::Close;
        }
        if Self::done(area).contains(x, y) {
            return Press::Done;
        }
        if let Some((_, press, _)) = Self::buttons(area).into_iter().find(|(place, ..)| place.contains(x, y)) {
            return press;
        }
        let color = (0..COLORS.len()).find(|at| Self::color_place(area, *at).contains(x, y));
        if let Some(color) = color.filter(|_| matches!(self.tool, Tool::Draw | Tool::Write)) {
            return Press::Color(color);
        }
        let is_near = self.photo(area).is_some_and(|photo| {
            let near = Rect { x: photo.x - GRIP, y: photo.y - GRIP, width: photo.width + 2.0 * GRIP, height: photo.height + 2.0 * GRIP };
            near.contains(x, y)
        });
        if is_near { Press::Photo } else { Press::Nothing }
    }

    pub fn set_color(&mut self, color: usize) {
        self.color = color;
        // Letters just written take the new colour.
        if self.tool == Tool::Write
            && let Some(Mark::Text { color, .. }) = self.edits.marks.last_mut()
        {
            *color = COLORS[self.color];
        }
    }

    pub fn turn(&mut self) {
        if let Some(picture) = &self.picture {
            self.picture = Some(turned(picture));
            self.edits.turn();
        }
    }

    /// Takes back the last line or words, and then the cut.
    pub fn undo(&mut self) {
        if self.edits.marks.pop().is_none() {
            self.edits.crop = Edits::default().crop;
        }
    }

    pub fn write(&mut self, text: &str) {
        let [left, top, right, bottom] = self.edits.crop;
        let at = ((left + right) / 2.0, (top + bottom) / 2.0);
        self.edits.marks.push(Mark::Text { at, text: text.to_owned(), color: COLORS[self.color] });
    }

    pub fn start(&mut self, x: f32, y: f32, area: Rect) {
        let Some(photo) = self.photo(area) else { return };
        let at = ((x - photo.x) / photo.width, (y - photo.y) / photo.height);
        self.drag = match self.tool {
            Tool::Crop => {
                let crop = self.crop_area(photo);
                let side = |at: f32, from: f32, to: f32| {
                    let (start, end) = ((at - from).abs(), (at - to).abs());
                    if start.min(end) > GRIP { None } else { Some(usize::from(end < start)) }
                };
                match (side(x, crop.x, crop.x + crop.width), side(y, crop.y, crop.bottom())) {
                    (None, None) if crop.contains(x, y) => Some(Drag::Move(at)),
                    (None, None) => None,
                    (across, down) => Some(Drag::Crop(across, down)),
                }
            }
            Tool::Draw => {
                let at = (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0));
                self.edits.marks.push(Mark::Line { points: vec![at], color: COLORS[self.color] });
                Some(Drag::Line)
            }
            Tool::Blur => {
                let at = (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0));
                self.edits.marks.push(Mark::Blur { from: at, to: at });
                Some(Drag::Blur)
            }
            Tool::Write => {
                let near = |mark: &Mark| match mark {
                    Mark::Text { at: place, text, .. } => {
                        let longest = photo.width.max(photo.height);
                        let half = text.chars().count() as f32 * longest * LETTERS * 0.3 + 12.0;
                        ((place.0 - at.0) * photo.width).abs() < half
                            && ((place.1 - at.1) * photo.height).abs() < longest * LETTERS
                    }
                    Mark::Line { .. } | Mark::Blur { .. } => false,
                };
                self.edits.marks.iter().rposition(near).map(|index| Drag::Text(index, at))
            }
        };
    }

    /// Follows the mouse; whether something changed.
    pub fn drag(&mut self, x: f32, y: f32, area: Rect) -> bool {
        let (Some(photo), Some(drag)) = (self.photo(area), &mut self.drag) else { return false };
        let at = (((x - photo.x) / photo.width).clamp(0.0, 1.0), ((y - photo.y) / photo.height).clamp(0.0, 1.0));
        let crop = &mut self.edits.crop;
        match drag {
            Drag::Crop(across, down) => {
                for (axis, side, at) in [(0, *across, at.0), (1, *down, at.1)] {
                    match side {
                        Some(0) => crop[axis] = at.min(crop[axis + 2] - LEAST).max(0.0),
                        Some(_) => crop[axis + 2] = at.max(crop[axis] + LEAST).min(1.0),
                        None => {}
                    }
                }
            }
            Drag::Move(from) => {
                let by = |axis: usize, step: f32| step.clamp(-crop[axis], 1.0 - crop[axis + 2]);
                let (right, down) = (by(0, at.0 - from.0), by(1, at.1 - from.1));
                *crop = [crop[0] + right, crop[1] + down, crop[2] + right, crop[3] + down];
                *from = at;
            }
            Drag::Line => {
                if let Some(Mark::Line { points, .. }) = self.edits.marks.last_mut() {
                    points.push(at);
                }
            }
            Drag::Blur => {
                if let Some(Mark::Blur { to, .. }) = self.edits.marks.last_mut() {
                    *to = at;
                }
            }
            Drag::Text(index, from) => {
                if let Some(Mark::Text { at: place, .. }) = self.edits.marks.get_mut(*index) {
                    *place = ((place.0 + at.0 - from.0).clamp(0.0, 1.0), (place.1 + at.1 - from.1).clamp(0.0, 1.0));
                }
                *from = at;
            }
        }
        true
    }

    pub fn stop(&mut self) {
        // A click alone covers nothing.
        if let (Some(Drag::Blur), Some(Mark::Blur { from, to })) = (&self.drag, self.edits.marks.last())
            && ((from.0 - to.0).abs() < 0.005 || (from.1 - to.1).abs() < 0.005)
        {
            self.edits.marks.pop();
        }
        self.drag = None;
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let target = &canvas.target;
        canvas.fill(area, DARK)?;
        let light = canvas.brush(LIGHT)?;
        for (place, press, symbol) in Self::buttons(area) {
            let on = press == Press::Tool(self.tool);
            if on {
                canvas.fill_rounded(place, 11.0, theme.accent)?;
            }
            let symbol = engine.label(symbol, Style::Icon, 40.0)?;
            let tone = if on { canvas.brush(theme.on_accent)? } else { light.clone() };
            symbol.draw(target, place.x + (place.width - symbol.width) / 2.0, place.y + 11.0, &tone);
        }
        let done = Self::done(area);
        canvas.fill_rounded(done, 10.0, theme.accent)?;
        let label = engine.label("Done", Style::Strong, done.width)?;
        label.draw(target, done.x + (done.width - label.width) / 2.0, done.y + 7.0, &canvas.brush(theme.on_accent)?);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &light);
        let (Some(picture), Some(photo)) = (&self.picture, self.photo(area)) else {
            let label = engine.label("Opening…", Style::Body, 200.0)?;
            label.draw(target, area.x + (area.width - label.width) / 2.0, area.y + area.height / 2.0, &light);
            return Ok(());
        };
        canvas.picture(photo, 0.0, picture)?;
        canvas.clipped(photo, || draw_marks(canvas, engine, picture, &self.edits, photo))?;
        let crop = self.crop_area(photo);
        // What is cut away is covered; the page behind is as dark.
        for shade in [
            Rect { height: crop.y - photo.y, ..photo },
            Rect { y: crop.bottom(), height: photo.bottom() - crop.bottom(), ..photo },
            Rect { y: crop.y, width: crop.x - photo.x, height: crop.height, ..photo },
            Rect { x: crop.x + crop.width, y: crop.y, width: photo.x + photo.width - crop.x - crop.width, height: crop.height },
        ] {
            if shade.width > 0.0 && shade.height > 0.0 {
                canvas.fill_see_through(shade, DARK, if self.tool == Tool::Crop { 0.72 } else { 1.0 })?;
            }
        }
        if self.tool == Tool::Crop {
            let (right, bottom) = (crop.x + crop.width, crop.bottom());
            for edge in [
                Rect { height: 1.5, ..crop },
                Rect { y: bottom - 1.5, height: 1.5, ..crop },
                Rect { width: 1.5, ..crop },
                Rect { x: right - 1.5, width: 1.5, ..crop },
            ] {
                canvas.fill(edge, LIGHT)?;
            }
            for (x, y) in [(crop.x, crop.y), (right, crop.y), (crop.x, bottom), (right, bottom)] {
                canvas.fill_rounded(Rect { x: x - 6.0, y: y - 6.0, width: 12.0, height: 12.0 }, 4.0, theme.accent)?;
            }
            let hint = engine.label("Drag the corners to cut the photo", Style::Small, area.width - 56.0)?;
            hint.draw(target, area.x + 28.0, area.bottom() - 40.0, &light);
            return Ok(());
        }
        if self.tool == Tool::Blur {
            let hint = engine.label("Drag over what nobody should see", Style::Small, area.width - 56.0)?;
            hint.draw(target, area.x + 28.0, area.bottom() - 40.0, &light);
            return Ok(());
        }
        for (at, color) in COLORS.into_iter().enumerate() {
            let place = Self::color_place(area, at);
            if at == self.color {
                let ring = Rect { x: place.x - 3.0, y: place.y - 3.0, width: place.width + 6.0, height: place.height + 6.0 };
                canvas.fill_rounded(ring, 11.0, theme.accent)?;
            }
            canvas.fill_rounded(place, 9.0, 0x6B7480)?;
            let inside = Rect { x: place.x + 1.5, y: place.y + 1.5, width: place.width - 3.0, height: place.height - 3.0 };
            canvas.fill_rounded(inside, 8.0, color)?;
        }
        let ground = Self::field_ground(area);
        if self.tool == Tool::Write {
            canvas.fill_rounded(ground, 10.0, theme.field)?;
            let hint = engine.label("Write, press Enter, then drag it into place", Style::Small, ground.width)?;
            hint.draw(target, ground.x, ground.y - 22.0, &light);
        } else {
            engine.label("Draw on the photo", Style::Small, ground.width)?.draw(target, ground.x + 4.0, ground.y + 9.0, &light);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 400.0, y: 0.0, width: 700.0, height: 700.0 };

    /// White on the left, blue on the right.
    fn picture() -> Pixels {
        let _ = super::super::canvas::tests_surface(1, 1, 96.0);
        let data = (0..100 * 200).flat_map(|at| if at % 200 < 100 { [255; 4] } else { [255, 0, 0, 255] }).collect();
        Pixels { id: 1, width: 200, height: 100, data }
    }

    fn pixel(picture: &Pixels, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * picture.width + x) * 4) as usize;
        [picture.data[at + 2], picture.data[at + 1], picture.data[at]]
    }

    fn editor() -> Editor {
        let mut editor = Editor::new(0);
        editor.show(picture());
        editor
    }

    #[test]
    fn an_unchanged_photo_stays_as_it_is() {
        let done = finish(picture(), &Edits::default()).unwrap();
        assert_eq!((done.width, done.height), (200, 100));
        assert_eq!((pixel(&done, 10, 50), pixel(&done, 190, 50)), ([255; 3], [0, 0, 255]));
    }

    #[test]
    fn dragging_a_corner_cuts_the_photo() {
        let mut editor = editor();
        let photo = editor.photo(AREA).unwrap();
        editor.start(photo.x, photo.y, AREA);
        assert!(editor.drag(photo.x + photo.width / 2.0, photo.y + photo.height / 2.0, AREA));
        editor.stop();
        let done = finish(picture(), &editor.edits).unwrap();
        assert_eq!((done.width, done.height), (100, 50));
        assert_eq!(pixel(&done, 20, 20), [0, 0, 255], "the white half is gone");
        // The other side can never be passed.
        editor.start(photo.x + photo.width / 2.0, photo.y + photo.height / 2.0, AREA);
        editor.drag(9_999.0, 9_999.0, AREA);
        let done = finish(picture(), &editor.edits).unwrap();
        assert!(done.width >= 15 && done.height >= 7);
        editor.undo();
        assert!(!editor.is_changed());
    }

    #[test]
    fn a_line_lands_where_it_was_drawn_even_after_turning() {
        let mut editor = editor();
        let photo = editor.photo(AREA).unwrap();
        editor.tool = Tool::Draw;
        let at = |x: f32, y: f32| (photo.x + x * photo.width, photo.y + y * photo.height);
        let (from, to) = (at(0.1, 0.2), at(0.4, 0.2));
        editor.start(from.0, from.1, AREA);
        editor.drag(to.0, to.1, AREA);
        editor.stop();
        // Its edges are mixed with what is behind.
        let is_red = |[r, g, b]: [u8; 3]| r > 200 && g < 110 && b < 110;
        let done = finish(picture(), &editor.edits).unwrap();
        assert!(is_red(pixel(&done, 50, 20)) && pixel(&done, 50, 60) == [255; 3]);
        editor.turn();
        let done = finish(picture(), &editor.edits).unwrap();
        assert_eq!((done.width, done.height), (100, 200));
        assert!(is_red(pixel(&done, 100 - 20, 50)) || is_red(pixel(&done, 100 - 21, 50)));
        assert_eq!(pixel(&done, 50, 190), [0, 0, 255], "the right side is now below");
        for _ in 0..3 {
            editor.turn();
        }
        assert!(is_red(pixel(&finish(picture(), &editor.edits).unwrap(), 50, 20)));
    }

    #[test]
    fn a_blurred_part_keeps_no_detail_and_the_rest_stays() {
        // Stripes, two pixels each, as letters are.
        let stripes = || {
            let data = (0..400 * 400).flat_map(|at| if at % 400 / 2 % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] }).collect();
            Pixels { id: 1, width: 400, height: 400, data }
        };
        let mut editor = Editor::new(0);
        editor.show(stripes());
        editor.tool = Tool::Blur;
        let photo = editor.photo(AREA).unwrap();
        let at = |x: f32, y: f32| (photo.x + x * photo.width, photo.y + y * photo.height);
        editor.start(at(0.5, 0.5).0, at(0.5, 0.5).1, AREA);
        editor.stop();
        assert!(!editor.is_changed(), "a click covers nothing");
        editor.start(at(0.75, 0.75).0, at(0.75, 0.75).1, AREA);
        editor.drag(at(0.25, 0.25).0, at(0.25, 0.25).1, AREA);
        editor.stop();
        let done = finish(stripes(), &editor.edits).unwrap();
        let greys: Vec<u8> = (110..290).map(|x| pixel(&done, x, 200)[0]).collect();
        assert!(greys.iter().all(|grey| (90..165).contains(grey)), "{greys:?}");
        assert_eq!((pixel(&done, 20, 20), pixel(&done, 22, 20)), ([255; 3], [0; 3]));
    }

    #[test]
    fn words_can_be_moved_and_taken_back() {
        let mut editor = editor();
        editor.tool = Tool::Write;
        editor.write("مرحبا");
        let photo = editor.photo(AREA).unwrap();
        let (x, y) = (photo.x + photo.width / 2.0, photo.y + photo.height / 2.0);
        editor.start(x, y, AREA);
        assert!(editor.drag(x + photo.width / 4.0, y, AREA));
        editor.stop();
        assert!(matches!(&editor.edits.marks[0], Mark::Text { at, .. } if (at.0 - 0.75).abs() < 0.01));
        assert!(!editor.drag(x, y, AREA), "the button is up");
        editor.undo();
        assert!(!editor.is_changed());
    }

    /// Draws the page into the file named by `RUSTYWHATS_PICTURE`, to be looked at.
    #[test]
    #[ignore = "makes a picture for the eye"]
    fn picture_of_the_page() {
        let mut editor = editor();
        let photo = editor.photo(AREA).unwrap();
        editor.start(photo.x, photo.y, AREA);
        editor.drag(photo.x + 60.0, photo.y + 40.0, AREA);
        editor.tool = Tool::Draw;
        editor.start(photo.x + 200.0, photo.y + 90.0, AREA);
        for at in 0..60 {
            let at = at as f32;
            editor.drag(photo.x + 200.0 + at * 4.0, photo.y + 90.0 + (at / 5.0).sin() * 30.0, AREA);
        }
        editor.stop();
        editor.tool = Tool::Write;
        editor.write("أهلا Omar 🌹");
        let canvas = super::super::canvas::tests_surface(1100 * 2, 700, 96.0);
        let engine = TextEngine::new(16.0).unwrap();
        unsafe { canvas.target.BeginDraw() };
        editor.paint(&canvas, &engine, &Theme::choose(super::super::theme::Look::Dark, super::super::theme::Colors::Blue), AREA).unwrap();
        editor.tool = Tool::Crop;
        editor.turn();
        let beside = Rect { x: AREA.x + AREA.width + 40.0, ..AREA };
        editor.paint(&canvas, &engine, &Theme::choose(super::super::theme::Look::Light, super::super::theme::Colors::Blue), beside).unwrap();
        unsafe { canvas.target.EndDraw(None, None).unwrap() };
        canvas
            .with_pixels(|pixels, _| {
                std::fs::write(std::env::var("RUSTYWHATS_PICTURE").unwrap(), pixels).unwrap();
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn every_button_can_be_pressed() {
        let mut editor = editor();
        editor.tool = Tool::Draw;
        for (place, press, _) in Editor::buttons(AREA) {
            assert_eq!(editor.hit(place.x + 5.0, place.y + 5.0, AREA), press);
        }
        for at in 0..COLORS.len() {
            let place = Editor::color_place(AREA, at);
            assert_eq!(editor.hit(place.x + 5.0, place.y + 5.0, AREA), Press::Color(at));
        }
        for (place, press) in [(Editor::done(AREA), Press::Done), (Editor::close(AREA), Press::Close)] {
            assert_eq!(editor.hit(place.x + 5.0, place.y + 5.0, AREA), press);
        }
    }
}

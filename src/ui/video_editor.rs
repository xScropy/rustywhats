//! Changing a video before it is sent: which part of it, how large, and
//! whether it goes as a video, a GIF, a round video or a moving sticker.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::images::Pixels;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::link::VideoLook;
use crate::video::{Cut, LONGEST};

const DARK: u32 = 0x0B0F15;
const LIGHT: u32 = 0xE8ECF2;
const TOP: f32 = 60.0;
const BOTTOM: f32 = 176.0;
/// The least that can be left, in seconds.
const LEAST: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Video,
    Gif,
    Round,
    Sticker,
}

const FORMS: [(Form, &str); 4] =
    [(Form::Video, "Video"), (Form::Gif, "GIF"), (Form::Round, "Round"), (Form::Sticker, "Sticker")];
/// The longest side of each, and its name.
const SIZES: [(u32, &str); 3] = [(LONGEST, "Good"), (848, "Smaller"), (480, "Smallest")];

impl Form {
    /// The longest it may be, in seconds.
    fn most(self) -> f64 {
        match self {
            Self::Video => f64::MAX,
            Self::Gif => 15.0,
            Self::Round => 60.0,
            Self::Sticker => 6.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Done,
    Form(Form),
    Size(usize),
    Sound,
    /// On the line of time: a drag starts.
    Line,
    Nothing,
}

pub struct VideoEditor {
    /// The attached file being changed.
    pub path: std::path::PathBuf,
    seconds: f64,
    from: f64,
    to: f64,
    pub form: Form,
    /// What it was before.
    was: Form,
    size: usize,
    sound: bool,
    picture: Option<Pixels>,
    /// Whether the end is being moved, rather than the start.
    drag: Option<bool>,
}

impl VideoEditor {
    pub fn new(path: std::path::PathBuf, seconds: f64, look: VideoLook) -> Self {
        let form = match look {
            VideoLook::Usual => Form::Video,
            VideoLook::Gif => Form::Gif,
            VideoLook::Round => Form::Round,
        };
        let seconds = seconds.max(LEAST);
        Self { path, seconds, from: 0.0, to: seconds, form, was: form, size: 0, sound: true, picture: None, drag: None }
    }

    pub fn show(&mut self, picture: Pixels) {
        self.picture = Some(picture);
    }

    pub fn cut(&self) -> Cut {
        let sound = self.sound && self.form != Form::Gif;
        Cut { from: self.from, to: self.to, longest: SIZES[self.size].0, sound }
    }

    pub fn is_changed(&self) -> bool {
        self.form != self.was || self.size > 0 || !self.sound || self.from > 0.0 || self.to < self.seconds
    }

    /// The moment whose picture is of interest.
    pub fn looked_at(&self) -> f64 {
        // The last picture is just before the end.
        if self.drag == Some(true) { (self.to - 0.1).max(self.from) } else { self.from }
    }

    pub fn set_form(&mut self, form: Form) {
        self.form = form;
        self.to = self.to.min(self.from + form.most());
    }

    pub fn set_size(&mut self, size: usize) {
        self.size = size.min(SIZES.len() - 1);
    }

    pub fn turn_sound(&mut self) {
        self.sound = !self.sound;
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 12.0, width: 40.0, height: 40.0 }
    }

    fn done(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 146.0, y: area.y + 13.0, width: 84.0, height: 36.0 }
    }

    fn form_place(area: Rect, at: usize) -> Rect {
        let width = ((area.width - 48.0 - 24.0) / 4.0).min(110.0);
        Rect { x: area.x + 24.0 + at as f32 * (width + 8.0), y: area.bottom() - 98.0, width, height: 36.0 }
    }

    fn size_place(area: Rect, at: usize) -> Rect {
        Rect { y: area.bottom() - 52.0, ..Self::form_place(area, at) }
    }

    fn line(area: Rect) -> Rect {
        Rect { x: area.x + 34.0, y: area.bottom() - 142.0, width: (area.width - 68.0).max(1.0), height: 30.0 }
    }

    fn at(&self, line: Rect, seconds: f64) -> f32 {
        line.x + (seconds / self.seconds) as f32 * line.width
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Press {
        if Self::close(area).contains(x, y) {
            return Press::Close;
        }
        if Self::done(area).contains(x, y) {
            return Press::Done;
        }
        if let Some((_, (form, _))) = FORMS.iter().enumerate().find(|(at, _)| Self::form_place(area, *at).contains(x, y)) {
            return Press::Form(*form);
        }
        if self.form == Form::Video
            && let Some(at) = (0..SIZES.len()).find(|at| Self::size_place(area, *at).contains(x, y))
        {
            return Press::Size(at);
        }
        if matches!(self.form, Form::Video | Form::Round) && Self::size_place(area, 3).contains(x, y) {
            return Press::Sound;
        }
        let line = Self::line(area);
        let near = Rect { x: line.x - 14.0, y: line.y - 8.0, width: line.width + 28.0, height: line.height + 16.0 };
        if near.contains(x, y) { Press::Line } else { Press::Nothing }
    }

    /// Takes the nearer end.
    pub fn start(&mut self, x: f32, area: Rect) {
        let line = Self::line(area);
        let (from, to) = (self.at(line, self.from), self.at(line, self.to));
        self.drag = Some((x - to).abs() < (x - from).abs());
        self.drag(x, area);
    }

    /// Follows the mouse; whether something changed.
    pub fn drag(&mut self, x: f32, area: Rect) -> bool {
        let Some(is_end) = self.drag else { return false };
        let line = Self::line(area);
        let at = f64::from(((x - line.x) / line.width).clamp(0.0, 1.0)) * self.seconds;
        let most = self.form.most();
        // The other end comes along where it would be too long.
        if is_end {
            self.to = at.max(self.from + LEAST).min(self.seconds);
            self.from = self.from.max(self.to - most);
        } else {
            self.from = at.min(self.to - LEAST).max(0.0);
            self.to = self.to.min(self.from + most);
        }
        true
    }

    pub fn stop(&mut self) -> bool {
        self.drag.take().is_some()
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let target = &canvas.target;
        canvas.fill(area, DARK)?;
        let light = canvas.brush(LIGHT)?;
        engine.label("Change the video", Style::Strong, 260.0)?.draw(target, area.x + 24.0, area.y + 20.0, &light);
        let button = |place: Rect, text: &str, on: bool| -> Result<()> {
            canvas.fill_rounded(place, 10.0, if on { theme.accent } else { 0x253142 })?;
            let label = engine.label(text, Style::Body, place.width - 6.0)?;
            let tone = canvas.brush(if on { theme.on_accent } else { LIGHT })?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 7.0, &tone);
            Ok(())
        };
        button(Self::done(area), "Done", true)?;
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &light);
        let room = Rect {
            x: area.x + 24.0,
            y: area.y + TOP,
            width: (area.width - 48.0).max(1.0),
            height: (area.height - TOP - BOTTOM).max(1.0),
        };
        if let Some(picture) = &self.picture {
            let place = room.fit(picture.width, picture.height);
            if self.form == Form::Round {
                let side = place.width.min(place.height);
                let circle = Rect { x: place.x + (place.width - side) / 2.0, y: place.y + (place.height - side) / 2.0, width: side, height: side };
                canvas.picture(circle, side / 2.0, picture)?;
            } else {
                canvas.picture(place, 6.0, picture)?;
            }
        }
        let line = Self::line(area);
        canvas.fill_rounded(line, 8.0, 0x253142)?;
        let (from, to) = (self.at(line, self.from), self.at(line, self.to));
        canvas.fill_rounded(Rect { x: from, width: to - from, ..line }, 8.0, theme.accent)?;
        for x in [from, to] {
            canvas.fill_rounded(Rect { x: x - 5.0, y: line.y - 4.0, width: 10.0, height: line.height + 8.0 }, 5.0, LIGHT)?;
        }
        let text = format!(
            "{} to {}, {:.1} seconds",
            clock::length(self.from as u32),
            clock::length(self.to.round() as u32),
            self.to - self.from
        );
        let label = engine.label(&text, Style::Small, area.width - 48.0)?;
        label.draw(target, area.x + (area.width - label.width) / 2.0, line.y - 24.0, &light);
        for (at, (form, name)) in FORMS.into_iter().enumerate() {
            button(Self::form_place(area, at), name, form == self.form)?;
        }
        if self.form == Form::Video {
            for (at, (_, name)) in SIZES.into_iter().enumerate() {
                button(Self::size_place(area, at), name, at == self.size)?;
            }
        }
        if matches!(self.form, Form::Video | Form::Round) {
            button(Self::size_place(area, 3), if self.sound { "Sound on" } else { "Sound off" }, self.sound)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 400.0, y: 0.0, width: 700.0, height: 700.0 };

    fn editor() -> VideoEditor {
        VideoEditor::new("a.mp4".into(), 100.0, VideoLook::Usual)
    }

    #[test]
    fn the_ends_can_be_moved_but_never_past_each_other() {
        let mut editor = editor();
        assert!(!editor.is_changed());
        let line = VideoEditor::line(AREA);
        editor.start(line.x + 2.0, AREA);
        editor.drag(line.x + line.width * 0.25, AREA);
        assert!(editor.stop() && editor.is_changed());
        editor.start(line.x + line.width * 0.9, AREA);
        editor.drag(line.x + line.width * 0.75, AREA);
        assert!((editor.looked_at() - 74.9).abs() < 0.2);
        editor.drag(line.x, AREA);
        editor.stop();
        let cut = editor.cut();
        assert!((cut.from - 25.0).abs() < 0.1 && (cut.to - cut.from - LEAST).abs() < 0.01, "{cut:?}");
        assert!(!editor.drag(line.x, AREA), "the button is up");
    }

    #[test]
    fn each_form_keeps_to_its_length() {
        let mut editor = editor();
        editor.set_form(Form::Sticker);
        assert_eq!((editor.cut().from, editor.cut().to), (0.0, 6.0));
        let line = VideoEditor::line(AREA);
        editor.start(editor.at(line, 6.0), AREA);
        editor.drag(line.x + line.width * 0.5, AREA);
        let cut = editor.cut();
        assert!((cut.to - 50.0).abs() < 0.1 && (cut.to - cut.from - 6.0).abs() < 0.01, "the start comes along");
        editor.set_form(Form::Gif);
        assert!(!editor.cut().sound);
    }

    #[test]
    fn only_what_matters_for_the_form_can_be_pressed() {
        let mut editor = editor();
        let press = |editor: &VideoEditor, place: Rect| editor.hit(place.x + 4.0, place.y + 4.0, AREA);
        assert_eq!(press(&editor, VideoEditor::size_place(AREA, 1)), Press::Size(1));
        assert_eq!(press(&editor, VideoEditor::size_place(AREA, 3)), Press::Sound);
        for (at, (form, _)) in FORMS.into_iter().enumerate() {
            assert_eq!(press(&editor, VideoEditor::form_place(AREA, at)), Press::Form(form));
        }
        editor.set_form(Form::Sticker);
        assert_eq!(press(&editor, VideoEditor::size_place(AREA, 1)), Press::Nothing);
        assert_eq!(press(&editor, VideoEditor::size_place(AREA, 3)), Press::Nothing);
    }
}

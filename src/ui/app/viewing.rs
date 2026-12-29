//! Looking at photos one after the other and closely, the sound that goes on
//! in another chat, and a video in a window of its own.

use windows::Win32::UI::Input::KeyboardAndMouse::{SetCapture, SetFocus};
use windows::core::Result;

use super::super::canvas::{Canvas, Rect};
use super::super::clock;
use super::super::images::Key;
use super::super::text::{Style, icon};
use super::{App, Event};
use crate::link::Command;
use crate::store::{Cursor, Message};

/// Height of the strip for a sound from another chat.
pub(super) const STRIP: f32 = 38.0;
const CLOSEST: f32 = 8.0;

/// How the photo being looked at is shown, and which one it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Looking {
    /// Its message, where it belongs to a chat.
    pub of: Option<(i64, Cursor)>,
    pub zoom: f32,
    pub shift: (f32, f32),
    /// Where the mouse took hold of it.
    pub held: Option<(f32, f32)>,
}

impl Default for Looking {
    fn default() -> Self {
        Self { of: None, zoom: 1.0, shift: (0.0, 0.0), held: None }
    }
}

/// The chat and message a sound comes from.
#[derive(Clone, Debug)]
pub(super) struct Source {
    pub chat_id: i64,
    pub at: Cursor,
    pub name: String,
}

fn arrow(area: Rect, right: bool) -> Rect {
    Rect { x: if right { area.x + area.width - 58.0 } else { area.x + 10.0 }, y: area.y + area.height / 2.0 - 24.0, width: 48.0, height: 48.0 }
}

/// Where a photo lies, with how closely it is looked at.
fn photo_place(area: Rect, width: u32, height: u32, looking: &Looking) -> Rect {
    let room = Rect { x: area.x + 24.0, y: area.y + 48.0, width: area.width - 48.0, height: area.height - 72.0 };
    let scale = (room.width / width as f32).min(room.height / height as f32).min(1.0) * looking.zoom;
    let (width, height) = (width as f32 * scale, height as f32 * scale);
    Rect {
        x: room.x + (room.width - width) / 2.0 + looking.shift.0,
        y: room.y + (room.height - height) / 2.0 + looking.shift.1,
        width,
        height,
    }
}

impl App {
    /// Opens a photo of the open chat, so that the arrows know the others.
    pub(super) fn look_at(&mut self, file: String, message_id: i64) {
        let of = self.known_message(message_id).map(|message| (message.chat_id, message.cursor()));
        self.look_at_file(file, of);
    }

    fn look_at_file(&mut self, file: String, of: Option<(i64, Cursor)>) {
        if let Some(old) = self.viewer.take().filter(|old| *old != file) {
            self.images.forget(&Key::Large(old));
        }
        self.viewer = Some(file);
        self.view = Looking { of, ..Default::default() };
        self.place_boxes();
        unsafe {
            // The arrow keys come here while no box is shown.
            let _ = SetFocus(Some(self.hwnd));
        }
        self.redraw();
    }

    pub(super) fn turn_photo(&mut self, older: bool) {
        let Some((chat_id, at)) = self.view.of else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.photo_beside(chat_id, at, older).map(|photo| Event::PhotoBeside(photo.map(Box::new))));
        });
    }

    pub(super) fn photo_beside(&mut self, photo: Option<Box<Message>>) {
        let Some(photo) = photo.filter(|_| self.viewer.is_some()) else { return };
        let of = Some((photo.chat_id, photo.cursor()));
        match photo.file.clone().filter(|file| std::path::Path::new(file).exists()) {
            Some(file) => self.look_at_file(file, of),
            None => {
                // Shown once it is here; the arrows go on from it meanwhile.
                self.view.of = of;
                self.photo_wanted = Some(photo.id);
                self.notice = Some("Getting the photo…".into());
                self.tell(Command::Fetch { message_id: photo.id, asked: true });
            }
        }
    }

    pub(super) fn wanted_photo_came(&mut self, message_id: i64, file: String) {
        if self.photo_wanted == Some(message_id) {
            self.photo_wanted = None;
            self.notice = None;
            if self.viewer.is_some() {
                self.look_at_file(file, self.view.of);
            }
        }
    }

    pub(super) fn click_viewer(&mut self, x: f32, y: f32, area: Rect) {
        if self.view.of.is_some() {
            for right in [false, true] {
                if arrow(area, right).contains(x, y) {
                    return self.turn_photo(!right);
                }
            }
        }
        let photo = self.viewer.as_ref().and_then(|file| self.images.get(&Key::Large(file.clone())));
        let place = photo.map(|photo| photo_place(area, photo.width, photo.height, &self.view));
        let is_close = y < area.y + 48.0 && x > area.x + area.width - 60.0;
        match place {
            Some(place) if !is_close && place.contains(x, y) => {
                self.view.held = Some((x, y));
                unsafe { SetCapture(self.hwnd) };
            }
            _ => self.close_viewer(),
        }
    }

    pub(super) fn drag_viewer(&mut self, x: f32, y: f32) -> bool {
        let Some((from_x, from_y)) = self.view.held.filter(|_| self.viewer.is_some()) else { return false };
        self.view.held = Some((x, y));
        self.view.shift = (self.view.shift.0 + x - from_x, self.view.shift.1 + y - from_y);
        self.redraw();
        true
    }

    /// Closer or further, with the point under the mouse staying there.
    pub(super) fn zoom_viewer(&mut self, delta: f32, x: f32, y: f32, area: Rect) {
        let before = self.view.zoom;
        let zoom = (before * if delta < 0.0 { 1.25 } else { 0.8 }).clamp(1.0, CLOSEST);
        let middle = (area.x + area.width / 2.0, area.y + 48.0 + (area.height - 72.0) / 2.0);
        let part = zoom / before;
        let moved = |shift: f32, mouse: f32, middle: f32| (shift - (mouse - middle)) * part + (mouse - middle);
        self.view.shift = (moved(self.view.shift.0, x, middle.0), moved(self.view.shift.1, y, middle.1));
        self.view.zoom = zoom;
        if zoom <= 1.0 {
            self.view.shift = (0.0, 0.0);
        }
        self.redraw();
    }

    pub(super) fn paint_viewer(&self, canvas: &Canvas, area: Rect, file: &str) -> Result<()> {
        canvas.fill(area, 0x0B0F15)?;
        let light = canvas.brush(0xE8ECF2)?;
        let Some(photo) = self.images.get(&Key::Large(file.to_owned())) else {
            let label = self.engine.label("Opening…", Style::Body, 200.0)?;
            label.draw(&canvas.target, area.x + (area.width - label.width) / 2.0, area.height / 2.0, &light);
            return Ok(());
        };
        let place = photo_place(area, photo.width, photo.height, &self.view);
        canvas.clipped(area, || canvas.picture(place, if self.view.zoom > 1.0 { 0.0 } else { 6.0 }, photo))?;
        let close = self.engine.label(icon::CLOSE, Style::Icon, 30.0)?;
        close.draw(&canvas.target, area.x + area.width - 38.0, area.y + 16.0, &light);
        if self.view.of.is_some() {
            for (right, symbol) in [(false, icon::LEFT), (true, icon::RIGHT)] {
                let place = arrow(area, right);
                canvas.fill_rounded(place, 24.0, 0x253142)?;
                let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
                symbol.draw(&canvas.target, place.x + (place.width - symbol.width) / 2.0, place.y + 16.0, &light);
            }
        }
        if self.view.zoom > 1.0 {
            let text = format!("{:.0}%", self.view.zoom * 100.0);
            self.engine.label(&text, Style::Small, 80.0)?.draw(&canvas.target, area.x + 24.0, area.y + 18.0, &light);
        }
        self.paint_notice(canvas, area)
    }

    /// A sound from a chat that is not the open one.
    pub(super) fn plays_elsewhere(&self) -> bool {
        let source = self.source.as_ref().filter(|_| self.playback.as_ref().is_some_and(|playback| playback.message_id > 0));
        source.is_some_and(|source| self.conversation.chat_id.is_some_and(|open| open != source.chat_id))
    }

    fn strip_button(strip: Rect, close: bool) -> Rect {
        Rect { x: if close { strip.x + strip.width - 44.0 } else { strip.x + 8.0 }, width: 40.0, ..strip }
    }

    pub(super) fn paint_player(&self, canvas: &Canvas, strip: Rect) -> Result<()> {
        let (Some(playback), Some(source)) = (&self.playback, self.source.as_ref().filter(|_| strip.height > 0.0)) else { return Ok(()) };
        let theme = &self.theme;
        canvas.fill(strip, theme.panel)?;
        let accent = canvas.brush(theme.accent)?;
        let progress = playback.player.progress().clamp(0.0, 1.0);
        canvas.fill(Rect { y: strip.bottom() - 2.0, height: 2.0, ..strip }, theme.line)?;
        canvas.fill(Rect { y: strip.bottom() - 2.0, height: 2.0, width: strip.width * progress, ..strip }, theme.accent)?;
        let symbol = if playback.player.is_paused() { icon::PLAY } else { icon::PAUSE };
        for (close, symbol) in [(false, symbol), (true, icon::CLOSE)] {
            let place = Self::strip_button(strip, close);
            let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
            symbol.draw(&canvas.target, place.x + (place.width - symbol.width) / 2.0, place.y + 11.0, &accent);
        }
        let when = clock::local(source.at.time);
        let text = format!("{}  ·  {}", source.name, when.brief(clock::local(clock::now())));
        let label = self.engine.label(&text, Style::Body, strip.width - 110.0)?;
        label.draw(&canvas.target, strip.x + 54.0, strip.y + 8.0, &canvas.brush(theme.ink)?);
        Ok(())
    }

    pub(super) fn click_player(&mut self, x: f32, y: f32, strip: Rect) {
        if Self::strip_button(strip, true).contains(x, y) {
            self.playback = None;
            self.place_boxes();
        } else if Self::strip_button(strip, false).contains(x, y) {
            if let Some(playback) = &self.playback {
                playback.player.toggle();
            }
            self.animate();
        } else if let Some(source) = self.source.clone() {
            self.open_chat(source.chat_id, Some(source.at));
        }
        self.redraw();
    }

    /// Lets the video go on in a small window over all others.
    pub(super) fn float_video(&mut self) {
        let Some(mut video) = self.video.take() else { return };
        match video.float() {
            Ok(()) => self.floating = Some(video),
            Err(error) => {
                self.notice = Some(error.message());
                self.video = Some(video);
            }
        }
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    /// Something happened to that window.
    pub(super) fn float_event(&mut self, event: usize) {
        use super::super::player::{FLOAT_BACK, FLOAT_CLOSED, FLOAT_PRESSED, FLOAT_SIZED};
        let Some(video) = &mut self.floating else { return };
        match event {
            FLOAT_CLOSED => self.floating = None,
            FLOAT_PRESSED => drop(video.toggle()),
            FLOAT_SIZED => video.fill_float(),
            FLOAT_BACK => {
                video.unfloat();
                self.video = self.floating.take();
                self.show_window();
                self.place_boxes();
                self.animate_video();
            }
            _ => {}
        }
    }

    /// Where the open chat is being read, kept for the next time.
    pub(super) fn keep_place(&self) {
        let Some(chat_id) = self.conversation.chat_id.filter(|_| !self.conversation.loading) else { return };
        let at = if self.conversation.at_end() { None } else { self.conversation.in_middle(self.areas().messages) };
        self.worker.run(move |store| {
            let _ = store.set_reading_place(chat_id, at);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_fits_and_grows_around_its_middle() {
        let area = Rect { x: 100.0, y: 0.0, width: 800.0, height: 600.0 };
        let mut looking = Looking::default();
        let place = photo_place(area, 4_000, 1_000, &looking);
        assert!(place.x >= area.x && place.x + place.width <= area.x + area.width);
        assert_eq!(photo_place(area, 40, 10, &looking).width, 40.0, "a small one is not blown up");
        looking.zoom = 2.0;
        let closer = photo_place(area, 4_000, 1_000, &looking);
        assert!((closer.width - place.width * 2.0).abs() < 0.1);
        assert!((closer.x + closer.width / 2.0 - place.x - place.width / 2.0).abs() < 0.1);
    }
}

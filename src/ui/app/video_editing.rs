//! Changing an attached video before it is sent.

use std::path::{Path, PathBuf};

use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::core::Result;

use super::super::images::{Pixels, ReadyVideo, with_video};
use super::super::video_editor::{Form, Press, VideoEditor};
use super::actions::Attachment;
use super::{App, Event, main_area};
use crate::link::{Update, VideoLook};
use crate::sticker;
use crate::video::{self, Cut};

/// Pictures a second of a moving sticker.
const STEPS: f64 = 10.0;

impl App {
    /// The attached photos and videos, by their place among all.
    pub(super) fn changeable(&self) -> Vec<usize> {
        let all = self.attachment.iter().chain(&self.more).enumerate();
        all.filter(|(_, one)| matches!(one, Attachment::Photo(_) | Attachment::Video(_))).map(|(index, _)| index).collect()
    }

    pub(super) fn edit_video(&mut self, index: usize) {
        let one = if index == 0 { self.attachment.as_ref() } else { self.more.get(index - 1) };
        let Some(Attachment::Video(video)) = one else { return };
        self.emoji = None;
        self.video_editor = Some(VideoEditor::new(video.path.clone(), video.length, video.look));
        self.look_at_video();
        self.place_boxes();
        self.redraw();
    }

    /// Reads the picture at the end being moved. Only one is read at a time;
    /// the newest wish is seen to once that is done.
    fn look_at_video(&mut self) {
        let Some(editor) = self.video_editor.as_ref().filter(|_| !self.looking) else { return };
        let (path, at, notifier) = (editor.path.clone(), editor.looked_at(), self.notifier.clone());
        self.looking = true;
        self.looked_at = at;
        std::thread::spawn(move || {
            let picture = with_video(|| video::frame_at(&path, at, 900)).ok();
            notifier.send(Event::VideoPicture { path, picture });
        });
    }

    pub(super) fn video_picture(&mut self, path: &Path, picture: Option<video::Frame>) {
        self.looking = false;
        let id = self.images.new_id();
        let Some(editor) = self.video_editor.as_mut().filter(|editor| editor.path == path) else { return };
        if let Some(video::Frame { width, height, data }) = picture {
            editor.show(Pixels { id, width, height, data });
        }
        if (editor.looked_at() - self.looked_at).abs() > 0.02 {
            self.look_at_video();
        }
    }

    pub(super) fn close_video_editor(&mut self) {
        self.video_editor = None;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn click_video_editor(&mut self, x: f32, y: f32) -> Result<()> {
        let main = main_area(self.areas());
        let Some(editor) = &mut self.video_editor else { return Ok(()) };
        match editor.hit(x, y, main) {
            Press::Close => self.close_video_editor(),
            Press::Done => self.finish_video(),
            Press::Form(form) => editor.set_form(form),
            Press::Size(size) => editor.set_size(size),
            Press::Sound => editor.turn_sound(),
            Press::Line => {
                editor.start(x, main);
                unsafe { SetCapture(self.hwnd) };
                self.look_at_video();
            }
            Press::Nothing => {}
        }
        self.redraw();
        Ok(())
    }

    /// Follows the mouse; whether the page is open.
    pub(super) fn drag_video(&mut self, at: Option<(f32, f32)>) -> bool {
        let main = main_area(self.areas());
        let Some(editor) = &mut self.video_editor else { return false };
        if let Some((x, _)) = at
            && editor.drag(x, main)
        {
            self.look_at_video();
            self.redraw();
        }
        true
    }

    fn finish_video(&mut self) {
        let Some(editor) = self.video_editor.take() else { return };
        if editor.is_changed() {
            let (cut, form, path) = (editor.cut(), editor.form, editor.path.clone());
            let (folder, notifier) = (self.media_folder(), self.notifier.clone());
            self.changing += 1;
            self.notice = Some("Getting the video ready…".into());
            std::thread::spawn(move || {
                let made = with_video(|| remake(&path, &folder, form, &cut));
                notifier.send(Event::VideoMade { path, made: made.ok() });
            });
        }
        self.close_video_editor();
    }

    pub(super) fn video_made(&mut self, path: &Path, made: Option<Made>) -> Result<()> {
        self.changing = self.changing.saturating_sub(1);
        let Some(made) = made else {
            self.send_changed = false;
            self.notice = Some("Windows could not change this video.".into());
            return Ok(());
        };
        self.notice = None;
        let new = match made {
            Made::Video(video) => Attachment::Video(video),
            Made::Sticker(path, file) => Attachment::Sticker { path, file },
        };
        let is_it = |one: &Attachment| matches!(one, Attachment::Video(old) if old.path == path);
        if self.attachment.as_ref().is_some_and(is_it) {
            self.images.forget(&super::actions::ATTACHED);
            match &new {
                Attachment::Video(video) => self.show_attached(&video.preview),
                Attachment::Sticker { file, .. } => self.show_attached(file),
                _ => {}
            }
            self.attachment = Some(new);
        } else if let Some(at) = self.more.iter().position(is_it) {
            self.more[at] = new;
        }
        if self.changing == 0 && std::mem::take(&mut self.send_changed) {
            return self.send_message();
        }
        Ok(())
    }

    /// A GIF goes as a short video without sound, as WhatsApp sends them.
    pub(super) fn attach_gif(&self, path: PathBuf) {
        let (folder, notifier) = (self.media_folder(), self.notifier.clone());
        std::thread::spawn(move || {
            let made = with_video(|| super::super::images::prepare_gif(&path, &folder));
            notifier.send(match made {
                Ok(Some(video)) => Event::Attached(Attachment::Video(video)),
                Ok(None) => Event::StillGif(path),
                Err(_) => Event::Update(Update::Notice("This GIF could not be read.".into())),
            });
        });
    }
}

pub(super) enum Made {
    Video(ReadyVideo),
    Sticker(PathBuf, Vec<u8>),
}

fn remake(path: &Path, folder: &Path, form: Form, cut: &Cut) -> Result<Made> {
    let name = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());
    std::fs::create_dir_all(folder)?;
    let to = folder.join(format!("video-{name}.mp4"));
    let look = match form {
        Form::Sticker => {
            let pictures = video::frames(path, cut.from, cut.to, STEPS, sticker::SIDE)?;
            let file = sticker::make_moving(pictures, (1000.0 / STEPS) as u32).ok_or_else(windows::core::Error::empty)?;
            let to = folder.join(format!("sticker-{name}.webp"));
            std::fs::write(&to, &file)?;
            return Ok(Made::Sticker(to, file));
        }
        Form::Round => {
            video::round(path, &to, &video::inspect(path)?, cut)?;
            VideoLook::Round
        }
        Form::Gif | Form::Video => {
            video::convert(path, &to, &video::inspect(path)?, cut)?;
            if form == Form::Gif { VideoLook::Gif } else { VideoLook::Usual }
        }
    };
    Ok(Made::Video(ReadyVideo { look, ..super::super::images::ready(&to)? }))
}

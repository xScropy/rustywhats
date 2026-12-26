//! Changing an attached photo before it is sent.

use std::sync::Arc;

use windows::Win32::UI::Input::KeyboardAndMouse::{SetCapture, SetFocus};
use windows::core::Result;

use super::super::editor::{Editor, Press, Tool};
use super::super::images::PHOTO;
use super::actions::{ATTACHED, Attachment, PhotoDraft};
use super::{App, Event, main_area};
use crate::link::Update;

impl App {
    /// The attached photos, by their place among all that is attached.
    fn photos(&self) -> Vec<usize> {
        let all = self.attachment.iter().chain(&self.more).enumerate();
        all.filter(|(_, one)| matches!(one, Attachment::Photo(_))).map(|(index, _)| index).collect()
    }

    /// The "Edit" button: the photo, or a question which of them.
    pub(super) fn press_edit(&mut self) {
        match self.photos()[..] {
            [] => {}
            [index] => self.edit_photo(index),
            _ => self.modal = Some(super::actions::Modal::WhichPhoto(self.photos())),
        }
    }

    pub(super) fn edit_photo(&mut self, index: usize) {
        let photo = if index == 0 { self.attachment.as_ref() } else { self.more.get(index - 1) };
        let Some(Attachment::Photo(photo)) = photo else { return };
        let notifier = self.notifier.clone();
        self.decoder.open(photo.source.clone(), 1100, move |picture| {
            notifier.send(match picture {
                Some(picture) => Event::EditorPhoto(picture),
                None => Event::Update(Update::Notice("This photo cannot be changed.".into())),
            });
        });
        self.emoji = None;
        self.editor = Some(Editor::new(index));
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn close_editor(&mut self) {
        self.editor = None;
        let _ = self.field.clear();
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn click_editor(&mut self, x: f32, y: f32) -> Result<()> {
        let main = main_area(self.areas());
        let Some(editor) = &mut self.editor else { return Ok(()) };
        match editor.hit(x, y, main) {
            Press::Close => self.close_editor(),
            Press::Done => self.finish_editing(),
            Press::Tool(tool) => {
                editor.tool = tool;
                self.field.clear()?;
                self.place_boxes();
                if tool == Tool::Write {
                    unsafe {
                        let _ = SetFocus(Some(self.field.hwnd));
                    }
                }
            }
            Press::Turn => editor.turn(),
            Press::Undo => editor.undo(),
            Press::Color(color) => editor.set_color(color),
            Press::Photo => {
                editor.start(x, y, main);
                unsafe { SetCapture(self.hwnd) };
            }
            Press::Nothing => {}
        }
        self.redraw();
        Ok(())
    }

    /// Enter in the box: puts the words on the photo.
    pub(super) fn write_on_photo(&mut self) -> Result<()> {
        let text = self.field.text()?.replace('\n', " ").trim().to_owned();
        if let Some(editor) = self.editor.as_mut().filter(|_| !text.is_empty()) {
            editor.write(&text);
            self.field.clear()?;
        }
        self.redraw();
        Ok(())
    }

    fn finish_editing(&mut self) {
        let Some(editor) = self.editor.take() else { return };
        let index = editor.index;
        if editor.is_changed() {
            let photo = if index == 0 { self.attachment.as_ref() } else { self.more.get(index - 1) };
            let Some(Attachment::Photo(photo)) = photo else { return self.close_editor() };
            let (notifier, before) = (self.notifier.clone(), photo.source.clone());
            self.decoder.change(photo.source.clone(), PHOTO, editor.edits, move |made| {
                let photo = made.map(|(source, ready)| PhotoDraft { ready, source: Arc::new(source) });
                notifier.send(Event::Edited { before, photo });
            });
            self.changing += 1;
        }
        self.close_editor();
    }

    /// Puts the changed photo in place of the one it was made from, which may
    /// have been taken away meanwhile.
    pub(super) fn edited(&mut self, before: &Arc<Vec<u8>>, photo: Option<PhotoDraft>) -> Result<()> {
        self.changing = self.changing.saturating_sub(1);
        let Some(photo) = photo else {
            // Better not sent than sent without the change.
            self.send_changed = false;
            self.notice = Some("The photo could not be changed.".into());
            return Ok(());
        };
        let is_it = |one: &Attachment| matches!(one, Attachment::Photo(old) if Arc::ptr_eq(&old.source, before));
        if self.attachment.as_ref().is_some_and(is_it) {
            self.images.forget(&ATTACHED);
            self.show_attached(&photo.ready.preview);
            self.attachment = Some(Attachment::Photo(photo));
        } else if let Some(at) = self.more.iter().position(is_it) {
            self.more[at] = Attachment::Photo(photo);
        }
        if self.changing == 0 && std::mem::take(&mut self.send_changed) {
            return self.send_message();
        }
        Ok(())
    }
}

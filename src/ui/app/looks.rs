//! How the window looks beyond light and dark: font, sizes, a colour and a
//! picture of your own, and how wide its columns are.

use windows::Win32::Foundation::COLORREF;
use windows::Win32::UI::Controls::Dialogs::{CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::{IDC_SIZEWE, LoadCursorW, SetCursor};
use windows::core::Result;

use super::super::canvas::{Canvas, Rect};
use super::super::images::Key;
use super::super::text::TextEngine;
use super::super::theme::Colors;
use super::{App, Areas, Event, FONT};

/// How near the mouse must be to an edge to take it.
const REACH: f32 = 4.0;
/// Of the list of chats, and of the column beside the chat.
pub(super) const SIDE: (f32, f32) = (200.0, 480.0);
pub(super) const BESIDE: (f32, f32) = (240.0, 460.0);

/// Which edge of a column is being moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Side,
    Beside,
}

impl App {
    /// Keeps a setting that is not one of a few.
    pub(super) fn keep_text(&self, name: String, value: String) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.set_setting(&name, &value) {
                notifier.send(Event::Failed(error.to_string()));
            }
        });
    }

    /// Takes the font and the size of messages from the settings.
    pub(super) fn use_font(&mut self) -> Result<()> {
        self.engine = TextEngine::with(FONT, &self.settings.font, self.settings.words)?;
        for text_box in [&mut self.composer, &mut self.search, &mut self.field] {
            text_box.set_family(&self.settings.font);
        }
        self.use_font_size();
        self.color_panes();
        self.conversation.lay_out_again();
        self.sidebar.lay_out_again();
        self.redraw();
        Ok(())
    }

    pub(super) fn choose_font(&mut self, font: String) -> Result<()> {
        self.settings.font.clone_from(&font);
        self.keep_text("font".into(), font);
        self.use_font()
    }

    pub(super) fn choose_own_color(&mut self, color: u32) {
        self.settings.colors = Colors::Own(color);
        self.keep_text("colors".into(), format!("#{color:06x}"));
        self.choose_theme();
    }

    /// The picture behind the messages: of this chat, or else of all.
    pub(super) fn background(&self) -> Option<&str> {
        let own = self.conversation.chat_id.and_then(|chat_id| self.backgrounds.get(&chat_id));
        own.or(self.backgrounds.get(&0)).map(String::as_str).filter(|file| !file.is_empty())
    }

    /// Sets it for one chat, or with 0 for all; nothing takes it away.
    pub(super) fn choose_background(&mut self, chat_id: i64, file: Option<std::path::PathBuf>) {
        let kept = file.map(|file| {
            // A copy, so it stays when the picture is moved.
            let name = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());
            let to = self.options.folder.join(format!("background-{name}.img"));
            std::fs::copy(&file, &to).map(|_| to.to_string_lossy().into_owned())
        });
        let kept = match kept {
            Some(Err(error)) => {
                self.notice = Some(format!("The picture could not be kept: {error}"));
                return;
            }
            Some(Ok(kept)) => kept,
            None => String::new(),
        };
        if let Some(old) = self.backgrounds.insert(chat_id, kept.clone()).filter(|old| !old.is_empty()) {
            self.images.forget(&Key::Back(old.clone()));
            let _ = std::fs::remove_file(old);
        }
        self.keep_text(format!("background.{chat_id}"), kept);
        self.redraw();
    }

    pub(super) fn paint_background(&self, canvas: &Canvas, area: Rect) -> Result<()> {
        let theme = &self.theme;
        canvas.fill(area, theme.page)?;
        let Some(file) = self.background() else { return Ok(()) };
        if let Some(picture) = self.images.get(&Key::Back(file.to_owned())) {
            canvas.clipped(area, || {
                canvas.picture(area, 0.0, picture)?;
                // Dates and names between the bubbles must stay readable.
                canvas.fill_see_through(area, theme.page, if theme.dark { 0.45 } else { 0.25 })
            })?;
        }
        Ok(())
    }

    /// The edge under the mouse.
    fn edge_at(&self, x: f32, areas: &Areas) -> Option<Edge> {
        if (x - areas.list.x - areas.list.width).abs() < REACH {
            return Some(Edge::Side);
        }
        (areas.details.width > 0.0 && !self.has_side_pane() && (x - areas.details.x).abs() < REACH).then_some(Edge::Beside)
    }

    /// Takes hold of an edge; whether there was one.
    pub(super) fn take_edge(&mut self, x: f32) -> bool {
        self.edge = self.edge_at(x, &self.areas());
        if self.edge.is_some() {
            unsafe { SetCapture(self.hwnd) };
        }
        self.edge.is_some()
    }

    /// Follows the mouse with an edge; shows that there is one otherwise.
    pub(super) fn move_edge(&mut self, x: f32) -> bool {
        let areas = self.areas();
        let edge = self.edge.or_else(|| self.edge_at(x, &areas));
        if edge.is_some() {
            unsafe {
                if let Ok(arrows) = LoadCursorW(None, IDC_SIZEWE) {
                    SetCursor(Some(arrows));
                }
            }
        }
        match self.edge {
            Some(Edge::Side) => self.settings.side = Some((x - areas.list.x).clamp(SIDE.0, SIDE.1).round()),
            Some(Edge::Beside) => {
                let right = areas.details.x + areas.details.width;
                self.settings.beside = Some((right - x).clamp(BESIDE.0, BESIDE.1).round());
            }
            None => return false,
        }
        self.place_boxes();
        self.redraw();
        true
    }

    /// The button is up: the width is kept.
    pub(super) fn leave_edge(&mut self) -> bool {
        let kept = match self.edge.take() {
            Some(Edge::Side) => ("side.width", self.settings.side),
            Some(Edge::Beside) => ("beside.width", self.settings.beside),
            None => return false,
        };
        self.keep_text(kept.0.into(), kept.1.unwrap_or(0.0).to_string());
        true
    }
}

/// Windows' own question for a colour.
pub(super) fn ask_color(owner: windows::Win32::Foundation::HWND, before: u32) -> Option<u32> {
    let swap = |rgb: u32| (rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16 & 0xFF;
    let mut others = [COLORREF(0x00FF_FFFF); 16];
    let mut question = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: COLORREF(swap(before)),
        lpCustColors: others.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
        ..Default::default()
    };
    unsafe { ChooseColorW(&mut question) }.as_bool().then(|| swap(question.rgbResult.0))
}

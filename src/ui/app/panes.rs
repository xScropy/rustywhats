//! A second chat beside the open one, and chats in windows of their own.
//! Each can be read and written in; everything else is in the main window.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HDC, InvalidateRect, PAINTSTRUCT, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VIRTUAL_KEY, VK_NEXT, VK_PRIOR, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

use super::super::avatar;
use super::super::canvas::{Canvas, Rect, client_size};
use super::super::composer::Composer;
use super::super::conversation::{Conversation, Hit};
use super::super::text::{Style, icon};
use super::super::theme::color;
use super::super::voice::Playback;
use super::{App, Event, PAGE, WM_BOX_KEY};
use crate::link::Command;
use crate::store::{Kind, Message, NewMessage};

const HEAD: f32 = 52.0;
const FOOT: f32 = 62.0;
/// The least the main chat and the one beside it need together.
pub(super) const ROOM: f32 = 640.0;
/// More at once would only slow every change down.
const MOST: usize = 6;

pub(super) struct Pane {
    pub chat_id: i64,
    pub conversation: Conversation,
    pub composer: Composer,
    has_text: bool,
    /// Nothing for the one beside the open chat.
    window: Option<Window>,
}

struct Window {
    hwnd: HWND,
    canvas: Option<Canvas>,
    active: bool,
}

fn head(area: Rect) -> Rect {
    Rect { height: HEAD, ..area }
}

fn foot(area: Rect) -> Rect {
    Rect { y: area.bottom() - FOOT, height: FOOT, ..area }
}

fn messages(area: Rect) -> Rect {
    Rect { y: area.y + HEAD, height: (area.height - HEAD - FOOT).max(1.0), ..area }
}

fn text_box(area: Rect) -> Rect {
    let foot = foot(area);
    Rect { x: foot.x + 16.0, y: foot.y + 12.0, width: (foot.width - 76.0).max(1.0), height: 40.0 }
}

fn send_button(area: Rect) -> Rect {
    let foot = foot(area);
    Rect { x: foot.x + foot.width - 52.0, y: foot.y + 9.0, width: 44.0, height: 44.0 }
}

fn head_button(area: Rect, at: usize) -> Rect {
    Rect { x: area.x + area.width - 44.0 - at as f32 * 40.0, y: area.y + 7.0, width: 38.0, height: 38.0 }
}

impl App {
    fn side_pane(&self) -> Option<usize> {
        self.panes.iter().position(|pane| pane.window.is_none())
    }

    pub(super) fn has_side_pane(&self) -> bool {
        self.side_pane().is_some()
    }

    fn pane_of(&self, hwnd: HWND) -> Option<usize> {
        self.panes.iter().position(|pane| pane.window.as_ref().is_some_and(|window| window.hwnd == hwnd))
    }

    /// The pane whose text box this is.
    pub(super) fn pane_of_box(&self, hwnd: HWND) -> Option<usize> {
        self.panes.iter().position(|pane| pane.composer.hwnd == hwnd)
    }

    /// Whether this chat is being looked at in a window of its own.
    pub(super) fn is_watched(&self, chat_id: i64) -> bool {
        self.panes.iter().any(|pane| pane.chat_id == chat_id && pane.window.as_ref().is_some_and(|window| window.active))
    }

    /// A message shown anywhere.
    pub(super) fn known_message(&self, message_id: i64) -> Option<&Message> {
        let others = self.panes.iter().map(|pane| &pane.conversation);
        std::iter::once(&self.conversation).chain(others).find_map(|chat| chat.message(message_id))
    }

    fn make_pane(&self, chat_id: i64, parent: HWND, window: Option<Window>) -> Result<Pane> {
        let mut composer = Composer::new(parent, self.settings.words, self.dpi.round() as u32, Some(WM_BOX_KEY))?;
        composer.set_family(&self.settings.font);
        composer.set_font(self.settings.words, self.dpi.round() as u32);
        composer.set_colors(self.theme.ink, self.theme.panel);
        composer.set_cue("Write a message…", self.theme.muted);
        let is_group = self.chats.iter().any(|chat| chat.id == chat_id && chat.is_group);
        let mut conversation = Conversation::default();
        conversation.open(chat_id, is_group);
        Ok(Pane { chat_id, conversation, composer, has_text: false, window })
    }

    /// Shows a chat beside the open one, or alone in a window where there is
    /// no room.
    pub(super) fn open_beside(&mut self, chat_id: i64) -> Result<()> {
        let areas = self.areas();
        if areas.header.width + areas.details.width < ROOM {
            return self.open_window(chat_id);
        }
        if let Some(at) = self.side_pane() {
            self.panes.remove(at);
        }
        self.close_pages();
        let pane = self.make_pane(chat_id, self.hwnd, None)?;
        self.panes.push(pane);
        self.load_pane(chat_id);
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    pub(super) fn open_window(&mut self, chat_id: i64) -> Result<()> {
        if let Some(window) = self.panes.iter().filter(|pane| pane.chat_id == chat_id).find_map(|pane| pane.window.as_ref()) {
            unsafe {
                let _ = SetForegroundWindow(window.hwnd);
            }
            return Ok(());
        }
        if self.panes.len() >= MOST {
            self.notice = Some(format!("{MOST} chats are open beside the main one. Close one first."));
            return Ok(());
        }
        let name = self.chats.iter().find(|chat| chat.id == chat_id).map(|chat| chat.name.clone()).unwrap_or_default();
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("RustyWhatsChat"),
                ..Default::default()
            };
            // Fails harmlessly after the first time.
            RegisterClassW(&class);
            let scale = |value: f32| (value * self.dpi / 96.0) as i32;
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("RustyWhatsChat"),
                &HSTRING::from(name),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                scale(460.0),
                scale(640.0),
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let icon = SendMessageW(self.hwnd, WM_GETICON, Some(WPARAM(ICON_BIG as usize)), None);
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0)));
            let pane = self.make_pane(chat_id, hwnd, Some(Window { hwnd, canvas: None, active: false }))?;
            self.panes.push(pane);
            self.color_panes();
            // The same app answers for it, on the same thread.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, GetWindowLongPtrW(self.hwnd, GWLP_USERDATA));
            self.load_pane(chat_id);
            self.place_panes();
            // Its messages come once this one is done with.
            let _ = PostMessageW(Some(hwnd), WM_SHOW_PANE, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    pub(super) fn close_side_pane(&mut self) {
        if let Some(at) = self.side_pane() {
            let pane = self.panes.remove(at);
            unsafe {
                let _ = DestroyWindow(pane.composer.hwnd);
            }
            self.place_boxes();
            self.focus_composer();
            self.redraw();
        }
    }

    /// Before the app goes: nothing may ask for it afterwards.
    pub(super) fn close_panes(&mut self) {
        for pane in std::mem::take(&mut self.panes) {
            if let Some(window) = &pane.window {
                unsafe {
                    SetWindowLongPtrW(window.hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(window.hwnd);
                }
            }
        }
    }

    /// After a change of the colours or the font.
    pub(super) fn color_panes(&mut self) {
        let (theme, dpi) = (self.theme, self.dpi.round() as u32);
        for pane in &mut self.panes {
            pane.composer.set_family(&self.settings.font);
            pane.composer.set_font(self.settings.words, dpi);
            pane.composer.set_colors(theme.ink, theme.panel);
            pane.composer.set_cue("Write a message…", theme.muted);
            pane.conversation.lay_out_again();
            if let Some(window) = &mut pane.window {
                window.canvas = None;
                let dark = windows::core::BOOL::from(theme.dark);
                unsafe {
                    let size = size_of_val(&dark) as u32;
                    let _ = DwmSetWindowAttribute(window.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), size);
                }
            }
        }
        self.redraw_panes();
    }

    pub(super) fn redraw_panes(&self) {
        for window in self.panes.iter().filter_map(|pane| pane.window.as_ref()) {
            unsafe {
                let _ = InvalidateRect(Some(window.hwnd), None, false);
            }
        }
    }

    /// Reads the newest messages of a pane's chat.
    pub(super) fn load_pane(&self, chat_id: i64) {
        let Some(pane) = self.panes.iter().find(|pane| pane.chat_id == chat_id) else { return };
        let size = pane.conversation.refresh_size(PAGE);
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let more = |messages: &Vec<Message>| messages.len() == size as usize;
            notifier.finish(store.page(chat_id, None, size).map(|messages| Event::PaneNewest { chat_id, more: more(&messages), messages }));
        });
    }

    pub(super) fn load_panes(&self) {
        for pane in &self.panes {
            self.load_pane(pane.chat_id);
        }
    }

    pub(super) fn pane_newest(&mut self, chat_id: i64, messages: Vec<Message>, more: bool) -> Result<()> {
        for pane in self.panes.iter_mut().filter(|pane| pane.chat_id == chat_id) {
            if pane.conversation.loading {
                pane.conversation.show(messages.clone(), more, false, None);
            } else {
                pane.conversation.refresh(&self.engine, messages.clone(), more)?;
            }
        }
        self.read_panes();
        self.redraw_panes();
        Ok(())
    }

    pub(super) fn pane_older(&mut self, chat_id: i64, messages: Vec<Message>, has_older: bool) {
        for pane in self.panes.iter_mut().filter(|pane| pane.chat_id == chat_id) {
            pane.conversation.prepend(messages.clone(), has_older);
        }
        self.redraw_panes();
    }

    /// Those looked at down to their end count as read.
    fn read_panes(&self) {
        for pane in &self.panes {
            let is_seen = pane.window.as_ref().map_or(self.active && self.areas().details.width > 0.0, |window| window.active);
            let has_unread = self.chats.iter().any(|chat| chat.id == pane.chat_id && chat.unread > 0);
            if is_seen && has_unread && pane.conversation.at_end() {
                self.take_unread(pane.chat_id);
            }
        }
    }

    pub(super) fn place_panes(&self) {
        let beside = self.areas().details;
        for pane in &self.panes {
            let (area, show) = match &pane.window {
                Some(window) => match client_size(window.hwnd) {
                    Ok(size) => (self.pane_area(size), true),
                    Err(_) => continue,
                },
                None => (beside, beside.width > 0.0),
            };
            let place = text_box(area);
            let scale = |value: f32| (value * self.dpi / 96.0).round() as i32;
            unsafe {
                let _ = MoveWindow(pane.composer.hwnd, scale(place.x), scale(place.y), scale(place.width), scale(place.height), true);
                let _ = ShowWindow(pane.composer.hwnd, if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    fn pane_area(&self, (width, height): (u32, u32)) -> Rect {
        Rect { x: 0.0, y: 0.0, width: width as f32 * 96.0 / self.dpi, height: height as f32 * 96.0 / self.dpi }
    }

    pub(super) fn paint_side_pane(&mut self, canvas: &Canvas, area: Rect) -> Result<()> {
        let Some(at) = self.side_pane().filter(|_| area.width > 0.0) else { return Ok(()) };
        let mut pane = self.panes.remove(at);
        let painted = self.paint_pane(&mut pane, canvas, area);
        self.panes.insert(at, pane);
        painted?;
        canvas.fill(Rect { width: 1.0, ..area }, self.theme.line)
    }

    fn paint_pane(&self, pane: &mut Pane, canvas: &Canvas, area: Rect) -> Result<()> {
        let theme = &self.theme;
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let (top, low) = (head(area), foot(area));
        canvas.fill(area, theme.page)?;
        canvas.fill(top, theme.panel)?;
        canvas.fill(Rect { y: top.bottom() - 1.0, height: 1.0, ..top }, theme.line)?;
        if let Some(chat) = self.chats.iter().find(|chat| chat.id == pane.chat_id) {
            let face = Rect { x: top.x + 12.0, y: top.y + 8.0, width: 36.0, height: 36.0 };
            avatar::paint(canvas, &self.engine, &self.images, &chat.jid, &chat.name, face)?;
            let (below, live) = self.typing_text(chat).map_or((String::new(), false), |text| (text, true));
            let room = top.width - 150.0;
            let y = if live { 7.0 } else { 15.0 };
            self.engine.label(&chat.name, Style::Strong, room)?.draw(target, top.x + 58.0, top.y + y, &ink);
            self.engine.label(&below, Style::Small, room)?.draw(target, top.x + 58.0, top.y + 28.0, &canvas.brush(theme.accent)?);
        }
        for (at, symbol) in pane_buttons(pane).iter().enumerate() {
            let place = head_button(area, at);
            self.engine.label(symbol, Style::Icon, 30.0)?.draw(target, place.x + 11.0, place.y + 11.0, &muted);
        }
        let playing = self.playback.as_ref().map(Playback::view);
        pane.conversation.quick.clear();
        let own = self.theme_of(pane.conversation.chat_id);
        pane.conversation.paint(canvas, &self.engine, &self.images, &own, messages(area), playing)?;
        canvas.fill(low, theme.panel)?;
        canvas.fill(Rect { height: 1.0, ..low }, theme.line)?;
        let send = send_button(area);
        let tone = canvas.brush(if pane.has_text { theme.accent } else { theme.muted })?;
        self.engine.label(icon::SEND, Style::Icon, 30.0)?.draw(target, send.x + 13.0, send.y + 13.0, &tone);
        if pane.conversation.wants_older() {
            pane.conversation.loading = true;
            let (chat_id, before, notifier) = (pane.chat_id, pane.conversation.oldest(), self.notifier.clone());
            self.worker.run(move |store| {
                notifier.finish(store.page(chat_id, before, PAGE).map(|messages| Event::PaneOlder {
                    chat_id,
                    has_older: messages.len() == PAGE as usize,
                    messages,
                }));
            });
        }
        Ok(())
    }

    fn paint_window(&mut self, at: usize, context: HDC) -> Result<()> {
        let mut pane = self.panes.remove(at);
        let painted = (|| {
            let Some(window) = &mut pane.window else { return Ok(()) };
            let size = client_size(window.hwnd)?;
            let canvas = match window.canvas.take().filter(|canvas| (canvas.width, canvas.height) == size) {
                Some(canvas) => canvas,
                None => Canvas::new(&self.factory, size.0, size.1, self.dpi)?,
            };
            unsafe {
                canvas.target.BeginDraw();
                canvas.target.Clear(Some(&color(self.theme.page)));
            }
            let drawn = self.paint_pane(&mut pane, &canvas, self.pane_area(size));
            unsafe { canvas.target.EndDraw(None, None)? };
            drawn?;
            canvas.copy_to(context)?;
            if let Some(window) = &mut pane.window {
                window.canvas = Some(canvas);
            }
            Ok(())
        })();
        self.panes.insert(at.min(self.panes.len()), pane);
        self.load_images();
        painted
    }

    pub(super) fn click_side_pane(&mut self, x: f32, y: f32, area: Rect) -> Result<()> {
        match self.side_pane() {
            Some(at) => self.click_pane(at, x, y, area),
            None => Ok(()),
        }
    }

    fn click_pane(&mut self, at: usize, x: f32, y: f32, area: Rect) -> Result<()> {
        let pane = &mut self.panes[at];
        let (chat_id, is_side) = (pane.chat_id, pane.window.is_none());
        let button = (0..pane_buttons(pane).len()).find(|at| head_button(area, *at).contains(x, y));
        match (button, is_side) {
            (Some(0), true) => {
                self.close_side_pane();
                return Ok(());
            }
            (Some(1), true) => {
                self.close_side_pane();
                return self.open_window(chat_id);
            }
            (Some(_), _) => {
                self.show_window();
                self.close_pages();
                self.open_chat(chat_id, None);
                self.redraw();
                return Ok(());
            }
            (None, _) => {}
        }
        if send_button(area).contains(x, y) {
            return self.send_from_pane(at);
        }
        if messages(area).contains(x, y) {
            if let Some(address) = pane.conversation.link_at(x, y) {
                self.open_link(&address);
                return Ok(());
            }
            match pane.conversation.hit(x, y) {
                Some(Hit::Voice { message_id }) => self.press_voice(message_id),
                Some(Hit::Speed { .. }) => self.change_speed(),
                Some(Hit::Wave { message_id, at }) => {
                    if let Some(playback) = self.playback.as_ref().filter(|playback| playback.message_id == message_id) {
                        playback.player.seek(at);
                    }
                }
                Some(Hit::Photo { message_id }) => {
                    let photo = self.known_message(message_id).filter(|message| message.kind == Kind::Photo && message.media.once == 0);
                    match photo.map(|photo| photo.file.clone().filter(|file| std::path::Path::new(file).exists())) {
                        Some(Some(file)) => {
                            self.show_window();
                            self.look_at(file, message_id);
                        }
                        Some(None) => self.tell(Command::Fetch { message_id, asked: true }),
                        None => self.notice = Some("Open the chat in the main window for this.".into()),
                    }
                }
                _ => {}
            }
        }
        if let Some(pane) = self.panes.get(at) {
            unsafe {
                let _ = SetFocus(Some(pane.composer.hwnd));
            }
        }
        self.redraw();
        Ok(())
    }

    fn send_from_pane(&mut self, at: usize) -> Result<()> {
        let pane = &mut self.panes[at];
        let text = pane.composer.text()?.trim().to_owned();
        if text.is_empty() {
            return Ok(());
        }
        let chat_id = pane.chat_id;
        pane.composer.clear()?;
        pane.has_text = false;
        pane.conversation.scroll_by(f32::MAX);
        self.send_text(chat_id, text);
        self.redraw();
        Ok(())
    }

    /// Plain words for a chat that need not be the open one.
    pub(super) fn send_text(&self, chat_id: i64, text: String) {
        if self.backend.is_some() {
            self.tell(Command::Send { chat_id, text, reply_to: None, mentions: Vec::new(), card: None });
        } else {
            self.store_locally(NewMessage { chat_id, text, ..Default::default() }, None);
        }
    }

    pub(super) fn wheel_side_pane(&mut self, delta: f32) {
        if let Some(at) = self.side_pane() {
            self.panes[at].conversation.scroll_by(delta);
            self.redraw();
        }
    }

    pub(super) fn pane_key(&mut self, at: usize, key: VIRTUAL_KEY) -> Result<()> {
        match key {
            VK_RETURN => return self.send_from_pane(at),
            VK_PRIOR => self.panes[at].conversation.scroll_by(-400.0),
            VK_NEXT => self.panes[at].conversation.scroll_by(400.0),
            _ => return Ok(()),
        }
        self.redraw();
        self.redraw_panes();
        Ok(())
    }

    pub(super) fn pane_written(&mut self, at: usize) -> Result<()> {
        let pane = &mut self.panes[at];
        let has_text = !pane.composer.text()?.trim().is_empty();
        if std::mem::replace(&mut pane.has_text, has_text) != has_text {
            self.redraw();
            self.redraw_panes();
        }
        self.panes[at].composer.text_changed()
    }
}

/// What the head of a pane offers, from the right.
fn pane_buttons(pane: &Pane) -> &'static [&'static str] {
    if pane.window.is_none() { &[icon::CLOSE, icon::FLOAT] } else { &[icon::CHATS] }
}

const WM_SHOW_PANE: u32 = WM_APP + 20;

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, message, wparam, lparam);
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
        let Some(Ok(mut app)) = pointer.as_ref().map(RefCell::try_borrow_mut) else {
            if message == WM_PAINT && !pointer.is_null() {
                // Busy: asked again shortly, or Windows would ask without end.
                SetTimer(Some(hwnd), 1, 30, None);
                let mut paint = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            return default();
        };
        let Some(at) = app.pane_of(hwnd) else {
            drop(app);
            return default();
        };
        let area = client_size(hwnd).map(|size| app.pane_area(size)).unwrap_or_default();
        let scale = 96.0 / app.dpi;
        let point = |lparam: LPARAM| (lparam.0 as i16 as f32 * scale, (lparam.0 >> 16) as i16 as f32 * scale);
        let result = match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let context = BeginPaint(hwnd, &mut paint);
                let result = app.paint_window(at, context);
                let _ = EndPaint(hwnd, &paint);
                result
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), wparam.0);
                app.redraw_panes();
                Ok(())
            }
            WM_SHOW_PANE => {
                let text_box = app.panes[at].composer.hwnd;
                // Showing sends messages that need the app again.
                drop(app);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetFocus(Some(text_box));
                return LRESULT(0);
            }
            WM_SIZE => {
                app.place_panes();
                app.redraw_panes();
                Ok(())
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_ACTIVATE => {
                let active = wparam.0 & 0xFFFF != 0;
                let text_box = app.panes[at].composer.hwnd;
                if let Some(window) = &mut app.panes[at].window {
                    window.active = active;
                }
                if !app.active {
                    // You are here, though not in the main window.
                    app.tell(Command::Active(active));
                }
                app.read_panes();
                drop(app);
                if active {
                    let _ = SetFocus(Some(text_box));
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point(lparam);
                app.click_pane(at, x, y, area)
            }
            WM_MOUSEWHEEL => {
                let mut at_mouse = windows::Win32::Foundation::POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut at_mouse);
                let notches = (wparam.0 >> 16) as i16 as f32 / 120.0;
                app.panes[at].conversation.scroll_by(-notches * 90.0);
                app.redraw_panes();
                Ok(())
            }
            WM_BOX_KEY => app.box_key(VIRTUAL_KEY(wparam.0 as u16), HWND(lparam.0 as *mut _)),
            WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => app.box_changed(HWND(lparam.0 as *mut _)),
            WM_GETMINMAXINFO => {
                let limits = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd) as f32 / 96.0;
                (limits.ptMinTrackSize.x, limits.ptMinTrackSize.y) = ((320.0 * dpi) as i32, (300.0 * dpi) as i32);
                Ok(())
            }
            WM_CLOSE => {
                let pane = app.panes.remove(at);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(app);
                let _ = DestroyWindow(hwnd);
                drop(pane);
                return LRESULT(0);
            }
            _ => {
                drop(app);
                return default();
            }
        };
        if let Err(error) = result {
            eprintln!("chat window message {message:#x} failed: {error}");
        }
        // Questions are asked by the main window.
        if app.modal.is_some() {
            let _ = PostMessageW(Some(app.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_has_room_for_everything_in_a_small_window() {
        let area = Rect { x: 10.0, y: 0.0, width: 300.0, height: 260.0 };
        let (text, send) = (text_box(area), send_button(area));
        assert!(text.width > 150.0 && text.x + text.width <= send.x + 1.0 && send.x + send.width <= area.x + area.width);
        assert!(messages(area).height > 100.0 && messages(area).bottom() <= text.y);
        assert!(head_button(area, 1).x > area.x + 150.0);
    }
}

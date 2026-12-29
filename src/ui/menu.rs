//! The menu shown by a right click: a small window of its own, so it can
//! reach past the edge of the main one and lie over the message box.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Factory;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HDC, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use super::canvas::{Canvas, Rect};
use super::text::{Label, Style, TextEngine, icon};
use super::theme::{Theme, color};

const ROW: f32 = 36.0;
const GAP: f32 = 9.0;
const EMOJI: f32 = 42.0;
const STRIP: f32 = 50.0;
const EDGE: f32 = 6.0;
const WATCH_TIMER: usize = 1;

/// One line of a menu.
pub struct Line {
    pub icon: &'static str,
    pub text: String,
    /// Something that cannot be taken back.
    pub danger: bool,
    /// Set apart from the line above.
    pub apart: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Line(usize),
    /// One of the quick reactions; past the last means "another".
    Emoji(usize),
}

/// What a menu is drawn with.
pub struct Look {
    pub engine: TextEngine,
    pub theme: Theme,
    pub factory: ID2D1Factory,
    /// How much larger than usual everything is drawn.
    pub size: f32,
}

struct Menu {
    lines: Vec<(Line, Label, Label, Rect)>,
    emoji: Vec<(Label, Rect)>,
    width: f32,
    height: f32,
}

impl Menu {
    fn new(engine: &TextEngine, lines: Vec<Line>, emoji: &[String]) -> Result<Self> {
        let mut widest: f32 = 150.0;
        let mut made = Vec::with_capacity(lines.len());
        for line in lines {
            let label = engine.label(&line.text, Style::Body, 300.0)?;
            widest = widest.max(label.width);
            made.push((line, label));
        }
        let mut strip = Vec::new();
        if !emoji.is_empty() {
            for one in emoji {
                strip.push(engine.label(one, Style::Emoji, EMOJI)?);
            }
            strip.push(engine.label(icon::ADD, Style::Icon, EMOJI)?);
            widest = widest.max(strip.len() as f32 * EMOJI - 58.0);
        }
        let width = widest + 58.0 + 2.0 * EDGE;
        let cell = (width - 2.0 * EDGE) / strip.len().max(1) as f32;
        let emoji = strip.into_iter().enumerate();
        let emoji: Vec<_> =
            emoji.map(|(at, label)| (label, Rect { x: EDGE + at as f32 * cell, y: EDGE, width: cell, height: 40.0 })).collect();
        let mut y = if emoji.is_empty() { EDGE } else { STRIP };
        let mut placed = Vec::with_capacity(made.len());
        for (at, (line, label)) in made.into_iter().enumerate() {
            if line.apart && at > 0 {
                y += GAP;
            }
            let symbol = engine.label(line.icon, Style::Icon, 30.0)?;
            placed.push((line, symbol, label, Rect { x: EDGE, y, width: width - 2.0 * EDGE, height: ROW }));
            y += ROW;
        }
        Ok(Self { lines: placed, emoji, width, height: y + EDGE })
    }

    fn hit(&self, x: f32, y: f32) -> Option<Pick> {
        let emoji = self.emoji.iter().position(|(_, place)| place.contains(x, y)).map(Pick::Emoji);
        emoji.or_else(|| self.lines.iter().position(|(.., place)| place.contains(x, y)).map(Pick::Line))
    }

    /// The line `by` further than the chosen one, going round.
    fn moved(&self, from: Option<Pick>, by: i32) -> Option<Pick> {
        let count = self.lines.len() as i32;
        let at = match from {
            Some(Pick::Line(at)) => at as i32 + by,
            _ if by > 0 => 0,
            _ => count - 1,
        };
        (count > 0).then(|| Pick::Line(at.rem_euclid(count) as usize))
    }

    fn paint(&self, canvas: &Canvas, theme: &Theme, chosen: Option<Pick>) -> Result<()> {
        let target = &canvas.target;
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&color(theme.panel)));
        }
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        for (at, (label, place)) in self.emoji.iter().enumerate() {
            if chosen == Some(Pick::Emoji(at)) {
                canvas.fill_rounded(*place, 11.0, theme.selected)?;
            }
            let is_add = at + 1 == self.emoji.len();
            let y = place.y + if is_add { 11.0 } else { 4.0 };
            label.draw(target, place.x + (place.width - label.width) / 2.0, y, if is_add { &muted } else { &ink });
        }
        if !self.emoji.is_empty() {
            canvas.fill(Rect { x: EDGE + 6.0, y: STRIP - 3.0, width: self.width - 2.0 * EDGE - 12.0, height: 1.0 }, theme.line)?;
        }
        for (at, (line, symbol, label, place)) in self.lines.iter().enumerate() {
            if line.apart && at > 0 {
                let y = place.y - GAP / 2.0;
                canvas.fill(Rect { x: EDGE + 6.0, y, width: self.width - 2.0 * EDGE - 12.0, height: 1.0 }, theme.line)?;
            }
            if chosen == Some(Pick::Line(at)) {
                canvas.fill_rounded(*place, 9.0, theme.selected)?;
            }
            let danger = canvas.brush(theme.recording)?;
            let (symbol_tone, tone) = if line.danger { (&danger, &danger) } else { (&muted, &ink) };
            symbol.draw(target, place.x + 13.0, place.y + 9.0, symbol_tone);
            label.draw(target, place.x + 43.0, place.y + 7.0, tone);
        }
        unsafe { target.EndDraw(None, None) }
    }
}

thread_local! {
    /// The picture of the open menu, for when Windows asks for it.
    static SHOWN: Cell<*const Canvas> = const { Cell::new(std::ptr::null()) };
}

extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let copy = |context: HDC| {
        // Set only while `run` below keeps the picture alive.
        if let Some(canvas) = unsafe { SHOWN.get().as_ref() } {
            let _ = canvas.copy_to(context);
        }
    };
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            copy(unsafe { BeginPaint(hwnd, &mut paint) });
            let _ = unsafe { EndPaint(hwnd, &paint) };
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            copy(HDC(wparam.0 as *mut _));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        // The keyboard stays with the message box behind.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Where the menu goes: beside the mouse, but whole on the screen.
fn corner(mouse: POINT, size: (i32, i32), screen: RECT) -> (i32, i32) {
    let x = if mouse.x + size.0 > screen.right { mouse.x - size.0 } else { mouse.x };
    let y = if mouse.y + size.1 > screen.bottom { mouse.y - size.1 } else { mouse.y };
    (x.min(screen.right - size.0).max(screen.left), y.min(screen.bottom - size.1).max(screen.top))
}

/// Shows a menu at the mouse and waits for a choice, like Windows' own.
pub fn run(owner: HWND, look: &Look, lines: Vec<Line>, emoji: &[String]) -> Option<Pick> {
    let menu = Menu::new(&look.engine, lines, emoji).ok()?;
    let hwnd = open(owner, look, &menu);
    let (hwnd, canvas) = hwnd.ok()?;
    SHOWN.set(&canvas);
    let picked = unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        SetCapture(hwnd);
        SetTimer(Some(hwnd), WATCH_TIMER, 100, None);
        let picked = wait(owner, hwnd, &menu, &canvas, look);
        let _ = ReleaseCapture();
        SHOWN.set(std::ptr::null());
        let _ = DestroyWindow(hwnd);
        picked
    };
    drop(canvas);
    picked
}

fn open(owner: HWND, look: &Look, menu: &Menu) -> Result<(HWND, Canvas)> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("RustyWhatsMenu"),
            ..Default::default()
        };
        // Fails harmlessly after the first time.
        RegisterClassW(&class);
        let dpi = GetDpiForWindow(owner).max(96) as f32 * look.size;
        let pixels = |length: f32| (length * dpi / 96.0).ceil() as i32;
        let size = (pixels(menu.width), pixels(menu.height));
        let mut mouse = POINT::default();
        GetCursorPos(&mut mouse)?;
        let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST), &mut screen);
        let (x, y) = corner(mouse, size, screen.rcWork);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("RustyWhatsMenu"),
            w!("RustyWhats menu"),
            WS_POPUP,
            x,
            y,
            size.0,
            size.1,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        )?;
        // Windows 10 has neither, and shows plain corners.
        let (round, line) = (DWMWCP_ROUND, look.theme.line.swap_bytes() >> 8);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&raw const line).cast(), size_of_val(&line) as u32);
        let canvas = Canvas::new(&look.factory, size.0 as u32, size.1 as u32, dpi)?;
        menu.paint(&canvas, &look.theme, None)?;
        Ok((hwnd, canvas))
    }
}

unsafe fn wait(owner: HWND, hwnd: HWND, menu: &Menu, canvas: &Canvas, look: &Look) -> Option<Pick> {
    unsafe {
        let front = GetForegroundWindow();
        let scale = 96.0 / (GetDpiForWindow(hwnd).max(96) as f32 * look.size);
        let mut chosen = None;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let mut next = chosen;
            match message.message {
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
                | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK
                    if message.hwnd == hwnd =>
                {
                    let (x, y) = (message.lParam.0 as i16, (message.lParam.0 >> 16) as i16);
                    let hit = menu.hit(f32::from(x) * scale, f32::from(y) * scale);
                    let mut size = RECT::default();
                    let _ = GetClientRect(hwnd, &mut size);
                    let is_inside = (0..size.right).contains(&x.into()) && (0..size.bottom).contains(&y.into());
                    match message.message {
                        WM_MOUSEMOVE => next = if is_inside { hit } else { None },
                        WM_LBUTTONUP | WM_RBUTTONUP if is_inside && hit.is_some() => return hit,
                        WM_LBUTTONUP | WM_RBUTTONUP => {}
                        _ if is_inside => {}
                        WM_RBUTTONDOWN => {
                            // Somewhere else in RustyWhats: its menu comes instead.
                            let mut at = message.pt;
                            let _ = ScreenToClient(owner, &mut at);
                            let mut room = RECT::default();
                            let _ = GetClientRect(owner, &mut room);
                            if (0..room.right).contains(&at.x) && (0..room.bottom).contains(&at.y) {
                                let place = LPARAM((((at.y as u32) << 16) | (at.x as u32 & 0xFFFF)) as isize);
                                let _ = PostMessageW(Some(owner), WM_RBUTTONUP, WPARAM(0), place);
                            }
                            return None;
                        }
                        _ => return None,
                    }
                }
                WM_MOUSEWHEEL => return None,
                WM_KEYDOWN | WM_SYSKEYDOWN => match VIRTUAL_KEY(message.wParam.0 as u16) {
                    VK_DOWN => next = menu.moved(chosen, 1),
                    VK_UP => next = menu.moved(chosen, -1),
                    VK_RETURN if chosen.is_some() => return chosen,
                    _ => return None,
                },
                WM_TIMER if message.hwnd == hwnd => {
                    if GetForegroundWindow() != front || GetCapture() != hwnd {
                        return None;
                    }
                }
                _ => {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                    if !IsWindow(Some(hwnd)).as_bool() {
                        return None;
                    }
                }
            }
            if next != chosen {
                chosen = next;
                let _ = menu.paint(canvas, &look.theme, chosen);
                let _ = InvalidateRect(Some(hwnd), None, false);
                let _ = UpdateWindow(hwnd);
            }
        }
        // Quitting: the main loop must hear of it too.
        PostQuitMessage(message.wParam.0 as i32);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, apart: bool) -> Line {
        Line { icon: icon::REPLY, text: text.into(), danger: false, apart }
    }

    #[test]
    fn every_line_and_emoji_can_be_reached_by_mouse_and_keys() {
        let engine = TextEngine::new(16.0).unwrap();
        let emoji: Vec<String> = ["👍", "❤️", "😂"].map(str::to_owned).to_vec();
        let menu = Menu::new(&engine, vec![line("Reply", false), line("Copy", false), line("Delete", true)], &emoji).unwrap();
        let mut found = Vec::new();
        for y in 0..menu.height as i32 {
            for x in 0..menu.width as i32 {
                found.extend(menu.hit(x as f32, y as f32).filter(|pick| !found.contains(pick)));
            }
        }
        assert_eq!(found.len(), 4 + 3);
        assert_eq!(menu.moved(None, 1), Some(Pick::Line(0)));
        assert_eq!(menu.moved(Some(Pick::Line(2)), 1), Some(Pick::Line(0)));
        assert_eq!(menu.moved(None, -1), Some(Pick::Line(2)));
    }

    #[test]
    fn a_menu_stays_on_the_screen() {
        let screen = RECT { left: 0, top: 0, right: 1000, bottom: 800 };
        assert_eq!(corner(POINT { x: 10, y: 20 }, (200, 300), screen), (10, 20));
        assert_eq!(corner(POINT { x: 990, y: 790 }, (200, 300), screen), (790, 490));
        assert_eq!(corner(POINT { x: 5, y: 100 }, (200, 790), screen), (5, 0));
    }
}

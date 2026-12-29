//! Plays a video inside the window. Windows decodes and draws it into a child
//! window; the controls below are drawn by the app.

use std::path::Path;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, Interface, PCWSTR, Result, implement, w};

use super::canvas::{Canvas, Rect};
use super::clock;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::video::Session;

const TOP: f32 = 48.0;
const BOTTOM: f32 = 64.0;

#[implement(IMFMediaEngineNotify)]
struct Notify {
    window: isize,
    message: u32,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    /// Comes from another thread, so it is only passed on.
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        unsafe { PostMessageW(Some(HWND(self.window as *mut _)), self.message, WPARAM(event as usize), LPARAM(0)) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Close,
    Toggle,
    Seek(f32),
    /// Into a small window over all others.
    Float,
}

/// What the small window tells, in place of an event of the player.
pub const FLOAT_CLOSED: usize = 0x1_0000;
pub const FLOAT_PRESSED: usize = 0x1_0001;
pub const FLOAT_SIZED: usize = 0x1_0002;
pub const FLOAT_BACK: usize = 0x1_0003;

pub struct VideoPlayer {
    engine: IMFMediaEngine,
    screen: HWND,
    parent: HWND,
    message: u32,
    /// The small window, while there is one.
    window: Option<HWND>,
    _session: Session,
}

impl VideoPlayer {
    /// Opens and starts a video; events arrive at `parent` as `message`.
    pub fn open(parent: HWND, path: &Path, message: u32) -> Result<Self> {
        let session = Session::start()?;
        unsafe {
            let screen = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                None,
                None,
            )?;
            let result = start(parent, screen, path, message);
            if result.is_err() {
                let _ = DestroyWindow(screen);
            }
            Ok(Self { engine: result?, screen, parent, message, window: None, _session: session })
        }
    }

    pub fn is_paused(&self) -> bool {
        unsafe { self.engine.IsPaused().as_bool() || self.engine.IsEnded().as_bool() }
    }

    fn progress(&self) -> (f64, f64) {
        let (at, length) = unsafe { (self.engine.GetCurrentTime(), self.engine.GetDuration()) };
        let known = |time: f64| if time.is_finite() { time.max(0.0) } else { 0.0 };
        (known(at), known(length))
    }

    pub fn toggle(&self) -> Result<()> {
        unsafe {
            if self.engine.IsEnded().as_bool() {
                self.engine.SetCurrentTime(0.0)?;
            }
            if self.is_paused() { self.engine.Play() } else { self.engine.Pause() }
        }
    }

    pub fn seek(&self, to: f32) -> Result<()> {
        unsafe { self.engine.SetCurrentTime(self.progress().1 * f64::from(to.clamp(0.0, 1.0))) }
    }

    /// Places the picture; `scale` turns the app's units into pixels.
    pub fn place(&self, area: Rect, scale: f32) {
        let screen = Self::screen_area(area);
        let pixels = |value: f32| (value * scale).round() as i32;
        unsafe {
            let _ = MoveWindow(
                self.screen,
                pixels(screen.x),
                pixels(screen.y),
                pixels(screen.width).max(1),
                pixels(screen.height).max(1),
                true,
            );
            if let Ok(extended) = self.engine.cast::<IMFMediaEngineEx>() {
                // Draws the current picture at the new size, even while paused.
                let _ = extended.UpdateVideoStream(None, None, None);
            }
        }
    }

    /// Moves the picture into a small window that stays over all others.
    pub fn float(&mut self) -> Result<()> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(float_procedure),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_HAND)?,
                lpszClassName: w!("RustyWhatsFloat"),
                style: CS_DBLCLKS,
                ..Default::default()
            };
            // Fails harmlessly after the first time.
            RegisterClassW(&class);
            let scale = GetDpiForWindow(self.parent).max(96) as i32;
            let (width, height) = (360 * scale / 96, 230 * scale / 96);
            let mut desk = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut desk).cast()), Default::default())?;
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("RustyWhatsFloat"),
                w!("RustyWhats video: click to pause, double click to go back"),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
                desk.right - width - 24,
                desk.bottom - height - 24,
                width,
                height,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            SetWindowLongPtrW(window, GWLP_USERDATA, self.parent.0 as isize);
            SetPropW(window, FLOAT_MESSAGE, Some(HANDLE(self.message as usize as *mut _)))?;
            SetParent(self.screen, Some(window))?;
            self.window = Some(window);
            self.fill_float();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    /// Fits the picture to the small window.
    pub fn fill_float(&self) {
        let Some(window) = self.window else { return };
        let mut inside = RECT::default();
        unsafe {
            let _ = GetClientRect(window, &mut inside);
            let _ = MoveWindow(self.screen, 0, 0, inside.right.max(1), inside.bottom.max(1), true);
            if let Ok(extended) = self.engine.cast::<IMFMediaEngineEx>() {
                let _ = extended.UpdateVideoStream(None, None, None);
            }
        }
    }

    pub fn unfloat(&mut self) {
        if let Some(window) = self.window.take() {
            unsafe {
                let _ = SetParent(self.screen, Some(self.parent));
                let _ = DestroyWindow(window);
            }
        }
    }

    fn screen_area(area: Rect) -> Rect {
        Rect { y: area.y + TOP, height: (area.height - TOP - BOTTOM).max(1.0), ..area }
    }

    fn bar(area: Rect) -> Rect {
        Rect { x: area.x + 74.0, y: area.bottom() - 36.0, width: (area.width - 190.0).max(20.0), height: 8.0 }
    }

    pub fn hit(x: f32, y: f32, area: Rect) -> Option<Press> {
        if y < area.y + TOP && x > area.x + area.width - 60.0 {
            return Some(Press::Close);
        }
        if y < area.y + TOP && x > area.x + area.width - 110.0 {
            return Some(Press::Float);
        }
        let bar = Self::bar(area);
        // Easier to hit than the thin line itself.
        let reach = Rect { x: bar.x - 6.0, y: bar.y - 12.0, width: bar.width + 12.0, height: 32.0 };
        if reach.contains(x, y) {
            return Some(Press::Seek(((x - bar.x) / bar.width).clamp(0.0, 1.0)));
        }
        (y > area.bottom() - BOTTOM && x < area.x + 66.0).then_some(Press::Toggle)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        canvas.fill(area, 0x0B0F15)?;
        let light = canvas.brush(0xE8ECF2)?;
        let close = engine.label(icon::CLOSE, Style::Icon, 30.0)?;
        close.draw(&canvas.target, area.x + area.width - 38.0, area.y + 16.0, &light);
        let float = engine.label(icon::FLOAT, Style::Icon, 30.0)?;
        float.draw(&canvas.target, area.x + area.width - 88.0, area.y + 16.0, &light);
        let button = Rect { x: area.x + 16.0, y: area.bottom() - 52.0, width: 40.0, height: 40.0 };
        canvas.fill_rounded(button, 12.0, theme.accent)?;
        let symbol = engine.label(if self.is_paused() { icon::PLAY } else { icon::PAUSE }, Style::Icon, 30.0)?;
        let x = button.x + (button.width - symbol.width) / 2.0;
        symbol.draw(&canvas.target, x, button.y + 11.0, &canvas.brush(theme.on_accent)?);
        let (at, length) = self.progress();
        let bar = Self::bar(area);
        canvas.fill_rounded(bar, 4.0, 0x2A3646)?;
        let done = if length > 0.0 { (at / length).min(1.0) as f32 } else { 0.0 };
        canvas.fill_rounded(Rect { width: (bar.width * done).max(8.0), ..bar }, 4.0, theme.accent)?;
        let time = format!("{} / {}", clock::length(at as u32), clock::length(length.round() as u32));
        engine.label(&time, Style::Small, 100.0)?.draw(&canvas.target, bar.x + bar.width + 14.0, bar.y - 5.0, &light);
        Ok(())
    }
}

const FLOAT_MESSAGE: PCWSTR = w!("RustyWhatsMessage");

/// The small window only passes on what happens to it.
unsafe extern "system" fn float_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let event = match message {
            WM_CLOSE => Some(FLOAT_CLOSED),
            WM_LBUTTONDOWN => Some(FLOAT_PRESSED),
            WM_LBUTTONDBLCLK => Some(FLOAT_BACK),
            WM_SIZE => Some(FLOAT_SIZED),
            _ => None,
        };
        let Some(event) = event else { return DefWindowProcW(hwnd, message, wparam, lparam) };
        let parent = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
        if !parent.is_invalid() {
            let _ = PostMessageW(Some(parent), GetPropW(hwnd, FLOAT_MESSAGE).0 as usize as u32, WPARAM(event), LPARAM(0));
        }
        LRESULT(0)
    }
}

unsafe fn start(parent: HWND, screen: HWND, path: &Path, message: u32) -> Result<IMFMediaEngine> {
    unsafe {
        let notify: IMFMediaEngineNotify = Notify { window: parent.0 as isize, message }.into();
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attributes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, screen.0 as u64)?;
        attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let factory: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = factory.CreateInstance(0, &attributes)?;
        engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
        engine.Play()?;
        Ok(engine)
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            let _ = DestroyWindow(self.screen);
            if let Some(window) = self.window {
                let _ = DestroyWindow(window);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_can_be_dragged_to_both_ends() {
        let area = Rect { x: 335.0, y: 0.0, width: 700.0, height: 700.0 };
        let bar = VideoPlayer::bar(area);
        let at = |x: f32| VideoPlayer::hit(x, bar.y + 2.0, area);
        assert_eq!(at(bar.x), Some(Press::Seek(0.0)));
        assert_eq!(at(bar.x + bar.width), Some(Press::Seek(1.0)));
        assert_eq!(VideoPlayer::hit(area.x + 30.0, area.bottom() - 30.0, area), Some(Press::Toggle));
        assert_eq!(VideoPlayer::hit(area.x + area.width - 20.0, 20.0, area), Some(Press::Close));
        assert_eq!(VideoPlayer::hit(area.x + 300.0, 300.0, area), None);
    }
}

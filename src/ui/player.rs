//! Plays a video inside the window. Windows decodes and draws it into a child
//! window; the controls below are drawn by the app.

use std::path::Path;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, Interface, Result, implement, w};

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
}

pub struct VideoPlayer {
    engine: IMFMediaEngine,
    screen: HWND,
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
            Ok(Self { engine: result?, screen, _session: session })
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

//! The icon beside the clock, and the notices that come from it.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO, WM_APP};

use super::images::Pixels;
use crate::mark;

/// What the icon sends the window; the kind is in the low half of `lparam`.
pub const WM_TRAY: u32 = WM_APP + 4;
const ID: u32 = 1;

/// An icon that is freed when dropped.
pub struct Icon(pub HICON);

impl Icon {
    pub fn mark(side: u32, dot: bool) -> Option<Self> {
        Self::from_pixels(side, side, &mark::pixels(side, dot))
    }

    /// From premultiplied BGRA.
    fn from_pixels(width: u32, height: u32, data: &[u8]) -> Option<Self> {
        if data.len() != (width * height * 4) as usize {
            return None;
        }
        unsafe {
            let color = CreateBitmap(width as i32, height as i32, 1, 32, Some(data.as_ptr().cast()));
            let empty = vec![0u8; (width.div_ceil(16) * 2 * height) as usize];
            let mask = CreateBitmap(width as i32, height as i32, 1, 1, Some(empty.as_ptr().cast()));
            let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
            let icon = CreateIconIndirect(&info);
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            icon.ok().map(Self)
        }
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

pub struct Tray {
    hwnd: HWND,
    icons: [Icon; 2],
    /// The last notice's picture, which Windows may still be showing.
    face: Option<Icon>,
    unread: usize,
}

impl Tray {
    pub fn new(hwnd: HWND, side: u32) -> Option<Self> {
        let icons = [Icon::mark(side, false)?, Icon::mark(side, true)?];
        let tray = Self { hwnd, icons, face: None, unread: 0 };
        tray.add();
        Some(tray)
    }

    /// Also called when the taskbar has been restarted and lost the icon.
    pub fn add(&self) {
        unsafe {
            let data = self.data();
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icons[usize::from(self.unread > 0)].0,
            ..Default::default()
        };
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let tip = match self.unread {
            0 => "RustyWhats".to_owned(),
            1 => "RustyWhats: 1 unread chat".to_owned(),
            count => format!("RustyWhats: {count} unread chats"),
        };
        put(&mut data.szTip, &tip);
        data
    }

    pub fn set_unread(&mut self, unread: usize) {
        if std::mem::replace(&mut self.unread, unread) != unread {
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.data()) };
        }
    }

    pub fn notify(&mut self, title: &str, text: &str, face: Option<&Pixels>) {
        let mut data = self.data();
        data.uFlags |= NIF_INFO;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, text);
        let face = face.and_then(|face| Icon::from_pixels(face.width, face.height, &face.data));
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_RESPECT_QUIET_TIME;
        data.hBalloonIcon = face.as_ref().map_or(self.icons[0].0, |face| face.0);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        self.face = face;
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }
}

/// Copies text into one of Windows' fixed spaces, never splitting a symbol.
fn put(space: &mut [u16], text: &str) {
    let mut at = 0;
    for symbol in text.chars() {
        let mut units = [0; 2];
        let units = symbol.encode_utf16(&mut units);
        if at + units.len() >= space.len() {
            break;
        }
        space[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    space[at] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_between_symbols() {
        let mut space = [7u16; 6];
        put(&mut space, "ab😀😀");
        assert_eq!(space[..5], [97, 98, 0xD83D, 0xDE00, 0]);
        put(&mut space, "سلام عليكم");
        assert_eq!(space[5], 0);
    }

    #[test]
    fn the_mark_becomes_an_icon() {
        assert!(Icon::mark(32, true).is_some());
        assert!(Icon::from_pixels(4, 4, &[0; 3]).is_none());
    }
}

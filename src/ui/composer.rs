//! The message box: a RichEdit control that only ever holds plain text.
//!
//! RichEdit supplies Arabic shaping, caret movement and selection. Its own
//! automatic direction applies one choice to the whole box, so each line's
//! direction is set here instead, by the same rules used to show messages.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DeleteObject, FW_NORMAL,
    GetDC, HFONT, InvalidateRect, OUT_DEFAULT_PRECIS, ReleaseDC, ScreenToClient, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    TextOutW,
};
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::Controls::{EM_CHARFROMPOS, EM_GETLINECOUNT, EM_GETRECT, EM_GETSEL, EM_REPLACESEL};
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use crate::text::direction::{Direction, paragraphs};

/// Not real keys: Alt with an arrow, as told to the parent.
pub const CHAT_ABOVE: VIRTUAL_KEY = VIRTUAL_KEY(0x1026);
pub const CHAT_BELOW: VIRTUAL_KEY = VIRTUAL_KEY(0x1028);
/// The box was clicked with the right button.
pub const BOX_MENU: VIRTUAL_KEY = VIRTUAL_KEY(0x1029);

pub struct Composer {
    pub hwnd: HWND,
    font: HFONT,
    family: HSTRING,
    document: ITextDocument2,
    applied: RefCell<Vec<Direction>>,
    updating: Cell<bool>,
    /// Said in the box while it is empty. The window holds its address.
    cue: Box<Cue>,
    was_empty: Cell<bool>,
}

#[derive(Default)]
struct Cue {
    text: Vec<u16>,
    color: COLORREF,
    /// The box itself does not tell which font it was given.
    font: HFONT,
}

impl Composer {
    /// `font_size` is in device-independent pixels; `dpi` scales it.
    ///
    /// With `notify` set, Enter and the page keys post that message to the
    /// parent (key in `wparam`) and Shift+Enter starts a new line.
    pub fn new(parent: HWND, font_size: f32, dpi: u32, notify: Option<u32>) -> Result<Self> {
        unsafe {
            LoadLibraryW(w!("Msftedit.dll"))?;
            let style = WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                MSFTEDIT_CLASS,
                w!(""),
                style,
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                None,
                None,
            )?;
            let mut ole: Option<IRichEditOle> = None;
            SendMessageW(hwnd, EM_GETOLEINTERFACE, None, Some(LPARAM(&raw mut ole as isize)));
            let document = ole
                .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_NOINTERFACE))?
                .cast()?;
            // Otherwise punctuation follows the keyboard language, and a full
            // stop after an English word lands on the wrong side of it.
            let options = BIDIOPTIONS {
                cbSize: size_of::<BIDIOPTIONS>() as u32,
                wMask: BOM_UNICODEBIDI as u16,
                wEffects: BOE_UNICODEBIDI as u16,
            };
            SendMessageW(hwnd, EM_SETBIDIOPTIONS, None, Some(LPARAM(&raw const options as isize)));
            SendMessageW(hwnd, EM_SETEVENTMASK, None, Some(LPARAM(ENM_CHANGE as isize)));
            SetWindowSubclass(hwnd, Some(filter_input), 1, notify.unwrap_or(0) as usize).ok()?;
            let mut composer = Self {
                hwnd,
                font: HFONT::default(),
                family: HSTRING::from("Segoe UI"),
                document,
                applied: RefCell::default(),
                updating: Cell::new(false),
                cue: Box::default(),
                was_empty: Cell::new(true),
            };
            composer.set_font(font_size, dpi);
            Ok(composer)
        }
    }

    /// The text as typed, with "\n" between lines.
    pub fn text(&self) -> Result<String> {
        let raw = unsafe { self.document.Range2(0, tomForward.0)?.GetText()? };
        let text = String::from_utf16_lossy(&raw).replace(['\r', '\u{B}'], "\n");
        // RichEdit always ends with a paragraph mark the user did not type.
        Ok(text.strip_suffix('\n').map(str::to_owned).unwrap_or(text))
    }

    /// Call when the parent receives `EN_CHANGE`.
    pub fn text_changed(&self) -> Result<()> {
        let is_empty = unsafe { GetWindowTextLengthW(self.hwnd) } == 0;
        if self.was_empty.replace(is_empty) != is_empty {
            // The cue comes or goes.
            let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
        }
        // Setting a direction raises EN_CHANGE again.
        if self.updating.replace(true) {
            return Ok(());
        }
        let result = self.update_directions();
        self.updating.set(false);
        result
    }

    fn update_directions(&self) -> Result<()> {
        let text = self.text()?;
        let lines = paragraphs(&text);
        let directions: Vec<_> = lines.iter().map(|line| line.direction).collect();
        if *self.applied.borrow() == directions {
            return Ok(());
        }
        unsafe {
            // Direction follows the text, so it must not become an undo step.
            self.document.Undo(tomSuspend.0)?;
            let mut start = 0;
            let mut result = Ok(());
            for line in &lines {
                let units = text[line.range.clone()].encode_utf16().count() as i32;
                result = result.and(self.set_direction(start, line.direction));
                start += units + 1;
            }
            self.document.Undo(tomResume.0)?;
            result?;
        }
        self.applied.replace(directions);
        Ok(())
    }

    fn set_direction(&self, at: i32, direction: Direction) -> Result<()> {
        let effect = if direction == Direction::Rtl { tomParaEffectRTL.0 } else { 0 };
        unsafe {
            let format = self.document.Range2(at, at)?.GetPara2()?;
            format.SetEffects(effect, tomParaEffectRTL.0)
        }
    }

    /// Types `text` at the caret, replacing any selection.
    pub fn insert(&self, text: &str) {
        let text = windows::core::HSTRING::from(text);
        unsafe {
            SendMessageW(
                self.hwnd,
                windows::Win32::UI::Controls::EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
    }

    /// Whether what is written takes a single line.
    pub fn is_one_line(&self) -> bool {
        unsafe { SendMessageW(self.hwnd, EM_GETLINECOUNT, None, None).0 <= 1 }
    }

    /// Draws a wave under these ranges, in UTF-16 units, and nowhere else.
    pub fn underline(&self, ranges: &[(i32, i32)]) -> Result<()> {
        if self.updating.replace(true) {
            return Ok(());
        }
        let line = |start: i32, end: i32, kind: i32| unsafe {
            self.document.Range2(start, end)?.GetFont2()?.SetUnderline(kind)
        };
        let result = unsafe {
            // Like colour, it is not something the user typed.
            self.document.Undo(tomSuspend.0).and_then(|_| {
                let result = line(0, tomForward.0, tomNone.0)
                    .and_then(|()| ranges.iter().try_for_each(|(start, end)| line(*start, *end, tomWave.0)));
                self.document.Undo(tomResume.0)?;
                result
            })
        };
        self.updating.set(false);
        result
    }

    /// The word at the mouse, with its place in the text.
    pub fn word_at_mouse(&self) -> Option<(String, i32, i32)> {
        unsafe {
            let mut at = POINT::default();
            GetCursorPos(&mut at).ok()?;
            let _ = ScreenToClient(self.hwnd, &mut at);
            let point = POINTL { x: at.x, y: at.y };
            let near = SendMessageW(self.hwnd, EM_CHARFROMPOS, None, Some(LPARAM(&raw const point as isize))).0 as i32;
            let units: Vec<u16> = self.text().ok()?.encode_utf16().collect();
            let is_letter = |at: i32| {
                let unit = usize::try_from(at).ok().and_then(|at| units.get(at));
                unit.and_then(|unit| char::from_u32(u32::from(*unit))).is_some_and(|c| c.is_alphabetic() || c == '\'' || ('\u{064B}'..='\u{0652}').contains(&c))
            };
            let (mut from, mut to) = (near, near);
            while is_letter(from - 1) {
                from -= 1;
            }
            while is_letter(to) {
                to += 1;
            }
            (to > from).then(|| (String::from_utf16_lossy(&units[from as usize..to as usize]), from, to))
        }
    }

    pub fn replace(&self, from: i32, to: i32, text: &str) {
        let mut range = CHARRANGE { cpMin: from, cpMax: to };
        unsafe { SendMessageW(self.hwnd, EM_EXSETSEL, None, Some(LPARAM(&raw mut range as isize))) };
        self.insert(text);
    }

    /// Cuts, copies or pastes, as the keys do.
    pub fn edit(&self, message: u32) {
        unsafe { SendMessageW(self.hwnd, message, None, None) };
    }

    /// The text before the caret.
    pub fn before_caret(&self) -> Result<String> {
        let raw = unsafe { self.document.Range2(0, self.caret())?.GetText()? };
        Ok(String::from_utf16_lossy(&raw).replace(['\r', '\u{B}'], "\n"))
    }

    fn caret(&self) -> i32 {
        let mut range = CHARRANGE::default();
        unsafe { SendMessageW(self.hwnd, EM_EXGETSEL, None, Some(LPARAM(&raw mut range as isize))) };
        range.cpMax
    }

    /// Replaces the last `units` UTF-16 units before the caret.
    pub fn replace_before(&self, units: i32, text: &str) {
        let caret = self.caret();
        let mut range = CHARRANGE { cpMin: (caret - units).max(0), cpMax: caret };
        unsafe { SendMessageW(self.hwnd, EM_EXSETSEL, None, Some(LPARAM(&raw mut range as isize))) };
        self.insert(text);
    }

    /// While a list is open, the arrows, Enter and Tab go to the parent.
    pub fn set_list_open(&self, open: bool) {
        unsafe {
            if open {
                let _ = SetPropW(self.hwnd, LIST_OPEN, Some(HANDLE(std::ptr::dangling_mut())));
            } else {
                let _ = RemovePropW(self.hwnd, LIST_OPEN);
            }
        }
    }

    /// Colours these ranges, in UTF-16 units, and everything else plainly.
    pub fn mark(&self, ranges: &[(i32, i32)], marked: u32, plain: u32) -> Result<()> {
        if self.updating.replace(true) {
            return Ok(());
        }
        let swap = |rgb: u32| ((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16 & 0xFF) as i32;
        let paint = |start: i32, end: i32, rgb: u32| unsafe {
            self.document.Range2(start, end)?.GetFont2()?.SetForeColor(swap(rgb))
        };
        let result = unsafe {
            // Colour is not something the user typed, so it is no undo step.
            self.document.Undo(tomSuspend.0).and_then(|_| {
                let result = paint(0, tomForward.0, plain)
                    .and_then(|()| ranges.iter().try_for_each(|(start, end)| paint(*start, *end, marked)));
                self.document.Undo(tomResume.0)?;
                result
            })
        };
        self.updating.set(false);
        result
    }

    pub fn clear(&self) -> Result<()> {
        unsafe { SetWindowTextW(self.hwnd, w!(""))? };
        self.text_changed()
    }

    /// What the empty box says, and in which colour.
    pub fn set_cue(&mut self, text: &str, rgb: u32) {
        let color = COLORREF((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16 & 0xFF);
        *self.cue = Cue { text: text.encode_utf16().collect(), color, font: self.font };
        unsafe {
            let _ = SetPropW(self.hwnd, CUE, Some(HANDLE((&raw const *self.cue).cast_mut().cast())));
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    pub fn set_colors(&self, text: u32, background: u32) {
        // COLORREF stores blue in the high byte.
        let swap = |rgb: u32| COLORREF((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16 & 0xFF);
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_COLOR,
            crTextColor: swap(text),
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.hwnd,
                EM_SETBKGNDCOLOR,
                None,
                Some(LPARAM(swap(background).0 as isize)),
            );
            SendMessageW(
                self.hwnd,
                EM_SETCHARFORMAT,
                Some(WPARAM(SCF_ALL as usize)),
                Some(LPARAM(&raw mut format as isize)),
            );
        }
    }

    /// Direction currently shown for the line containing UTF-16 offset `at`.
    pub fn shown_direction(&self, at: i32) -> Result<Direction> {
        let (mut effects, mut mask) = (0, 0);
        unsafe {
            let format = self.document.Range2(at, at)?.GetPara2()?;
            format.GetEffects(&mut effects, &mut mask)?;
        }
        Ok(if effects & tomParaEffectRTL.0 != 0 { Direction::Rtl } else { Direction::Ltr })
    }

    /// The font used from the next [`set_font`](Self::set_font) on.
    pub fn set_family(&mut self, family: &str) {
        self.family = HSTRING::from(family);
    }

    pub fn set_font(&mut self, font_size: f32, dpi: u32) {
        let height = -(font_size * dpi as f32 / 96.0).round() as i32;
        unsafe {
            let font = CreateFontW(
                height,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                &self.family,
            );
            SendMessageW(
                self.hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            self.cue.font = font;
            let previous = std::mem::replace(&mut self.font, font);
            if !previous.is_invalid() {
                let _ = DeleteObject(previous.into());
            }
        }
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        unsafe {
            let _ = RemovePropW(self.hwnd, CUE);
            let _ = DeleteObject(self.font.into());
        }
    }
}

/// Marks the box while a list above it takes the arrow keys.
const CUE: PCWSTR = w!("RustyWhatsCue");
const LIST_OPEN: PCWSTR = w!("RustyWhatsListOpen");

/// Keys that, with Ctrl, make everything larger or smaller.
pub fn is_size_key(key: VIRTUAL_KEY) -> bool {
    matches!(key, VK_OEM_PLUS | VK_OEM_MINUS | VK_ADD | VK_SUBTRACT | VK_0 | VK_NUMPAD0)
}

/// Keeps the box plain: pastes lose their formatting, and the shortcuts for
/// bold, alignment and so on do nothing.
unsafe extern "system" fn filter_input(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    notify: usize,
) -> LRESULT {
    unsafe {
        let down = |key: VIRTUAL_KEY| GetKeyState(key.0 as i32) < 0;
        match message {
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                let ctrl = down(VK_CONTROL) && !down(VK_MENU);
                let sends = matches!(key, VK_PRIOR | VK_NEXT | VK_ESCAPE)
                    || (key == VK_RETURN && !down(VK_SHIFT));
                let listed = matches!(key, VK_UP | VK_DOWN | VK_TAB | VK_RETURN) && !GetPropW(hwnd, LIST_OPEN).is_invalid();
                if notify != 0 && (sends || listed) {
                    if let Ok(parent) = GetParent(hwnd) {
                        let _ = PostMessageW(Some(parent), notify as u32, wparam, LPARAM(hwnd.0 as isize));
                    }
                    return LRESULT(0);
                }
                // With nothing marked in the box, copying is about the chat.
                let copies = ctrl && key == VK_C && {
                    let (mut from, mut to) = (0u32, 0u32);
                    SendMessageW(hwnd, EM_GETSEL, Some(WPARAM(&raw mut from as usize)), Some(LPARAM(&raw mut to as isize)));
                    from == to
                };
                if ctrl && notify != 0 && is_size_key(key) {
                    if let Ok(parent) = GetParent(hwnd) {
                        let _ = PostMessageW(Some(parent), notify as u32, wparam, LPARAM(hwnd.0 as isize));
                    }
                    return LRESULT(0);
                }
                if ctrl && matches!(key, VK_B | VK_I) {
                    wrap_marked(hwnd, if key == VK_B { "*" } else { "_" });
                    return LRESULT(0);
                }
                // Up in an empty box is for changing the last message.
                let looks_back = key == VK_UP && GetWindowTextLengthW(hwnd) == 0;
                if notify != 0 && (copies || looks_back || (ctrl && key == VK_F)) {
                    if let Ok(parent) = GetParent(hwnd) {
                        let _ = PostMessageW(Some(parent), notify as u32, wparam, LPARAM(hwnd.0 as isize));
                    }
                    return LRESULT(0);
                }
                if (ctrl && key == VK_V) || (down(VK_SHIFT) && key == VK_INSERT) {
                    // A copied picture is for the parent, not for a text box.
                    if notify != 0 && has_only_picture() {
                        if let Ok(parent) = GetParent(hwnd) {
                            let key = WPARAM(VK_V.0 as usize);
                            let _ = PostMessageW(Some(parent), notify as u32, key, LPARAM(hwnd.0 as isize));
                        }
                        return LRESULT(0);
                    }
                    paste_plain(hwnd);
                    return LRESULT(0);
                }
                let printable = (VK_0.0..=VK_Z.0).contains(&key.0) || key.0 >= VK_OEM_1.0;
                if ctrl && printable && !matches!(key, VK_A | VK_C | VK_X | VK_Y | VK_Z) {
                    return LRESULT(0);
                }
            }
            // Alt with an arrow goes to the next chat, whatever is written.
            WM_SYSKEYDOWN if matches!(VIRTUAL_KEY(wparam.0 as u16), VK_UP | VK_DOWN) && notify != 0 => {
                let key = if wparam.0 as u16 == VK_UP.0 { CHAT_ABOVE } else { CHAT_BELOW };
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), notify as u32, WPARAM(key.0 as usize), LPARAM(hwnd.0 as isize));
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP if notify != 0 => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), notify as u32, WPARAM(BOX_MENU.0 as usize), LPARAM(hwnd.0 as isize));
                }
                return LRESULT(0);
            }
            WM_PASTE => {
                paste_plain(hwnd);
                return LRESULT(0);
            }
            WM_PAINT if GetWindowTextLengthW(hwnd) == 0 => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                paint_cue(hwnd);
                return result;
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(filter_input), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

/// Writes the cue where the first letter will be.
unsafe fn paint_cue(hwnd: HWND) {
    unsafe {
        // Set and removed by the box that owns it, on this thread.
        let Some(cue) = (GetPropW(hwnd, CUE).0 as *const Cue).as_ref() else { return };
        let mut room = RECT::default();
        SendMessageW(hwnd, EM_GETRECT, None, Some(LPARAM(&raw mut room as isize)));
        // The caret is drawn by turning colours round, so it must be away.
        let _ = HideCaret(Some(hwnd));
        let context = GetDC(Some(hwnd));
        let before = SelectObject(context, cue.font.into());
        SetBkMode(context, TRANSPARENT);
        SetTextColor(context, cue.color);
        let _ = TextOutW(context, room.left, room.top, &cue.text);
        SelectObject(context, before);
        ReleaseDC(Some(hwnd), context);
        let _ = ShowCaret(Some(hwnd));
    }
}

/// Puts a sign on both sides of the marked words.
fn wrap_marked(hwnd: HWND, sign: &str) {
    unsafe {
        let (mut from, mut to) = (0u32, 0u32);
        SendMessageW(hwnd, EM_GETSEL, Some(WPARAM(&raw mut from as usize)), Some(LPARAM(&raw mut to as isize)));
        if to <= from {
            return;
        }
        let mut units = vec![0u16; (to - from) as usize + 1];
        let length = SendMessageW(hwnd, EM_GETSELTEXT, None, Some(LPARAM(units.as_mut_ptr() as isize))).0 as usize;
        let marked = String::from_utf16_lossy(&units[..length.min(units.len() - 1)]);
        // Signs only count when they touch the words.
        let words = marked.trim();
        if words.is_empty() || words.contains(['\r', '\n']) {
            return;
        }
        let at = marked.find(words).unwrap_or(0);
        let (before, after) = (&marked[..at], &marked[at + words.len()..]);
        let text = windows::core::HSTRING::from(format!("{before}{sign}{words}{sign}{after}"));
        SendMessageW(hwnd, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(text.as_ptr() as isize)));
    }
}

fn has_only_picture() -> bool {
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT.0.into()).is_err()
            && IsClipboardFormatAvailable(CF_DIB.0.into()).is_ok()
    }
}

fn paste_plain(hwnd: HWND) {
    unsafe {
        SendMessageW(hwnd, EM_PASTESPECIAL, Some(WPARAM(CF_UNICODETEXT.0 as usize)), None);
    }
}

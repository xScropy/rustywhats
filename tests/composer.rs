//! Drives a real, hidden RichEdit control.

use rustywhats::text::direction::Direction::{Ltr, Rtl};
use rustywhats::ui::composer::Composer;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_REPLACESEL;
use windows::Win32::UI::Controls::RichEdit::{EM_EXGETSEL, CHARRANGE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

fn composer() -> Composer {
    unsafe {
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 400, 200, None, None, None, None,
        )
        .unwrap();
        Composer::new(parent, 16.0, 96, None).unwrap()
    }
}

fn insert(hwnd: HWND, text: &str) {
    let text = HSTRING::from(text);
    unsafe {
        SendMessageW(hwnd, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(text.as_ptr() as isize)));
    }
}

fn caret(hwnd: HWND) -> i32 {
    let mut range = CHARRANGE::default();
    unsafe { SendMessageW(hwnd, EM_EXGETSEL, None, Some(LPARAM(&raw mut range as isize))) };
    range.cpMax
}

#[test]
fn each_line_follows_its_own_language() {
    let composer = composer();
    insert(composer.hwnd, "تمام على email\nHello كتاب ok\nنعم");
    composer.text_changed().unwrap();
    let text = composer.text().unwrap();
    assert_eq!(text, "تمام على email\nHello كتاب ok\nنعم");
    let start = |needle: &str| text[..text.find(needle).unwrap()].encode_utf16().count() as i32;
    assert_eq!(composer.shown_direction(0), Ok(Rtl));
    assert_eq!(composer.shown_direction(start("Hello")), Ok(Ltr));
    assert_eq!(composer.shown_direction(start("نعم")), Ok(Rtl));
}

#[test]
fn direction_changes_leave_caret_and_undo_alone() {
    let composer = composer();
    insert(composer.hwnd, "مرحبا");
    let before = caret(composer.hwnd);
    composer.text_changed().unwrap();
    assert_eq!(caret(composer.hwnd), before);
    unsafe { SendMessageW(composer.hwnd, WM_UNDO, None, None) };
    assert_eq!(composer.text().unwrap(), "");
}

/// Types one key at a time, as a person would; pasting takes another path.
fn type_text(composer: &Composer, text: &str) {
    for unit in text.encode_utf16() {
        unsafe { SendMessageW(composer.hwnd, WM_CHAR, Some(WPARAM(unit as usize)), Some(LPARAM(1))) };
        composer.text_changed().unwrap();
    }
}

fn left_of(hwnd: HWND, at: usize) -> i32 {
    let mut point = windows::Win32::Foundation::POINT::default();
    unsafe {
        SendMessageW(
            hwnd,
            windows::Win32::UI::Controls::EM_POSFROMCHAR,
            Some(WPARAM(&raw mut point as usize)),
            Some(LPARAM(at as isize)),
        );
    }
    point.x
}

#[test]
fn typed_full_stop_ends_the_arabic_line_on_the_left() {
    let composer = composer();
    unsafe { MoveWindow(composer.hwnd, 0, 0, 400, 100, false).unwrap() };
    let text = "ارسل على email.";
    type_text(&composer, text);
    let at = |needle: &str| text[..text.find(needle).unwrap()].encode_utf16().count();
    let stop = left_of(composer.hwnd, at("."));
    let email = left_of(composer.hwnd, at("email"));
    let arabic = left_of(composer.hwnd, at("على"));
    assert!(stop <= email && email < arabic, "stop {stop}, email {email}, arabic {arabic}");
}

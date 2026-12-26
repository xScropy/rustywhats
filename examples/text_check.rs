//! Shows made-up Arabic, English and mixed messages plus the message box, to
//! check reading order by eye.
//!
//!     cargo run --no-default-features --example text_check

use rustywhats::text::direction::isolate;
use rustywhats::ui::composer::Composer;
use rustywhats::ui::text::{MessageText, TextEngine};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, Result, w};

const FONT: f32 = 16.0;
const COMPOSER_HEIGHT: f32 = 84.0;
const MAX_BUBBLE: f32 = 400.0;

struct State {
    factory: ID2D1Factory,
    engine: TextEngine,
    composer: Composer,
    target: Option<ID2D1HwndRenderTarget>,
    messages: Vec<(bool, MessageText)>,
}

fn samples() -> Vec<(bool, String)> {
    [
        (false, "صباح الخير، كيف حالك اليوم؟".into()),
        (true, "Good morning! All fine here.".into()),
        (false, "عندنا meeting مع فريق design الساعة 3:30 مساءً".into()),
        (true, "تمام، ارسل لي الـ PDF على email.".into()),
        (false, "https://example.com/report شوف هذا الرابط قبل الاجتماع".into()),
        (true, "The Arabic word for book is كتاب, right?".into()),
        (false, "اشتريت iPhone جديد (256 GB) بسعر 3,500 ريال 😂👍".into()),
        (true, "الموعد:\nMonday, 5 pm\nلا تتأخر!".into()),
        (false, format!("{} انضم للمجموعة، رقمه +966 50 000 0000", isolate("@Sara Ahmed (Work)"))),
        (true, "مُحَمَّدٌ قال: \"see you later\" ثم خرج".into()),
        (false, "شغّل الأمر cargo build --release وبعدها افتح الملف main.rs وقل لي النتيجة".into()),
    ]
    .into()
}

fn color(rgb: u32) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r: channel(16), g: channel(8), b: channel(0), a: 1.0 }
}

impl State {
    fn paint(&mut self, hwnd: HWND) -> Result<()> {
        unsafe {
            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client)?;
            let dpi = GetDpiForWindow(hwnd) as f32;
            let target = match &self.target {
                Some(target) => target.clone(),
                None => {
                    let target = self.factory.CreateHwndRenderTarget(
                        &D2D1_RENDER_TARGET_PROPERTIES {
                            r#type: if std::env::var_os("RUSTYWHATS_SOFTWARE").is_some() {
                                D2D1_RENDER_TARGET_TYPE_SOFTWARE
                            } else {
                                D2D1_RENDER_TARGET_TYPE_DEFAULT
                            },
                            dpiX: dpi,
                            dpiY: dpi,
                            ..Default::default()
                        },
                        &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                            hwnd,
                            pixelSize: D2D_SIZE_U {
                                width: client.right as u32,
                                height: client.bottom as u32,
                            },
                            ..Default::default()
                        },
                    )?;
                    self.target.insert(target).clone()
                }
            };
            let width = client.right as f32 * 96.0 / dpi;
            let render: ID2D1RenderTarget = target.cast()?;
            let ink = render.CreateSolidColorBrush(&color(0x1E2A3A), None)?;
            let mine = render.CreateSolidColorBrush(&color(0xF6DDB0), None)?;
            let theirs = render.CreateSolidColorBrush(&color(0xFFFFFF), None)?;
            render.BeginDraw();
            render.Clear(Some(&color(0xE9EDF2)));
            let mut y = 12.0;
            for (outgoing, message) in &self.messages {
                let bubble = message.width + 24.0;
                let x = if *outgoing { width - bubble - 16.0 } else { 16.0 };
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + bubble,
                        bottom: y + message.height + 14.0,
                    },
                    radiusX: 6.0,
                    radiusY: 6.0,
                };
                render.FillRoundedRectangle(&rect, if *outgoing { &mine } else { &theirs });
                message.draw(&render, x + 12.0, y + 7.0, &ink.cast()?);
                y += message.height + 22.0;
            }
            if render.EndDraw(None, None).is_err() {
                self.target = None; // Device lost: rebuild on the next paint.
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        Ok(())
    }

    fn resize(&mut self, hwnd: HWND) {
        self.target = None;
        unsafe {
            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_err() {
                return;
            }
            let height = (COMPOSER_HEIGHT * GetDpiForWindow(hwnd) as f32 / 96.0) as i32;
            let _ = MoveWindow(
                self.composer.hwnd,
                0,
                client.bottom - height,
                client.right,
                height,
                true,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        match message {
            WM_PAINT if !state.is_null() => {
                let mut paint = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut paint);
                if let Err(error) = (*state).paint(hwnd) {
                    eprintln!("paint failed: {error}");
                }
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_SIZE if !state.is_null() => {
                (*state).resize(hwnd);
                LRESULT(0)
            }
            WM_COMMAND if !state.is_null() && (wparam.0 >> 16) as u32 == EN_CHANGE => {
                if let Err(error) = (*state).composer.text_changed() {
                    eprintln!("direction update failed: {error}");
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

fn main() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("RustyWhatsTextCheck"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("RustyWhats text check"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd);
        let engine = TextEngine::new(FONT)?;
        let messages = samples()
            .into_iter()
            .map(|(outgoing, text)| Ok((outgoing, engine.layout(&text, MAX_BUBBLE)?)))
            .collect::<Result<_>>()?;
        let state = Box::new(State {
            factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            engine,
            composer: Composer::new(hwnd, FONT, dpi, None)?,
            target: None,
            messages,
        });
        let _ = &state.engine;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let scale = |v: i32| v * dpi as i32 / 96;
        SetWindowPos(hwnd, None, 0, 0, scale(640), scale(790), SWP_NOMOVE | SWP_NOZORDER)?;
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

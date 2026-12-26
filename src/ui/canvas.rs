//! The drawing surface: a picture in memory that Direct2D draws into, copied
//! to the window afterwards.
//!
//! Drawing straight to the window goes through a DirectX surface, and Windows
//! was seen to leave that one blank without reporting anything. A plain copy
//! always arrives, and costs no more.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, SetDIBitsToDevice,
};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use super::images::Pixels;
use super::theme::color;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// The largest place inside this one with the shape of a picture.
    pub fn fit(&self, width: u32, height: u32) -> Rect {
        let scale = (self.width / width.max(1) as f32).min(self.height / height.max(1) as f32);
        let (width, height) = (width as f32 * scale, height as f32 * scale);
        Rect { x: self.x + (self.width - width) / 2.0, y: self.y + (self.height - height) / 2.0, width, height }
    }

    fn raw(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.width, bottom: self.bottom() }
    }
}

/// Bytes of picture copies kept ready to draw.
const MOST_COPIES: usize = 32 * 1024 * 1024;

pub struct Canvas {
    picture: IWICBitmap,
    pub width: u32,
    pub height: u32,
    pub target: ID2D1RenderTarget,
    brushes: RefCell<HashMap<u32, ID2D1Brush>>,
    /// Pictures copied to this surface, by their id.
    pictures: RefCell<HashMap<u64, (ID2D1Bitmap, usize)>>,
    pixels: f32,
}

impl Canvas {
    /// A surface of this many pixels.
    pub fn new(factory: &ID2D1Factory, width: u32, height: u32, dpi: f32) -> Result<Self> {
        let (width, height) = (width.max(1), height.max(1));
        unsafe {
            let images: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let picture = images.CreateBitmap(width, height, &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?;
            let target = factory.CreateWicBitmapRenderTarget(
                &picture,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    // The GPU driver alone costs some 50 MB of memory. A chat
                    // window is flat colour and text, which the CPU draws well.
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                },
            )?;
            // The picture has no transparency, so letters can use the finer
            // smoothing for flat screens.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            Ok(Self {
                picture,
                width,
                height,
                target,
                brushes: RefCell::default(),
                pictures: RefCell::default(),
                pixels: dpi / 96.0,
            })
        }
    }

    /// Copies what was drawn to a window or picture. Call after `EndDraw`.
    pub fn copy_to(&self, context: HDC) -> Result<()> {
        self.with_pixels(|pixels, stride| {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: (stride / 4) as i32,
                    // Negative: the first row is the top one.
                    biHeight: -(self.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let (width, height) = (self.width, self.height);
            let place = pixels.as_ptr().cast();
            let rows = unsafe {
                SetDIBitsToDevice(context, 0, 0, width, height, 0, 0, 0, height, place, &info, DIB_RGB_COLORS)
            };
            if rows == 0 { Err(windows::core::Error::from_thread()) } else { Ok(()) }
        })
    }

    /// Lends the drawn pixels, four bytes each, with the bytes per row.
    pub fn with_pixels<T>(&self, use_pixels: impl FnOnce(&[u8], u32) -> Result<T>) -> Result<T> {
        unsafe {
            let area = WICRect { X: 0, Y: 0, Width: self.width as i32, Height: self.height as i32 };
            let lock = self.picture.Lock(&area, WICBitmapLockRead.0 as u32)?;
            let stride = lock.GetStride()?;
            let (mut size, mut place) = (0, std::ptr::null_mut());
            lock.GetDataPointer(&mut size, &mut place)?;
            use_pixels(std::slice::from_raw_parts(place, size as usize), stride)
        }
    }

    pub fn brush(&self, rgb: u32) -> Result<ID2D1Brush> {
        if let Some(brush) = self.brushes.borrow().get(&rgb) {
            return Ok(brush.clone());
        }
        let brush: ID2D1Brush =
            unsafe { self.target.CreateSolidColorBrush(&color(rgb), None)?.cast()? };
        self.brushes.borrow_mut().insert(rgb, brush.clone());
        Ok(brush)
    }

    pub fn fill(&self, rect: Rect, rgb: u32) -> Result<()> {
        unsafe { self.target.FillRectangle(&rect.raw(), &self.brush(rgb)?) };
        Ok(())
    }

    /// Covers a place without hiding all of what is there.
    pub fn fill_see_through(&self, rect: Rect, rgb: u32, opacity: f32) -> Result<()> {
        unsafe {
            let brush = self.target.CreateSolidColorBrush(&color(rgb), None)?;
            brush.SetOpacity(opacity);
            self.target.FillRectangle(&rect.raw(), &brush);
        }
        Ok(())
    }

    /// A line through all points, round at its ends and turns.
    pub fn line(&self, points: &[(f32, f32)], width: f32, rgb: u32) -> Result<()> {
        let brush = self.brush(rgb)?;
        let at = |point: &(f32, f32)| Vector2 { x: point.0, y: point.1 };
        unsafe {
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                ..Default::default()
            };
            let style = self.target.GetFactory()?.CreateStrokeStyle(&round, None)?;
            for pair in points.windows(2) {
                self.target.DrawLine(at(&pair[0]), at(&pair[1]), &brush, width, &style);
            }
            if let [only] = points {
                self.target.DrawLine(at(only), at(only), &brush, width, &style);
            }
        }
        Ok(())
    }

    pub fn fill_rounded(&self, rect: Rect, radius: f32, rgb: u32) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT { rect: rect.raw(), radiusX: radius, radiusY: radius };
        unsafe { self.target.FillRoundedRectangle(&shape, &self.brush(rgb)?) };
        Ok(())
    }

    /// Fills a rounded shape with a picture, cropping what does not fit.
    pub fn picture(&self, place: Rect, radius: f32, pixels: &Pixels) -> Result<()> {
        let mut pictures = self.pictures.borrow_mut();
        let held: usize = pictures.values().map(|(_, bytes)| bytes).sum();
        if pictures.len() > 200 || held > MOST_COPIES {
            // Copies are cheap to make again from the decoded pictures.
            pictures.clear();
        }
        let bitmap = match pictures.get(&pixels.id) {
            Some((bitmap, _)) => bitmap.clone(),
            None => {
                let bitmap = unsafe {
                    self.target.CreateBitmap(
                        D2D_SIZE_U { width: pixels.width, height: pixels.height },
                        Some(pixels.data.as_ptr().cast()),
                        pixels.width * 4,
                        &D2D1_BITMAP_PROPERTIES {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                        },
                    )?
                };
                pictures.insert(pixels.id, (bitmap.clone(), pixels.data.len()));
                bitmap
            }
        };
        let (width, height) = (pixels.width as f32, pixels.height as f32);
        let scale = (place.width / width).max(place.height / height);
        let shift = |start: f32, room: f32, side: f32| start + (room - side * scale) / 2.0;
        let transform = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: shift(place.x, place.width, width),
            m32: shift(place.y, place.height, height),
        };
        let shape = D2D1_ROUNDED_RECT { rect: place.raw(), radiusX: radius, radiusY: radius };
        unsafe {
            let brush = self.target.CreateBitmapBrush(&bitmap, None, None)?;
            brush.SetTransform(&transform);
            self.target.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }

    /// Moves a place to where screen pixels begin, so copies stay sharp.
    pub fn on_pixel(&self, position: f32) -> f32 {
        (position * self.pixels).round() / self.pixels
    }

    /// Rounds a length down to a whole number of screen pixels.
    pub fn whole_pixels(&self, length: f32) -> f32 {
        (length * self.pixels).floor() / self.pixels
    }

    /// Runs `draw` without smoothing edges.
    pub fn sharp(&self, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            let result = draw();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            result
        }
    }

    /// Runs `draw` with everything outside `rect` protected.
    pub fn clipped(&self, rect: Rect, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target.PushAxisAlignedClip(&rect.raw(), D2D1_ANTIALIAS_MODE_ALIASED);
            let result = draw();
            self.target.PopAxisAlignedClip();
            result
        }
    }
}

/// The size of a window's inside, in pixels.
pub fn client_size(hwnd: HWND) -> Result<(u32, u32)> {
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client)? };
    Ok((client.right.max(1) as u32, client.bottom.max(1) as u32))
}

/// A surface that belongs to no window.
#[cfg(test)]
pub fn tests_surface(width: u32, height: u32, dpi: f32) -> Canvas {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
        Canvas::new(&factory, width, height, dpi).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::*;

    #[test]
    fn a_partial_paint_keeps_the_rest_and_the_copy_matches() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap() };
        let canvas = Canvas::new(&factory, 40, 20, 96.0).unwrap();
        let draw = |place: Rect, rgb: u32| unsafe {
            canvas.target.BeginDraw();
            canvas.fill(place, rgb).unwrap();
            canvas.target.EndDraw(None, None).unwrap();
        };
        draw(Rect { x: 0.0, y: 0.0, width: 40.0, height: 20.0 }, 0x112233);
        draw(Rect { x: 20.0, y: 0.0, width: 20.0, height: 20.0 }, 0xAABBCC);
        let pixel = |x: usize| {
            canvas
                .with_pixels(|pixels, stride| {
                    let at = 10 * stride as usize + x * 4;
                    Ok([pixels[at + 2], pixels[at + 1], pixels[at]])
                })
                .unwrap()
        };
        assert_eq!((pixel(5), pixel(30)), ([0x11, 0x22, 0x33], [0xAA, 0xBB, 0xCC]));
    }
}

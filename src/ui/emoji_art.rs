//! Emoji drawn ahead of time. Windows needs up to 50 milliseconds for the
//! first drawing of each, far too long while a panel full of them opens, so
//! they are drawn once on other threads and kept in a file.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::images::Pixels;
use super::text::{Style, TextEngine};
use super::theme::Theme;

/// Side of the square each is drawn in.
pub const SIDE: f32 = 38.0;
const THREADS: usize = 3;
const MARK: &[u8; 8] = b"MIRSALE2";

pub type Drawn = Vec<(String, Vec<u8>)>;

/// The drawings that are ready.
#[derive(Default)]
pub struct EmojiArt(HashMap<String, Pixels>);

impl EmojiArt {
    pub fn add(&mut self, drawn: Drawn, mut new_id: impl FnMut() -> u64) {
        for (emoji, data) in drawn {
            let side = ((data.len() / 4) as f64).sqrt() as u32;
            self.0.insert(emoji, Pixels { id: new_id(), width: side, height: side, data });
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn has(&self, emoji: &str) -> bool {
        self.0.contains_key(emoji)
    }

    /// Draws one in the middle of `cell`.
    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, emoji: &str, cell: Rect) -> Result<()> {
        let x = canvas.on_pixel(cell.x + (cell.width - SIDE) / 2.0);
        let y = canvas.on_pixel(cell.y + (cell.height - SIDE) / 2.0);
        match self.0.get(emoji) {
            Some(pixels) => canvas.picture(Rect { x, y, width: SIDE, height: SIDE }, 0.0, pixels),
            // One the panel does not know, like some of your own favourites.
            None => {
                let label = engine.label(emoji, Style::Emoji, cell.width + 10.0)?;
                label.draw(&canvas.target, cell.x + (cell.width - label.width) / 2.0, y + 1.0, &canvas.brush(theme.ink)?);
                Ok(())
            }
        }
    }
}

fn side(dpi: f32) -> u32 {
    (SIDE * dpi / 96.0).ceil() as u32
}

/// Whether a drawing was made for this screen.
pub fn fits(data: &[u8], dpi: f32) -> bool {
    data.len() == (side(dpi) * side(dpi) * 4) as usize
}

/// Reads the kept drawings, or makes them. `ready` gets them in parts, on
/// other threads.
pub fn start(folder: &Path, dpi: f32, wanted: Vec<String>, ready: impl Fn(Drawn) + Send + Sync + 'static) {
    let side = side(dpi);
    let file = folder.join(format!("emoji-{side}.art"));
    std::thread::spawn(move || {
        if let Some(kept) = read(&file, side).filter(|kept| wanted.iter().all(|emoji| kept.iter().any(|(k, _)| k == emoji))) {
            return ready(kept);
        }
        let ready = &ready;
        let parts: Vec<Drawn> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..THREADS)
                .map(|at| {
                    let mine: Vec<&String> = wanted.iter().skip(at).step_by(THREADS).collect();
                    scope.spawn(move || {
                        let mut all = Drawn::new();
                        for some in mine.chunks(8) {
                            let drawn = unsafe { draw(some, side, dpi) }.unwrap_or_default();
                            all.extend(drawn.iter().cloned());
                            ready(drawn);
                        }
                        all
                    })
                })
                .collect();
            threads.into_iter().filter_map(|thread| thread.join().ok()).collect()
        });
        let all: Drawn = parts.into_iter().flatten().collect();
        if all.len() == wanted.len() {
            let _ = keep(&file, &all, side);
        }
    });
}

unsafe fn draw(emoji: &[&String], side: u32, dpi: f32) -> Result<Drawn> {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        // Balanced by the thread's end, which comes soon.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let images: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let picture = images.CreateBitmap(side, side, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let target = factory.CreateWicBitmapRenderTarget(
            &picture,
            &D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            },
        )?;
        let engine = TextEngine::new(15.0)?;
        let ink = target.CreateSolidColorBrush(&super::theme::color(0x808080), None)?;
        let mut drawn = Drawn::new();
        for emoji in emoji {
            let label = engine.label(emoji, Style::Emoji, SIDE + 14.0)?;
            target.BeginDraw();
            target.Clear(Some(&D2D1_COLOR_F::default()));
            label.draw(&target, (SIDE - label.width) / 2.0, 1.0, &ink);
            target.EndDraw(None, None)?;
            let mut data = vec![0; (side * side * 4) as usize];
            picture.CopyPixels(std::ptr::null(), side * 4, &mut data)?;
            drawn.push((emoji.to_string(), data));
        }
        Ok(drawn)
    }
}

fn keep(file: &Path, drawn: &Drawn, side: u32) -> std::io::Result<()> {
    let part: PathBuf = file.with_extension("part");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
    out.write_all(MARK)?;
    out.write_all(&side.to_le_bytes())?;
    for (emoji, data) in drawn {
        out.write_all(&[emoji.len() as u8])?;
        out.write_all(emoji.as_bytes())?;
        out.write_all(data)?;
    }
    out.flush()?;
    drop(out);
    // A half-written file never appears under the real name.
    std::fs::rename(part, file)
}

fn read(file: &Path, side: u32) -> Option<Drawn> {
    let mut data = Vec::new();
    std::fs::File::open(file).ok()?.take(64 << 20).read_to_end(&mut data).ok()?;
    let mut rest = data.strip_prefix(MARK)?.strip_prefix(&side.to_le_bytes())?;
    let size = (side * side * 4) as usize;
    let mut drawn = Drawn::new();
    while let Some((length, after)) = rest.split_first() {
        let (name, after) = after.split_at_checked(*length as usize)?;
        let (picture, after) = after.split_at_checked(size)?;
        drawn.push((std::str::from_utf8(name).ok()?.to_owned(), picture.to_vec()));
        rest = after;
    }
    Some(drawn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_are_made_once_and_then_read() {
        let folder = std::env::temp_dir().join(format!("rustywhats-art-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let wanted: Vec<String> = ["😂", "❤️", "👍", "🌹"].map(str::to_owned).to_vec();
        let get = || {
            let (send, receive) = std::sync::mpsc::channel();
            start(&folder, 120.0, wanted.clone(), move |drawn| drop(send.send(drawn)));
            let mut all: Drawn = receive.iter().flatten().collect();
            all.sort();
            all
        };
        let made = get();
        assert_eq!(made.len(), 4);
        for (emoji, data) in &made {
            let colours = data.as_chunks::<4>().0.iter().filter(|p| p[3] > 200 && p[0].abs_diff(p[2]) > 40).count();
            assert!(colours > 100, "{emoji} is drawn in colour: {colours}");
            let side = 48;
            let edge = (0..side).any(|at| data[at * 4 + 3] > 0 || data[(side * (side - 1) + at) * 4 + 3] > 0);
            assert!(!edge, "{emoji} is not cut off");
        }
        let file = folder.join("emoji-48.art");
        let begun = std::time::Instant::now();
        assert!(file.exists() && get() == made);
        println!("read in {:?}", begun.elapsed());
        // A damaged file is made again.
        let whole = std::fs::read(&file).unwrap();
        std::fs::write(&file, &whole[..whole.len() / 2]).unwrap();
        assert_eq!(get(), made);
        assert_eq!(std::fs::read(&file).unwrap().len(), whole.len());
        std::fs::remove_dir_all(folder).unwrap();
    }
}

//! Pictures: decoded on their own thread, and kept only while they are useful.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::{Interface, Result};

use super::editor::{self, Edits};
use crate::sticker;
use crate::video::{self, Frame, Session};

/// Longest side of a photo as it is usually sent, and in high quality.
pub const PHOTO: u32 = 1600;
pub const PHOTO_HD: u32 = 4096;
/// Of a profile picture.
pub const FACE: u32 = 640;
/// Longest side of a shown sticker, in pixels.
pub const STICKER: u32 = 190;
/// Decoded pictures kept at once. A profile picture takes 36 KB.
const LIMIT: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// The profile picture of a person or group.
    Profile(String),
    /// The small preview stored with a photo or video.
    Preview(i64),
    /// A downloaded photo, at the size shown in the chat.
    Photo(i64),
    /// A sticker not downloaded yet, by its message.
    Sticker(i64),
    /// One that is here, by its file: the same in every message.
    StickerFile(String),
    /// A photo, video or page picture as a square, in the gallery.
    Tile(i64),
    /// A picture filling the window.
    Large(String),
    /// The full-size profile picture on a profile page.
    Portrait(String),
}

impl Key {
    /// Longest side in pixels, and whether to crop to a square.
    fn shape(&self) -> (u32, bool) {
        match self {
            Self::Profile(_) => (96, true),
            Self::Preview(_) => (160, false),
            Self::Photo(_) => (640, false),
            Self::Tile(_) => (160, true),
            Self::Sticker(_) | Self::StickerFile(_) => (STICKER, false),
            Self::Large(_) => (1600, false),
            Self::Portrait(_) => (320, true),
        }
    }
}

/// Premultiplied BGRA, as Direct2D wants it.
pub struct Pixels {
    /// Different for every decoded picture, so drawn copies can be cached.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

enum Entry {
    Loading,
    /// Nothing to show; not asked for again until forgotten.
    Missing,
    Ready(Pixels),
}

#[derive(Default)]
pub struct Images {
    /// Each with the paint it was last used in.
    entries: HashMap<Key, (Entry, Cell<u64>)>,
    /// Counts paints, to know which pictures were used least recently.
    clock: u64,
    next_id: u64,
    wanted: RefCell<Vec<Key>>,
}

impl Images {
    /// The picture if it is ready. Otherwise it is noted as wanted.
    pub fn get(&self, key: &Key) -> Option<&Pixels> {
        match self.entries.get(key) {
            Some((Entry::Ready(pixels), used)) => {
                used.set(self.clock);
                Some(pixels)
            }
            Some(_) => None,
            None => {
                let mut wanted = self.wanted.borrow_mut();
                if !wanted.contains(key) {
                    wanted.push(key.clone());
                }
                None
            }
        }
    }

    /// A sticker's picture: its file if that is here, else its small preview.
    pub fn sticker(&self, message_id: i64, file: Option<&str>) -> Option<&Pixels> {
        let key = match file {
            Some(file) => Key::StickerFile(file.to_owned()),
            None => Key::Sticker(message_id),
        };
        self.get(&key).or_else(|| self.get(&Key::Preview(message_id)))
    }

    /// Pictures asked for since the last call.
    pub fn take_wanted(&mut self) -> Vec<Key> {
        self.clock += 1;
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());
        for key in &wanted {
            self.entries.insert(key.clone(), (Entry::Loading, Cell::new(self.clock)));
        }
        wanted
    }

    pub fn insert(&mut self, key: Key, pixels: Option<Pixels>) {
        let entry = match pixels {
            Some(pixels) => {
                self.next_id += 1;
                Entry::Ready(Pixels { id: self.next_id, ..pixels })
            }
            None => Entry::Missing,
        };
        self.entries.insert(key, (entry, Cell::new(self.clock)));
        while self.entries.len() > LIMIT {
            let oldest = self.entries.iter().min_by_key(|(_, (_, used))| used.get()).map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            self.entries.remove(&oldest);
        }
    }

    /// An id for a picture kept elsewhere but drawn like these.
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Frees every picture; those shown again are loaded again.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Loads the picture again when next shown.
    pub fn forget(&mut self, key: &Key) {
        self.entries.remove(key);
    }
}

type Job = Box<dyn FnOnce(&IWICImagingFactory) + Send>;

/// The decoding thread. It ends when every copy of this is dropped.
#[derive(Clone)]
pub struct Decoder(Sender<Job>);

impl Decoder {
    pub fn start() -> std::io::Result<Self> {
        let (jobs, queue) = channel::<Job>();
        std::thread::Builder::new().name("images".into()).spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            let factory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
            if let Ok(factory) = factory {
                for job in queue {
                    job(&factory);
                }
            }
            CoUninitialize();
        })?;
        Ok(Self(jobs))
    }

    /// Runs other slow reading on this thread.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(move |_| job()));
    }

    /// Decodes `data`; `done` gets nothing if it is not a readable picture.
    pub fn decode(&self, key: Key, data: Vec<u8>, done: impl FnOnce(Key, Option<Pixels>) + Send + 'static) {
        let _ = self.0.send(Box::new(move |factory| {
            let (longest, square) = key.shape();
            let pixels = unsafe { decode(factory, &data, longest, square) }.ok();
            done(key, pixels);
        }));
    }

    /// Reads a picture to be changed, no larger than `longest`.
    pub fn open(&self, data: Arc<Vec<u8>>, longest: u32, done: impl FnOnce(Option<Pixels>) + Send + 'static) {
        let _ = self.0.send(Box::new(move |factory| done(unsafe { decode(factory, &data, longest, false) }.ok())));
    }

    /// Changes a photo: gives the new file, large enough for high quality,
    /// and what is usually sent of it.
    pub fn change(
        &self,
        data: Arc<Vec<u8>>,
        longest: u32,
        edits: Edits,
        done: impl FnOnce(Option<(Vec<u8>, Prepared)>) + Send + 'static,
    ) {
        let _ = self.0.send(Box::new(move |factory| {
            let made = unsafe {
                decode(factory, &data, PHOTO_HD, false).and_then(|picture| {
                    let file = encode(factory, &editor::finish(picture, &edits)?, 0.95)?;
                    let ready = prepare(factory, &file, longest, false)?;
                    Ok((file, ready))
                })
            };
            done(made.ok());
        }));
    }

    /// Makes the small picture for a link's card.
    pub fn small(&self, data: Vec<u8>, done: impl FnOnce(Option<Vec<u8>>) + Send + 'static) {
        let _ = self.0.send(Box::new(move |factory| {
            let made = unsafe { decode(factory, &data, 160, false).and_then(|small| encode(factory, &small, 0.7)) };
            done(made.ok());
        }));
    }

    /// Makes a sticker file from any picture.
    pub fn sticker(&self, data: Vec<u8>, done: impl FnOnce(Option<Vec<u8>>) + Send + 'static) {
        let _ = self.0.send(Box::new(move |factory| {
            let picture = unsafe { decode(factory, &data, sticker::SIDE, false) }.ok();
            done(picture.and_then(|Pixels { width, height, data, .. }| {
                sticker::make(sticker::Picture { width, height, data })
            }));
        }));
    }

    /// Makes the JPEG sent for a photo, its preview and its size. Its longest
    /// side is at most `longest`; `square` crops it, for a profile picture.
    pub fn prepare(&self, data: Arc<Vec<u8>>, longest: u32, square: bool, done: impl FnOnce(Option<Prepared>) + Send + 'static) {
        let _ = self.0.send(Box::new(move |factory| {
            done(unsafe { prepare(factory, &data, longest, square) }.ok());
        }));
    }
}

/// A video that phones can play, with what is shown before it is.
pub struct ReadyVideo {
    pub path: PathBuf,
    pub preview: Vec<u8>,
    pub seconds: u32,
    pub width: u32,
    pub height: u32,
    pub size: u64,
}

/// Gets a video ready to send, converting it into `folder` if needed. Slow
/// for long videos, so it belongs on a thread of its own.
pub fn prepare_video(path: &Path, folder: &Path) -> Result<ReadyVideo> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = Session::start().and_then(|_session| ready_video(path, folder));
        CoUninitialize();
        result
    }
}

unsafe fn ready_video(path: &Path, folder: &Path) -> Result<ReadyVideo> {
    let details = video::inspect(path)?;
    let path = if details.is_ready {
        path.to_owned()
    } else {
        let name = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        std::fs::create_dir_all(folder)?;
        let made = folder.join(format!("video-{name}.mp4"));
        video::convert(path, &made, &details)?;
        made
    };
    let Frame { width, height, data } = details.frame;
    let preview = unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let full = encode(&factory, &Pixels { id: 0, width, height, data }, 0.9)?;
        encode(&factory, &decode(&factory, &full, 200, false)?, 0.6)?
    };
    let size = std::fs::metadata(&path)?.len();
    let seconds = details.seconds.round().max(1.0) as u32;
    Ok(ReadyVideo { path, preview, seconds, width, height, size })
}

pub struct Prepared {
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
    pub preview: Vec<u8>,
}

unsafe fn prepare(factory: &IWICImagingFactory, data: &[u8], longest: u32, square: bool) -> Result<Prepared> {
    let quality = if longest > PHOTO { 0.92 } else { 0.85 };
    unsafe {
        let full = decode(factory, data, longest, square)?;
        let small = decode(factory, data, 100, square)?;
        Ok(Prepared {
            width: full.width,
            height: full.height,
            jpeg: encode(factory, &full, quality)?,
            preview: encode(factory, &small, 0.6)?,
        })
    }
}

unsafe fn decode(factory: &IWICImagingFactory, data: &[u8], longest: u32, square: bool) -> Result<Pixels> {
    unsafe {
        let mut source: IWICBitmapSource = if sticker::is_webp(data) {
            // Not every Windows can read this kind of picture itself.
            let picture = sticker::still(data).ok_or_else(windows::core::Error::empty)?;
            let (width, height) = (picture.width, picture.height);
            let format = &GUID_WICPixelFormat32bppPBGRA;
            factory.CreateBitmapFromMemory(width, height, format, width * 4, &picture.data)?.cast()?
        } else {
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(data)?;
            let decoder =
                factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
            upright(factory, &decoder.GetFrame(0)?)?
        };
        let (mut width, mut height) = (0, 0);
        source.GetSize(&mut width, &mut height)?;
        if square {
            let side = width.min(height);
            let crop = factory.CreateBitmapClipper()?;
            let area = WICRect {
                X: ((width - side) / 2) as i32,
                Y: ((height - side) / 2) as i32,
                Width: side as i32,
                Height: side as i32,
            };
            crop.Initialize(&source, &area)?;
            source = crop.cast()?;
            (width, height) = (side, side);
        }
        let largest = width.max(height).max(1);
        if largest > longest {
            let scale = |side: u32| (side as u64 * longest as u64 / largest as u64).max(1) as u32;
            (width, height) = (scale(width), scale(height));
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&source, width, height, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; (width * height * 4) as usize];
        converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        Ok(Pixels { id: 0, width, height, data: pixels })
    }
}

/// Phones store photos sideways with a note on how to turn them.
unsafe fn upright(factory: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> Result<IWICBitmapSource> {
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToUInt16};
    use windows::core::w;
    unsafe {
        let orientation = frame.GetMetadataQueryReader().and_then(|reader| {
            let mut value = PROPVARIANT::default();
            reader.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)?;
            PropVariantToUInt16(&value)
        });
        let turn = match orientation {
            Ok(2) => WICBitmapTransformFlipHorizontal,
            Ok(3) => WICBitmapTransformRotate180,
            Ok(4) => WICBitmapTransformFlipVertical,
            Ok(6) => WICBitmapTransformRotate90,
            Ok(8) => WICBitmapTransformRotate270,
            _ => return frame.cast(),
        };
        // Turning needs the pixels in memory; from the file it is very slow.
        let bitmap = factory.CreateBitmapFromSource(frame, WICBitmapCacheOnLoad)?;
        let rotator = factory.CreateBitmapFlipRotator()?;
        rotator.Initialize(&bitmap, turn)?;
        rotator.cast()
    }
}

unsafe fn encode(factory: &IWICImagingFactory, pixels: &Pixels, quality: f32) -> Result<Vec<u8>> {
    use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::w;
    unsafe {
        let stream = CreateStreamOnHGlobal(Default::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        if let Some(options) = &options {
            let name = PROPBAG2 { pstrName: windows::core::PWSTR(w!("ImageQuality").0.cast_mut()), ..Default::default() };
            options.Write(1, &name, &VARIANT::from(quality))?;
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(pixels.width, pixels.height)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let bitmap = factory.CreateBitmapFromMemory(
            pixels.width,
            pixels.height,
            &GUID_WICPixelFormat32bppPBGRA,
            pixels.width * 4,
            &pixels.data,
        )?;
        frame.WriteSource(&bitmap, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;

        let mut size = STATSTG::default();
        stream.Stat(&mut size, STATFLAG_NONAME)?;
        let mut data = vec![0; size.cbSize as usize];
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        stream.Read(data.as_mut_ptr().cast(), data.len() as u32, Some(&mut read)).ok()?;
        data.truncate(read as usize);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    /// A BMP needs no encoder to write by hand: red left half, blue right.
    fn bitmap(width: u32, height: u32) -> Vec<u8> {
        let stride = (width * 3).div_ceil(4) * 4;
        let size = 54 + stride * height;
        let mut file = b"BM".to_vec();
        file.extend(size.to_le_bytes());
        file.extend([0; 4]);
        file.extend(54u32.to_le_bytes());
        file.extend(40u32.to_le_bytes());
        file.extend(width.to_le_bytes());
        file.extend(height.to_le_bytes());
        file.extend([1, 0, 24, 0]);
        file.extend([0; 24]);
        for _ in 0..height {
            let start = file.len();
            for x in 0..width {
                file.extend(if x < width / 2 { [0, 0, 255] } else { [255, 0, 0] });
            }
            file.resize(start + stride as usize, 0);
        }
        file
    }

    fn decoded(key: Key, data: Vec<u8>) -> Option<Pixels> {
        let (send, receive) = channel();
        Decoder::start().unwrap().decode(key, data, move |_, pixels| send.send(pixels).unwrap());
        receive.recv().unwrap()
    }

    #[test]
    fn profile_pictures_are_cropped_square_and_small() {
        let pixels = decoded(Key::Profile("a".into()), bitmap(400, 200)).unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.data.len()), (96, 96, 96 * 96 * 4));
        assert_eq!(pixels.data[..4], [0, 0, 255, 255], "left is red");
        assert_eq!(pixels.data[95 * 4..96 * 4], [255, 0, 0, 255], "right is blue");
    }

    #[test]
    fn photos_keep_their_shape_and_small_ones_their_size() {
        let wide = decoded(Key::Photo(1), bitmap(2_000, 500)).unwrap();
        assert_eq!((wide.width, wide.height), (640, 160));
        let small = decoded(Key::Photo(1), bitmap(30, 20)).unwrap();
        assert_eq!((small.width, small.height), (30, 20));
        assert!(decoded(Key::Photo(1), vec![1, 2, 3]).is_none());
    }

    #[test]
    fn a_photo_becomes_a_sticker_that_can_be_shown() {
        let (send, receive) = channel();
        Decoder::start().unwrap().sticker(bitmap(800, 800), move |made| send.send(made).unwrap());
        let shown = decoded(Key::Sticker(1), receive.recv().unwrap().unwrap()).unwrap();
        assert_eq!((shown.width, shown.height), (STICKER, STICKER));
    }

    #[test]
    fn prepared_photos_are_jpeg_with_a_small_preview() {
        let (send, receive) = channel();
        let decoder = Decoder::start().unwrap();
        decoder.prepare(Arc::new(bitmap(3_200, 1_600)), PHOTO, false, move |prepared| send.send(prepared).ok().unwrap());
        let prepared = receive.recv().unwrap().unwrap();
        assert_eq!((prepared.width, prepared.height), (1600, 800));
        assert!(prepared.jpeg.starts_with(&[0xFF, 0xD8]) && prepared.preview.len() < 8_000);
        let shown = decoded(Key::Large("x".into()), prepared.jpeg).unwrap();
        assert_eq!((shown.width, shown.height), (1600, 800));
    }

    #[test]
    fn a_video_is_converted_and_gets_a_small_preview() {
        let folder = std::env::temp_dir().join(format!("rustywhats-ready-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("a.wmv");
        let ready = std::thread::spawn({
            let (source, folder) = (source.clone(), folder.clone());
            move || {
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
                let _session = Session::start().unwrap();
                video::write_sample(&source, 640, 360, 40).unwrap();
                prepare_video(&source, &folder).unwrap()
            }
        })
        .join()
        .unwrap();
        assert!(ready.path != source && ready.path.extension().unwrap() == "mp4");
        assert_eq!((ready.width, ready.height, ready.seconds), (640, 360, 1));
        assert!(ready.preview.starts_with(&[0xFF, 0xD8]) && ready.preview.len() < 12_000 && ready.size > 0);
        // Windows may still be letting go of the file.
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_least_recently_seen_picture_goes_first() {
        let pixels = || Some(Pixels { id: 0, width: 1, height: 1, data: vec![0; 4] });
        let mut images = Images::default();
        images.insert(Key::Preview(0), pixels());
        for id in 1..LIMIT as i64 {
            images.take_wanted();
            images.insert(Key::Preview(id), pixels());
        }
        images.take_wanted();
        assert!(images.get(&Key::Preview(0)).is_some(), "seen just now");
        images.insert(Key::Preview(-1), pixels());
        assert!(images.get(&Key::Preview(0)).is_some());
        assert!(images.get(&Key::Preview(1)).is_none());
        assert_eq!(images.take_wanted(), [Key::Preview(1)]);
        assert!(images.get(&Key::Preview(1)).is_none());
        assert!(images.take_wanted().is_empty(), "asked for once");
    }
}

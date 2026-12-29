//! The picture of a call: the camera in, H.264 out, and the other person's
//! H.264 back to a picture. All with what Windows brings along.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::SyncSender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetForegroundWindow};
use windows::core::{GUID, Interface, Result};

use crate::video::Session;

/// Pictures sent each second; what WhatsApp's own programs use.
pub const RATE: u32 = 15;
/// Bits each second, from the best line to the worst.
pub const BITRATES: [u32; 5] = [900_000, 600_000, 380_000, 220_000, 130_000];
const LONGEST: u32 = 640;
/// Of the screen, whose letters must stay readable.
const LONGEST_SCREEN: u32 = 1_280;
/// People whose pictures are unpacked at the same time.
const MOST_SEEN: usize = 8;

/// A picture as cameras and codecs keep it: brightness for every point, then
/// two colour values for every four.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Yuv {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// A picture ready to draw, as opaque BGRA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Yuv {
    fn size(width: u32, height: u32) -> usize {
        width as usize * height as usize * 3 / 2
    }

    /// Turns it `turns` quarters clockwise and keeps one point in `step`.
    /// `mirror` shows it as a mirror would.
    pub fn picture(&self, turns: u8, step: usize, mirror: bool) -> Picture {
        let (width, height) = (self.width as usize, self.height as usize);
        let sideways = turns % 2 == 1;
        let (across, down) = if sideways { (height / step, width / step) } else { (width / step, height / step) };
        let (light, colour) = self.data.split_at(width * height);
        let mut data = vec![255; across * down * 4];
        for (row, line) in data.chunks_exact_mut(across * 4).enumerate() {
            for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let column = if mirror { across - 1 - column } else { column };
                let (column, row) = (column * step, row * step);
                let (x, y) = match turns % 4 {
                    0 => (column, row),
                    1 => (row, height - 1 - column),
                    2 => (width - 1 - column, height - 1 - row),
                    _ => (width - 1 - row, column),
                };
                let at = y / 2 * width + x / 2 * 2;
                let bright = 298 * (i32::from(light[y * width + x]) - 16);
                let (blue, red) = (i32::from(colour[at]) - 128, i32::from(colour[at + 1]) - 128);
                let part = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
                pixel[0] = part(bright + 516 * blue);
                pixel[1] = part(bright - 100 * blue - 208 * red);
                pixel[2] = part(bright + 409 * red);
            }
        }
        Picture { width: across as u32, height: down as u32, data }
    }
}

fn number(value: u32) -> VARIANT {
    VARIANT::from(value)
}

unsafe fn media_type(subtype: &GUID, width: u32, height: u32) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, u64::from(RATE) << 32 | 1)?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        Ok(kind)
    }
}

unsafe fn sample_of(data: &[u8], time: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut place = std::ptr::null_mut();
        buffer.Lock(&mut place, None, None)?;
        place.copy_from_nonoverlapping(data.as_ptr(), data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(10_000_000 / i64::from(RATE))?;
        Ok(sample)
    }
}

unsafe fn bytes_of(sample: &IMFSample) -> Result<Vec<u8>> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut place, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut place, None, Some(&mut length))?;
        let data = std::slice::from_raw_parts(place, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(data)
    }
}

/// Takes what a codec has ready; nothing when it wants more first.
unsafe fn take(codec: &IMFTransform) -> Result<Option<Vec<u8>>> {
    unsafe {
        let info = codec.GetOutputStreamInfo(0)?;
        let brings_own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
        let mut output = MFT_OUTPUT_DATA_BUFFER::default();
        if !brings_own {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
            output.pSample = std::mem::ManuallyDrop::new(Some(sample));
        }
        let mut status = 0;
        let mut outputs = [output];
        let result = codec.ProcessOutput(0, &mut outputs, &mut status);
        let [output] = outputs;
        let sample = std::mem::ManuallyDrop::into_inner(output.pSample);
        drop(std::mem::ManuallyDrop::into_inner(output.pEvents));
        match result {
            Ok(()) => sample.map(|sample| bytes_of(&sample)).transpose(),
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// The kinds of the parts in an H.264 picture.
fn parts(data: &[u8]) -> impl Iterator<Item = u8> + '_ {
    data.windows(4).filter(|four| four[..3] == [0, 0, 1]).map(|four| four[3] & 0x1F)
}

/// Whether a decoder can begin with this picture.
pub fn is_start(data: &[u8]) -> bool {
    parts(data).any(|kind| kind == 5)
}

pub struct Encoder {
    codec: IMFTransform,
    settings: ICodecAPI,
    /// What a decoder has to know before the first picture.
    header: Vec<u8>,
    size: usize,
    _session: Session,
}

impl Encoder {
    pub fn new(width: u32, height: u32, bitrate: u32) -> Result<Self> {
        unsafe {
            let session = Session::start()?;
            let codec: IMFTransform = CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?;
            let settings: ICodecAPI = codec.cast()?;
            // Asked for before the types are set, or some have no effect.
            settings.SetValue(&CODECAPI_AVEncCommonRateControlMode, &number(eAVEncCommonRateControlMode_CBR.0 as u32))?;
            settings.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &number(bitrate))?;
            settings.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))?;
            // A whole picture now and then helps where one was lost for good.
            settings.SetValue(&CODECAPI_AVEncMPVGOPSize, &number(RATE * 10))?;
            let output = media_type(&MFVideoFormat_H264, width, height)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_ConstrainedBase.0 as u32)?;
            if codec.SetOutputType(0, &output, 0).is_err() {
                output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                codec.SetOutputType(0, &output, 0)?;
            }
            codec.SetInputType(0, &media_type(&MFVideoFormat_NV12, width, height)?, 0)?;
            codec.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            codec.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let kind = codec.GetOutputCurrentType(0)?;
            let mut header = vec![0; kind.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap_or(0) as usize];
            if !header.is_empty() {
                kind.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
            }
            Ok(Self { codec, settings, header, size: Yuv::size(width, height), _session: session })
        }
    }

    pub fn set_bitrate(&self, bitrate: u32) -> Result<()> {
        unsafe { self.settings.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &number(bitrate)) }
    }

    /// `whole` asks for a picture that needs none before it.
    pub fn encode(&mut self, picture: &Yuv, time: Duration, whole: bool) -> Result<Option<Vec<u8>>> {
        if picture.data.len() != self.size {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        }
        unsafe {
            if whole {
                self.settings.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &number(1))?;
            }
            self.codec.ProcessInput(0, &sample_of(&picture.data, (time.as_nanos() / 100) as i64)?, 0)?;
            let Some(data) = take(&self.codec)? else { return Ok(None) };
            if is_start(&data) && !parts(&data).any(|kind| kind == 7) {
                return Ok(Some([&self.header[..], &data].concat()));
            }
            Ok(Some(data))
        }
    }
}

pub struct Decoder {
    codec: IMFTransform,
    time: i64,
    _session: Session,
}

impl Decoder {
    pub fn new() -> Result<Self> {
        unsafe {
            let session = Session::start()?;
            let codec: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            let settings: ICodecAPI = codec.cast()?;
            // The encoder takes a yes here, the decoder a number.
            settings.SetValue(&CODECAPI_AVLowLatencyMode, &number(1))?;
            codec.SetInputType(0, &media_type(&MFVideoFormat_H264, LONGEST, 480)?, 0)?;
            let decoder = Self { codec, time: 0, _session: session };
            decoder.choose_output()?;
            decoder.codec.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            decoder.codec.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(decoder)
        }
    }

    unsafe fn choose_output(&self) -> Result<()> {
        unsafe {
            for index in 0.. {
                let kind = self.codec.GetOutputAvailableType(0, index)?;
                if kind.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    return self.codec.SetOutputType(0, &kind, 0);
                }
            }
            Ok(())
        }
    }

    /// The newest picture this data completes, if any.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<Yuv>> {
        unsafe {
            self.time += 10_000_000 / i64::from(RATE);
            self.codec.ProcessInput(0, &sample_of(data, self.time)?, 0)?;
            let mut newest = None;
            loop {
                match take(&self.codec) {
                    Ok(Some(picture)) => newest = Some(self.cut(picture)?),
                    Ok(None) => return Ok(newest),
                    // The size is known, or has changed.
                    Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose_output()?,
                    Err(error) => return Err(error),
                }
            }
        }
    }

    /// Decoders fill whole blocks of 16; this keeps only the real picture.
    unsafe fn cut(&self, data: Vec<u8>) -> Result<Yuv> {
        unsafe {
            let kind = self.codec.GetOutputCurrentType(0)?;
            let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (full, rows) = ((size >> 32) as usize, size as u32 as usize);
            let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(full, |stride| (stride as i32).unsigned_abs() as usize);
            let mut area = [0u8; size_of::<MFVideoArea>()];
            let area = kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None).ok().map(|()| {
                std::ptr::read_unaligned(area.as_ptr().cast::<MFVideoArea>()).Area
            });
            let (width, height) = area.map_or((full, rows), |area| (area.cx.max(0) as usize, area.cy.max(0) as usize));
            // Colours come for two points at a time, so sides are even.
            let (width, height) = (width.min(full) & !1, height.min(rows) & !1);
            if width == 0 || height == 0 || stride < width || data.len() < stride * rows * 3 / 2 {
                return Err(MF_E_INVALIDMEDIATYPE.into());
            }
            let mut kept = Vec::with_capacity(Yuv::size(width as u32, height as u32));
            for row in (0..height).chain(rows..rows + height / 2) {
                kept.extend_from_slice(&data[row * stride..row * stride + width]);
            }
            Ok(Yuv { width: width as u32, height: height as u32, data: kept })
        }
    }
}

/// What is filmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Camera,
    /// The screen the window in use is on.
    Screen,
    /// A moving pattern, for tests.
    Pattern,
}

/// The opposite of [`Yuv::picture`]: `data` is BGRA, both sides are even.
fn yuv_of(width: u32, height: u32, data: &[u8]) -> Yuv {
    let (wide, high) = (width as usize, height as usize);
    let point = |x: usize, y: usize| {
        let at = (y * wide + x) * 4;
        [data[at + 2], data[at + 1], data[at]].map(i32::from)
    };
    let mut out = Vec::with_capacity(Yuv::size(width, height));
    for pixel in data.as_chunks::<4>().0.iter().take(wide * high) {
        let [blue, green, red, _] = pixel.map(i32::from);
        out.push((((66 * red + 129 * green + 25 * blue + 128) >> 8) + 16) as u8);
    }
    for y in (0..high).step_by(2) {
        for x in (0..wide).step_by(2) {
            let four = [point(x, y), point(x + 1, y), point(x, y + 1), point(x + 1, y + 1)];
            let [red, green, blue] = [0, 1, 2].map(|part| four.iter().map(|point| point[part]).sum::<i32>() / 4);
            out.push((((-38 * red - 74 * green + 112 * blue + 128) >> 8) + 128) as u8);
            out.push((((112 * red - 94 * green - 18 * blue + 128) >> 8) + 128) as u8);
        }
    }
    Yuv { width, height, data: out }
}

/// A screen, copied into a smaller picture again and again.
struct Screen {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    points: *const u8,
    /// Where it lies among all screens.
    area: RECT,
    size: (u32, u32),
}

impl Screen {
    unsafe fn new() -> Result<Self> {
        unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let area = info.rcMonitor;
            let size = fitted((area.right - area.left) as u32, (area.bottom - area.top) as u32, LONGEST_SCREEN);
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let header = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0 as i32,
                // Negative: the first row is the top one.
                biHeight: -(size.1 as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let mut points = std::ptr::null_mut();
            let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
            let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut points, None, 0);
            let bitmap = match bitmap {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(memory);
                    ReleaseDC(None, screen);
                    return Err(error);
                }
            };
            let before = SelectObject(memory, bitmap.into());
            SetStretchBltMode(memory, HALFTONE);
            Ok(Self { screen, memory, bitmap, before, points: points.cast(), area, size })
        }
    }

    /// Nothing while Windows shows something no program may copy.
    unsafe fn copy(&self) -> Option<Yuv> {
        unsafe {
            let (width, height) = (self.size.0 as i32, self.size.1 as i32);
            let (wide, high) = (self.area.right - self.area.left, self.area.bottom - self.area.top);
            let copied = StretchBlt(self.memory, 0, 0, width, height, Some(self.screen), self.area.left, self.area.top, wide, high, SRCCOPY);
            if !copied.as_bool() {
                return None;
            }
            let mut mouse = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut mouse).is_ok() && mouse.flags == CURSOR_SHOWING {
                let at = (mouse.ptScreenPos.x - self.area.left, mouse.ptScreenPos.y - self.area.top);
                let _ = DrawIconEx(self.memory, at.0 * width / wide, at.1 * height / high, mouse.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
            }
            let _ = GdiFlush();
            let points = std::slice::from_raw_parts(self.points, width as usize * height as usize * 4);
            Some(yuv_of(self.size.0, self.size.1, points))
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}

/// Where the pictures come from.
enum Lens {
    Screen(Screen),
    Camera { reader: IMFSourceReader, source: IMFMediaSource, size: (u32, u32) },
    /// A moving pattern, for tests: no camera is touched.
    Pattern { count: u32 },
}

impl Lens {
    unsafe fn camera() -> Result<Self> {
        unsafe {
            let mut wanted = None;
            MFCreateAttributes(&mut wanted, 1)?;
            let wanted = wanted.ok_or_else(windows::core::Error::empty)?;
            wanted.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
            let (mut list, mut count) = (std::ptr::null_mut(), 0);
            MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
            let cameras: Vec<Option<IMFActivate>> = (0..count as usize).map(|at| std::ptr::read(list.add(at))).collect();
            CoTaskMemFree(Some(list.cast()));
            let camera = cameras.into_iter().flatten().next().ok_or(windows::core::Error::from(MF_E_NOT_FOUND))?;
            let source: IMFMediaSource = camera.ActivateObject()?;
            match Self::read_from(&source) {
                Ok((reader, size)) => Ok(Self::Camera { reader, source, size }),
                Err(error) => {
                    let _ = source.Shutdown();
                    Err(error)
                }
            }
        }
    }

    unsafe fn read_from(source: &IMFMediaSource) -> Result<(IMFSourceReader, (u32, u32))> {
        unsafe {
            let mut wanted = None;
            MFCreateAttributes(&mut wanted, 1)?;
            let wanted = wanted.ok_or_else(windows::core::Error::empty)?;
            wanted.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(source, &wanted)?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let mut best: Option<(u32, IMFMediaType, (u32, u32))> = None;
            for index in 0.. {
                let Ok(kind) = reader.GetNativeMediaType(stream, index) else { break };
                let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let rate = kind.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                let rate = (rate >> 32) as u32 / (rate as u32).max(1);
                let (width, height) = ((size >> 32) as u32, size as u32);
                let cost = unfit(width, height, rate);
                if best.as_ref().is_none_or(|(least, ..)| cost < *least) {
                    best = Some((cost, kind, (width, height)));
                }
            }
            let (_, kind, size) = best.ok_or(windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?;
            reader.SetCurrentMediaType(stream, None, &kind)?;
            let (width, height) = sent_size(size.0, size.1);
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            output.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height))?;
            reader.SetCurrentMediaType(stream, None, &output)?;
            Ok((reader, (width, height)))
        }
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Self::Camera { size, .. } => *size,
            Self::Screen(screen) => screen.size,
            Self::Pattern { .. } => (640, 360),
        }
    }

    unsafe fn next(&mut self) -> Result<Option<Yuv>> {
        match self {
            Self::Camera { reader, size, .. } => unsafe {
                let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
                let (mut flags, mut sample) = (0, None);
                reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                    return Err(MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED.into());
                }
                let Some(sample) = sample else { return Ok(None) };
                let mut data = bytes_of(&sample)?;
                let size = *size;
                if data.len() < Yuv::size(size.0, size.1) {
                    return Err(MF_E_INVALIDMEDIATYPE.into());
                }
                data.truncate(Yuv::size(size.0, size.1));
                Ok(Some(Yuv { width: size.0, height: size.1, data }))
            },
            Self::Screen(screen) => {
                std::thread::sleep(Duration::from_millis(20));
                Ok(unsafe { screen.copy() })
            }
            Self::Pattern { count } => {
                std::thread::sleep(Duration::from_millis(33));
                *count += 1;
                Ok(Some(pattern(640, 360, *count)))
            }
        }
    }
}

impl Drop for Lens {
    /// Lets go of the camera, so its light goes out.
    fn drop(&mut self) {
        if let Self::Camera { source, .. } = self {
            let _ = unsafe { source.Shutdown() };
        }
    }
}

/// How badly a camera's own size and speed suit a call.
fn unfit(width: u32, height: u32, rate: u32) -> u32 {
    let longest = width.max(height);
    let size = if longest < LONGEST { (LONGEST - longest) * 4 } else { longest - LONGEST };
    size + if rate < RATE { 5_000 } else { rate.abs_diff(30) }
}

/// The camera's shape, no larger than what is sent, with sides codecs like.
fn sent_size(width: u32, height: u32) -> (u32, u32) {
    fitted(width, height, LONGEST)
}

fn fitted(width: u32, height: u32, most: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    let side = |length: u32| (length * most.min(longest) / longest).max(16) & !1;
    (side(width), side(height))
}

/// Bars that move, with four clearly different colours.
#[doc(hidden)]
pub fn pattern(width: u32, height: u32, count: u32) -> Yuv {
    let mut data = Vec::with_capacity(Yuv::size(width, height));
    for y in 0..height {
        data.extend((0..width).map(|x| if ((x + count * 4) / 40).is_multiple_of(2) { 60 + (y / 8) as u8 } else { 190 }));
    }
    for y in 0..height / 2 {
        for x in 0..width / 2 {
            data.extend(if x < width / 4 { [90, if y < height / 4 { 200 } else { 100 }] } else { [170, 110] });
        }
    }
    Yuv { width, height, data }
}

/// The camera, until dropped.
pub struct Camera {
    stop: Arc<AtomicBool>,
    whole: Arc<AtomicBool>,
    bitrate: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Camera {
    /// `sent` gets each packed picture with when it was taken; `mirror` shows
    /// the user what they look like. `problem` is told why it cannot be used.
    pub fn start(
        view: View,
        mut sent: impl FnMut(Vec<u8>, Duration) + Send + 'static,
        mut mirror: impl FnMut(Picture) + Send + 'static,
        problem: impl FnOnce(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let whole = Arc::new(AtomicBool::new(true));
        let bitrate = Arc::new(AtomicU32::new(BITRATES[1]));
        let (stopped, wanted, rate) = (stop.clone(), whole.clone(), bitrate.clone());
        let thread = std::thread::Builder::new().name("call-camera".into()).spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            if let Err(error) = film(view, &stopped, &wanted, &rate, &mut sent, &mut mirror) {
                problem(match view {
                    View::Screen => format!("The screen could not be shown: {}", error.message()),
                    _ => explain(&error),
                });
            }
            CoUninitialize();
        })?;
        Ok(Self { stop, whole, bitrate, thread: Some(thread) })
    }

    /// The other side lost its place and needs a whole picture.
    pub fn send_whole(&self) {
        self.whole.store(true, Ordering::Relaxed);
    }

    pub fn set_bitrate(&self, bitrate: u32) {
        self.bitrate.store(bitrate, Ordering::Relaxed);
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe fn film(
    view: View,
    stop: &AtomicBool,
    whole: &AtomicBool,
    bitrate: &AtomicU32,
    sent: &mut dyn FnMut(Vec<u8>, Duration),
    mirror: &mut dyn FnMut(Picture),
) -> Result<()> {
    unsafe {
        let _session = Session::start()?;
        let mut lens = match view {
            View::Camera => Lens::camera()?,
            View::Screen => Lens::Screen(Screen::new()?),
            View::Pattern => Lens::Pattern { count: 0 },
        };
        // Letters need more than faces do.
        let more = if view == View::Screen { 2 } else { 1 };
        let (width, height) = lens.size();
        let mut rate = bitrate.load(Ordering::Relaxed);
        let mut encoder = Encoder::new(width, height, rate * more)?;
        let started = Instant::now();
        let step = Duration::from_secs(1) / RATE;
        let mut due = Duration::ZERO;
        while !stop.load(Ordering::Relaxed) {
            let Some(picture) = lens.next()? else { continue };
            let time = started.elapsed();
            if time < due {
                continue;
            }
            // Counted from when it was due, so the average rate stays right;
            // after a pause it starts afresh.
            due = if time > due + step { time + step } else { due + step };
            let wanted = bitrate.load(Ordering::Relaxed);
            if wanted != rate {
                rate = wanted;
                encoder.set_bitrate(rate * more)?;
            }
            if let Some(data) = encoder.encode(&picture, time, whole.swap(false, Ordering::Relaxed))? {
                sent(data, time);
            }
            mirror(if view == View::Screen { picture.picture(0, 4, false) } else { picture.picture(0, 2, true) });
        }
        Ok(())
    }
}

fn explain(error: &windows::core::Error) -> String {
    match error.code() {
        code if code == MF_E_NOT_FOUND => "No camera was found.".into(),
        code if code.0 as u32 == 0x8007_0005 => {
            "Windows does not let RustyWhats use the camera. Allow it in Settings, Privacy, Camera.".into()
        }
        code if code == MF_E_HW_MFT_FAILED_START_STREAMING || code == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED => {
            "Another program is using the camera.".into()
        }
        code if code == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED => "The camera was unplugged or turned off.".into(),
        _ => format!("The camera could not be used: {}", error.message()),
    }
}

/// Quarter turns clockwise that put a received picture upright. WhatsApp
/// counts them the other way round: its 3 is a quarter to the right. `more`
/// is what the user turned it by hand.
pub fn upright(orientation: u8, more: u8) -> u8 {
    (4 - orientation % 4 + more % 4) % 4
}

/// One packed picture from the other side.
pub struct Received {
    pub data: Vec<u8>,
    /// Quarter turns clockwise that make it upright.
    pub turns: u8,
}

/// Like [`watch`] for a call of several people: each one's pictures are
/// unpacked on their own, for up to [`MOST_SEEN`] of them.
pub fn watch_each(
    mut next: impl FnMut() -> Option<(Option<String>, Received)> + Send + 'static,
    shown: impl Fn(Option<String>, Picture) + Clone + Send + 'static,
    lost: impl Fn() + Clone + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("call-pictures".into()).spawn(move || {
        let mut people: Vec<(Option<String>, SyncSender<Received>, Arc<AtomicU32>)> = Vec::new();
        while let Some((who, part)) = next() {
            let at = match people.iter().position(|(known, ..)| *known == who) {
                Some(at) => at,
                None if people.len() >= MOST_SEEN => continue,
                None => {
                    let (sender, parts) = std::sync::mpsc::sync_channel::<Received>(30);
                    let waiting = Arc::new(AtomicU32::new(0));
                    let (taken, left) = (waiting.clone(), waiting.clone());
                    let (shown, name) = (shown.clone(), who.clone());
                    let started = watch(
                        move || {
                            let part = parts.recv().ok()?;
                            taken.fetch_sub(1, Ordering::Relaxed);
                            Some(part)
                        },
                        move || left.load(Ordering::Relaxed) > 0,
                        move |picture| shown(name.clone(), picture),
                        lost.clone(),
                    );
                    if started.is_err() {
                        continue;
                    }
                    people.push((who, sender, waiting));
                    people.len() - 1
                }
            };
            let (_, sender, waiting) = &people[at];
            waiting.fetch_add(1, Ordering::Relaxed);
            if sender.try_send(part).is_err() {
                waiting.fetch_sub(1, Ordering::Relaxed);
                lost();
            }
        }
    })
}

/// Unpacks the other side's pictures on a thread of its own, until `next`
/// has no more. `behind` says whether another is already waiting; `lost` is
/// called when a whole picture is needed to go on.
pub fn watch(
    mut next: impl FnMut() -> Option<Received> + Send + 'static,
    behind: impl Fn() -> bool + Send + 'static,
    mut shown: impl FnMut(Picture) + Send + 'static,
    lost: impl Fn() + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("call-picture".into()).spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        let mut decoder: Option<Decoder> = None;
        while let Some(Received { data, turns }) = next() {
            if decoder.is_none() {
                if !is_start(&data) {
                    lost();
                    continue;
                }
                decoder = Decoder::new().ok();
            }
            match decoder.as_mut().map(|decoder| decoder.decode(&data)) {
                // A picture already overtaken by the next is not worth drawing.
                Some(Ok(Some(picture))) if !behind() => shown(picture.picture(turns, 1, false)),
                Some(Ok(_)) => {}
                Some(Err(_)) | None => {
                    decoder = None;
                    lost();
                }
            }
        }
        drop(decoder);
        CoUninitialize();
    })
}

/// Chooses how much to send from what gets lost on the way.
#[derive(Default)]
pub struct Quality {
    /// Place in [`BITRATES`].
    level: usize,
    good: u32,
}

impl Quality {
    pub fn new() -> Self {
        Self { level: 1, good: 0 }
    }

    /// Hears what part of the packets was lost, out of 256, and returns the
    /// new bitrate when it changes.
    pub fn heard(&mut self, lost: u8) -> Option<u32> {
        let before = self.level;
        if lost > 20 {
            self.good = 0;
            self.level = (self.level + if lost > 64 { 2 } else { 1 }).min(BITRATES.len() - 1);
        } else if lost < 5 {
            self.good += 1;
            // Going up is tried rarely, as it is what may cause the losses.
            if self.good >= 6 {
                self.good = 0;
                self.level = self.level.saturating_sub(1);
            }
        } else {
            self.good = 0;
        }
        (self.level != before).then(|| BITRATES[self.level])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_com(run: impl FnOnce()) {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        run();
        unsafe { CoUninitialize() };
    }

    fn differs(one: &Yuv, other: &Yuv) -> f64 {
        let sum: u64 = one.data.iter().zip(&other.data).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        sum as f64 / one.data.len() as f64
    }

    #[test]
    fn a_picture_survives_packing_and_unpacking() {
        in_com(|| {
            for (width, height) in [(640, 360), (640, 480), (360, 640)] {
                let mut encoder = Encoder::new(width, height, BITRATES[0]).unwrap();
                let mut decoder = Decoder::new().unwrap();
                let (mut seen, mut worst, mut bytes) = (0, 0.0f64, 0);
                for count in 0..45 {
                    let sent = pattern(width, height, count);
                    let time = Duration::from_millis(u64::from(count) * 1_000 / 15);
                    let data = encoder.encode(&sent, time, false).unwrap().expect("one in, one out");
                    bytes += data.len();
                    if count == 0 {
                        let kinds: Vec<u8> = parts(&data).collect();
                        assert!([7, 8, 5].iter().all(|kind| kinds.contains(kind)), "{kinds:?}");
                    }
                    if let Some(got) = decoder.decode(&data).unwrap() {
                        assert_eq!((got.width, got.height), (width, height));
                        worst = worst.max(differs(&sent, &got));
                        seen += 1;
                    }
                }
                println!("{width}x{height}: {seen} of 45 back, worst difference {worst:.1}, {} kbit/s", bytes * 8 / 3 / 1000);
                assert!(seen >= 44 && worst < 12.0);
            }
        });
    }

    #[test]
    fn a_whole_picture_comes_when_asked_and_the_rate_can_change() {
        in_com(|| {
            let mut encoder = Encoder::new(640, 360, BITRATES[0]).unwrap();
            let mut sizes = [0, 0];
            for count in 0..90u32 {
                let time = Duration::from_millis(u64::from(count) * 1_000 / 15);
                if count == 45 {
                    encoder.set_bitrate(BITRATES[4]).unwrap();
                }
                // Grain, so there is always more to send than room for it.
                let mut picture = pattern(640, 360, count);
                let mut grain = count.wrapping_mul(7_919) | 1;
                for point in &mut picture.data[..640 * 360] {
                    grain = grain.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *point = point.wrapping_add((grain >> 27) as u8);
                }
                let data = encoder.encode(&picture, time, count == 20).unwrap().unwrap();
                assert_eq!(is_start(&data), count == 0 || count == 20, "picture {count}");
                if count == 20 {
                    assert!(parts(&data).any(|kind| kind == 7), "with what a decoder has to know");
                }
                sizes[usize::from(count >= 60)] += if count >= 60 || (25..45).contains(&count) { data.len() } else { 0 };
            }
            let (before, after) = (sizes[0] / 20, sizes[1] / 30);
            println!("bytes before {before} and after {after}");
            assert!(after * 3 < before, "it follows the line: {before} then {after}");
        });
    }

    #[test]
    fn damaged_pictures_ask_for_a_whole_one_and_go_on() {
        let (send, receive) = std::sync::mpsc::channel::<Received>();
        let (asked, count) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (ask, seen) = (asked.clone(), count.clone());
        let thread = watch(
            move || receive.recv().ok(),
            || false,
            move |picture| {
                assert_eq!((picture.width, picture.height), (360, 640), "turned upright");
                seen.fetch_add(1, Ordering::Relaxed);
            },
            move || {
                ask.fetch_add(1, Ordering::Relaxed);
            },
        )
        .unwrap();
        in_com(|| {
            let mut encoder = Encoder::new(640, 360, BITRATES[0]).unwrap();
            for count in 0..30u32 {
                let time = Duration::from_millis(u64::from(count) * 1_000 / 15);
                let mut data = encoder.encode(&pattern(640, 360, count), time, count == 15).unwrap().unwrap();
                match count {
                    // The start is missing, and later one is rubbish.
                    0 => continue,
                    18 => data = vec![0xAB; 900],
                    19 => data.clear(),
                    _ => {}
                }
                send.send(Received { data, turns: 1 }).unwrap();
            }
        });
        drop(send);
        thread.join().expect("it never ends in a crash");
        assert!(asked.load(Ordering::Relaxed) >= 14);
        assert!(count.load(Ordering::Relaxed) >= 3, "{} seen", count.load(Ordering::Relaxed));
    }

    #[test]
    fn the_pattern_goes_the_whole_way_without_a_camera() {
        let (send, receive) = std::sync::mpsc::channel();
        let (mirrored, mirror) = std::sync::mpsc::channel();
        let camera = Camera::start(
            View::Pattern,
            move |data, time| {
                let _ = send.send((data, time));
            },
            move |picture| {
                let _ = mirrored.send((picture.width, picture.height));
            },
            |problem| panic!("{problem}"),
        )
        .unwrap();
        let first: Vec<(Vec<u8>, Duration)> = receive.iter().take(16).collect();
        drop(camera);
        // A busy computer may make fewer, but never more.
        let took = (first[15].1 - first[0].1).as_millis();
        assert!(took >= 850, "about 15 a second: 15 in {took} ms");
        assert!(is_start(&first[0].0));
        assert_eq!(mirror.recv().unwrap(), (320, 180));
    }

    #[test]
    fn the_screen_is_copied_with_its_colours() {
        let dots: Vec<u8> = (0..4 * 4).flat_map(|at| if at % 4 < 2 { [20, 40, 220, 255] } else { [230, 230, 230, 255] }).collect();
        let back = yuv_of(4, 4, &dots).picture(0, 1, false);
        let worst = dots.iter().zip(&back.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 6, "off by {worst}");
        assert_eq!(fitted(3840, 2160, LONGEST_SCREEN), (1280, 720));
        assert_eq!(fitted(1080, 1920, LONGEST_SCREEN), (720, 1280));
        unsafe {
            let screen = Screen::new().unwrap();
            if let Some(copy) = screen.copy() {
                assert_eq!((copy.width, copy.height), screen.size);
            }
        }
    }

    #[test]
    fn several_people_are_unpacked_apart() {
        let (send, receive) = std::sync::mpsc::channel::<(Option<String>, Received)>();
        let (tell, told) = std::sync::mpsc::channel();
        watch_each(
            move || receive.recv().ok(),
            move |who, picture| {
                let _ = tell.send((who, picture.width));
            },
            || {},
        )
        .unwrap();
        in_com(|| {
            for (who, width, height) in [("a", 640, 360), ("b", 320, 240)] {
                let mut encoder = Encoder::new(width, height, BITRATES[0]).unwrap();
                for count in 0..6u32 {
                    let time = Duration::from_millis(u64::from(count) * 1_000 / 15);
                    let data = encoder.encode(&pattern(width, height, count), time, false).unwrap().unwrap();
                    send.send((Some(who.into()), Received { data, turns: 0 })).unwrap();
                }
            }
        });
        drop(send);
        let seen: Vec<_> = told.iter().collect();
        for one in [(Some("a".to_owned()), 640), (Some("b".to_owned()), 320)] {
            assert!(seen.contains(&one), "{seen:?}");
        }
    }

    #[test]
    fn a_phone_held_upright_is_shown_upright() {
        assert_eq!([0, 1, 2, 3].map(|sent| upright(sent, 0)), [0, 3, 2, 1]);
        assert_eq!((upright(3, 1), upright(1, 2), upright(0, 7)), (2, 1, 3));
        // The sensor lies on its side: what was at the top is at its left.
        let picture = Yuv { width: 4, height: 2, data: vec![235, 16, 16, 16, 235, 16, 16, 16, 128, 128, 128, 128] };
        let shown = picture.picture(upright(3, 0), 1, false);
        assert_eq!((shown.width, shown.height), (2, 4));
        let bright: Vec<_> = shown.data.as_chunks::<4>().0.iter().map(|pixel| *pixel == [255; 4]).collect();
        assert_eq!(bright, [true, true, false, false, false, false, false, false], "the top is at the top");
    }

    #[test]
    fn a_picture_is_turned_and_coloured_right() {
        // Two by two: bright top left, the rest dark, no colour.
        let picture = Yuv { width: 2, height: 2, data: vec![235, 16, 16, 16, 128, 128] };
        let bright = |turns, mirror| {
            let shown = picture.picture(turns, 1, mirror);
            shown.data.as_chunks::<4>().0.iter().position(|pixel| *pixel == [255; 4]).unwrap()
        };
        assert_eq!([0, 1, 2, 3].map(|turns| bright(turns, false)), [0, 1, 3, 2], "clockwise");
        assert_eq!(bright(0, true), 1);
        let red = Yuv { width: 2, height: 2, data: vec![81, 81, 81, 81, 90, 240] }.picture(0, 1, false);
        assert!(red.data[2] > 240 && red.data[0] < 15 && red.data[1] < 15, "{:?}", &red.data[..4]);
    }

    #[test]
    fn a_camera_mode_is_chosen_for_a_call() {
        let modes = [(1920, 1080, 30), (1280, 720, 30), (640, 480, 30), (640, 480, 5), (320, 240, 30)];
        let best = modes.iter().min_by_key(|(width, height, rate)| unfit(*width, *height, *rate)).unwrap();
        assert_eq!(*best, (640, 480, 30));
        assert_eq!((sent_size(1920, 1080), sent_size(640, 480), sent_size(320, 240)), ((640, 360), (640, 480), (320, 240)));
    }

    #[test]
    fn a_weak_line_gets_less_and_a_good_one_slowly_more() {
        let mut quality = Quality::new();
        assert_eq!(quality.heard(100), Some(BITRATES[3]));
        assert_eq!(quality.heard(30), Some(BITRATES[4]));
        assert_eq!(quality.heard(200), None, "never below the last");
        assert!((0..5).all(|_| quality.heard(0).is_none()));
        assert_eq!(quality.heard(0), Some(BITRATES[3]));
        assert_eq!(quality.heard(10), None);
    }
}

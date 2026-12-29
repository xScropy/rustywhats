//! Reads videos and makes ones WhatsApp can play, with Windows' own codecs.

use std::path::Path;

use crate::sticker::{Picture, shrink};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface, Result};

const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const FIRST_AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
/// Longest side of a converted video, enough for a phone.
pub const LONGEST: u32 = 1280;
/// Side of a round video, as WhatsApp makes them.
const ROUND: u32 = 480;
/// Media Foundation counts time in these.
const TICKS: f64 = 1e7;

/// Keeps Media Foundation running while it lives.
pub struct Session;

impl Session {
    pub fn start() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)? };
        Ok(Self)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

/// One picture from a video, as BGRA rows from top to bottom.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Details {
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    /// Already in the form phones play: H.264 with AAC or no sound, in MP4.
    pub is_ready: bool,
    pub frame: Frame,
}

/// Which part of a video to make anew, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// In seconds.
    pub from: f64,
    pub to: f64,
    pub longest: u32,
    pub sound: bool,
}

impl Cut {
    pub fn whole(details: &Details) -> Self {
        Self { from: 0.0, to: details.seconds, longest: LONGEST, sound: true }
    }

    fn is_part(&self, seconds: f64) -> bool {
        self.from > 0.05 || self.to < seconds - 0.05
    }
}

/// Reads a video's length, size and a picture from near its start.
pub fn inspect(path: &Path) -> Result<Details> {
    unsafe {
        let attributes = attributes(1)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
        let native = reader.GetNativeMediaType(FIRST_VIDEO, 0)?;
        let sound = reader.GetNativeMediaType(FIRST_AUDIO, 0).ok();
        let sound_is_ready = match &sound {
            Some(sound) => sound.GetGUID(&MF_MT_SUBTYPE)? == MFAudioFormat_AAC,
            None => true,
        };
        let is_mp4 = path.extension().is_some_and(|ending| {
            ending.eq_ignore_ascii_case("mp4") || ending.eq_ignore_ascii_case("m4v")
        });
        let is_ready = is_mp4 && sound_is_ready && native.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_H264;
        let shown = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let turn = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);

        let duration = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let seconds = u64::try_from(&duration).unwrap_or(0) as f64 / 1e7;

        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(FIRST_VIDEO, true)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(FIRST_VIDEO, None, &wanted)?;
        // The very first picture is often black.
        if seconds > 2.0 {
            let _ = reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((seconds * 1e6) as i64));
        }
        let frame = rotate(crop(read_frame(&reader)?.1, (shown >> 32) as u32, shown as u32), turn);
        Ok(Details { seconds, width: frame.width, height: frame.height, has_audio: sound.is_some(), is_ready, frame })
    }
}

unsafe fn attributes(count: u32) -> Result<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&mut attributes, count)? };
    attributes.ok_or_else(windows::core::Error::empty)
}

/// The next picture and its time.
unsafe fn read_frame(reader: &IMFSourceReader) -> Result<(i64, Frame)> {
    unsafe {
        let (time, sample) = loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            if let Some(sample) = sample {
                break (time, sample);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Err(MF_E_END_OF_STREAM.into());
            }
        };
        Ok((time, picture_of(reader, &sample)?))
    }
}

unsafe fn picture_of(reader: &IMFSourceReader, sample: &IMFSample) -> Result<Frame> {
    unsafe {
        // Read after the first sample: decoders correct the size with it.
        let kind = reader.GetCurrentMediaType(FIRST_VIDEO)?;
        let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as u32, size as u32);
        let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(width as i32 * 4, |stride| stride as i32);
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut place, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut place, None, Some(&mut length))?;
        let rows = std::slice::from_raw_parts(place, length as usize);
        let step = stride.unsigned_abs() as usize;
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for row in 0..height as usize {
            let row = if stride < 0 { height as usize - 1 - row } else { row };
            match rows.get(row * step..row * step + width as usize * 4) {
                Some(row) => data.extend_from_slice(row),
                None => break,
            }
        }
        buffer.Unlock()?;
        if data.len() != width as usize * height as usize * 4 || data.is_empty() {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        }
        // The fourth byte is unused in this format, not transparency.
        data.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
        Ok(Frame { width, height, data })
    }
}

/// Decoders work in blocks of 16 and may return a few rows too many.
fn crop(frame: Frame, width: u32, height: u32) -> Frame {
    let (width, height) = (width.clamp(1, frame.width), height.clamp(1, frame.height));
    if (width, height) == (frame.width, frame.height) {
        return frame;
    }
    let row = frame.width as usize * 4;
    let rows = frame.data.chunks_exact(row).take(height as usize);
    let data = rows.flat_map(|line| &line[..width as usize * 4]).copied().collect();
    Frame { width, height, data }
}

/// Phones film sideways and note how far to turn the picture back.
fn rotate(frame: Frame, degrees: u32) -> Frame {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let turned = degrees == 90 || degrees == 270;
    if !turned && degrees != 180 {
        return frame;
    }
    let (new_width, new_height) = if turned { (height, width) } else { (width, height) };
    let mut data = Vec::with_capacity(frame.data.len());
    for y in 0..new_height {
        for x in 0..new_width {
            // The noted angle is counter-clockwise, so turn the other way.
            let (from_x, from_y) = match degrees {
                90 => (width - 1 - y, x),
                270 => (y, height - 1 - x),
                _ => (width - 1 - x, height - 1 - y),
            };
            let at = (from_y * width + from_x) * 4;
            data.extend_from_slice(&frame.data[at..at + 4]);
        }
    }
    Frame { width: new_width as u32, height: new_height as u32, data }
}

/// Writes an MP4 that every phone can play. Takes a while for long videos.
pub fn convert(from: &Path, to: &Path, details: &Details, cut: &Cut) -> Result<()> {
    unsafe {
        let resolver = MFCreateSourceResolver()?;
        let (mut kind, mut object) = (MF_OBJECT_INVALID, None);
        let flags = MF_RESOLUTION_MEDIASOURCE.0 as u32;
        resolver.CreateObjectFromURL(&HSTRING::from(from), flags, None, &mut kind, &mut object)?;
        let source: IMFMediaSource = object.ok_or_else(windows::core::Error::empty)?.cast()?;
        let result = profile(details, cut).and_then(|profile| {
            let topology = MFCreateTranscodeTopology(&source, &HSTRING::from(to), &profile)?;
            if cut.is_part(details.seconds) {
                let nodes = topology.GetSourceNodeCollection()?;
                for at in 0..nodes.GetElementCount()? {
                    let node: IMFTopologyNode = nodes.GetElement(at)?.cast()?;
                    node.SetUINT64(&MF_TOPONODE_MEDIASTART, (cut.from * TICKS) as u64)?;
                    node.SetUINT64(&MF_TOPONODE_MEDIASTOP, (cut.to * TICKS) as u64)?;
                }
            }
            run(&topology)
        });
        let _ = source.Shutdown();
        if result.is_err() {
            let _ = std::fs::remove_file(to);
        }
        result
    }
}

unsafe fn profile(details: &Details, cut: &Cut) -> Result<IMFTranscodeProfile> {
    unsafe {
        let profile = MFCreateTranscodeProfile()?;
        let (width, height) = fitted(details.width, details.height, cut.longest);
        let video = attributes(5)?;
        video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        video.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
        video.SetUINT64(&MF_MT_FRAME_RATE, 30 << 32 | 1)?;
        video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // About 2 Mbit/s at 1280x720, less for smaller pictures.
        video.SetUINT32(&MF_MT_AVG_BITRATE, (width * height * 2).clamp(400_000, 2_500_000))?;
        profile.SetVideoAttributes(&video)?;
        if details.has_audio && cut.sound {
            let audio = attributes(6)?;
            audio.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            audio.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
            audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            audio.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)?;
            audio.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 1)?;
            profile.SetAudioAttributes(&audio)?;
        }
        let container = attributes(1)?;
        container.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        profile.SetContainerAttributes(&container)?;
        Ok(profile)
    }
}

/// H.264 needs even sides.
fn fitted(width: u32, height: u32, most: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    let side = |length: u32| match longest > most {
        true => ((length as u64 * most as u64 / longest as u64) as u32).max(2) & !1,
        false => length.max(2) & !1,
    };
    (side(width), side(height))
}

#[allow(non_upper_case_globals)]
unsafe fn run(topology: &IMFTopology) -> Result<()> {
    unsafe {
        let session = MFCreateMediaSession(None)?;
        session.SetTopology(0, topology)?;
        let mut result = Ok(());
        loop {
            let event = session.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))?;
            if let Err(error) = event.GetStatus()?.ok() {
                result = Err(error);
                session.Close()?;
            }
            match MF_EVENT_TYPE(event.GetType()? as i32) {
                MESessionTopologyStatus => {
                    let status = event.GetUINT32(&MF_EVENT_TOPOLOGY_STATUS)?;
                    if status == MF_TOPOSTATUS_READY.0 as u32 {
                        session.Start(&GUID::zeroed(), &PROPVARIANT::default())?;
                    }
                }
                MESessionEnded => session.Close()?,
                MESessionClosed => break,
                _ => {}
            }
        }
        let _ = session.Shutdown();
        result
    }
}

/// Opens a video to read its pictures one by one.
struct Pictures {
    reader: IMFSourceReader,
    shown: (u32, u32),
    turn: u32,
}

impl Pictures {
    fn open(path: &Path, from: f64) -> Result<Self> {
        unsafe {
            let attributes = attributes(1)?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
            let native = reader.GetNativeMediaType(FIRST_VIDEO, 0)?;
            let shown = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let turn = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(FIRST_VIDEO, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(FIRST_VIDEO, None, &wanted)?;
            if from > 0.0 {
                // A moment past the end is refused; reading then goes there.
                let _ = reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((from * TICKS) as i64));
            }
            Ok(Self { reader, shown: ((shown >> 32) as u32, shown as u32), turn })
        }
    }

    fn upright(&self, frame: Frame) -> Frame {
        rotate(crop(frame, self.shown.0, self.shown.1), self.turn)
    }

    /// The next picture and its time in seconds; nothing at the end.
    fn next(&self) -> Option<(f64, Frame)> {
        let (time, frame) = unsafe { read_frame(&self.reader) }.ok()?;
        Some((time as f64 / TICKS, self.upright(frame)))
    }
}

/// The picture shown at this moment, no side longer than `longest`.
pub fn frame_at(path: &Path, seconds: f64, longest: u32) -> Result<Frame> {
    let pictures = Pictures::open(path, seconds)?;
    let mut last = None;
    // Reading starts at the full picture before that moment.
    while let Some((time, frame)) = pictures.next() {
        let is_there = time >= seconds - 0.02;
        last = Some(frame);
        if is_there {
            break;
        }
    }
    let Frame { width, height, data } = last.ok_or_else(windows::core::Error::empty)?;
    let Picture { width, height, data } = shrink(Picture { width, height, data }, longest);
    Ok(Frame { width, height, data })
}

/// Pictures of a part of a video, `rate` for each second.
pub fn frames(path: &Path, from: f64, to: f64, rate: f64, longest: u32) -> Result<Vec<Picture>> {
    let pictures = Pictures::open(path, from)?;
    let mut found = Vec::new();
    while let Some((time, Frame { width, height, data })) = pictures.next() {
        if time >= to {
            break;
        }
        // One film picture may stand for several, or none.
        while found.len() as f64 / rate + from <= time + 0.001 && found.len() < ((to - from) * rate).ceil() as usize {
            if time < from - 0.02 {
                break;
            }
            found.push(shrink(Picture { width, height, data: data.clone() }, longest));
        }
    }
    if found.is_empty() { Err(windows::core::Error::empty()) } else { Ok(found) }
}

/// Makes a round video: the middle square, as small as WhatsApp's own.
pub fn round(from: &Path, to: &Path, details: &Details, cut: &Cut) -> Result<()> {
    let made = unsafe { make_round(from, to, details, cut) };
    if made.is_err() {
        let _ = std::fs::remove_file(to);
    }
    made
}

unsafe fn make_round(from: &Path, to: &Path, details: &Details, cut: &Cut) -> Result<()> {
    let side = ROUND.min(details.width.min(details.height)).max(64) & !1;
    let sound = if details.has_audio && cut.sound { Some(Sound::open(from, cut.from)?) } else { None };
    let writer = Writer::new(to, side, side, sound.as_ref().map(|sound| &sound.kind))?;
    let pictures = Pictures::open(from, cut.from)?;
    let mut heard = sound.as_ref().and_then(Sound::next);
    let mut last = -1.0;
    while let Some((time, frame)) = pictures.next() {
        if time >= cut.to {
            break;
        }
        // Thirty a second are enough, and nothing from before the cut.
        if time < cut.from - 0.02 || time - last < 0.03 {
            continue;
        }
        last = time;
        // Sound and pictures must reach the file side by side.
        while let Some((at, sample)) = heard.take_if(|(at, _)| *at <= time) {
            if at >= cut.from {
                writer.sound(&sample, at - cut.from)?;
            }
            heard = sound.as_ref().and_then(Sound::next);
        }
        writer.picture(&square(frame, side), (time - cut.from).max(0.0), 1.0 / 30.0)?;
    }
    while let Some((at, sample)) = heard.take_if(|(at, _)| *at < cut.to) {
        writer.sound(&sample, (at - cut.from).max(0.0))?;
        heard = sound.as_ref().and_then(Sound::next);
    }
    if last < 0.0 { Err(windows::core::Error::empty()) } else { writer.finish() }
}

/// The middle square of a picture, `side` wide.
fn square(frame: Frame, side: u32) -> Vec<u8> {
    let least = frame.width.min(frame.height);
    let (left, top) = ((frame.width - least) / 2, (frame.height - least) / 2);
    let row = |y: u32| {
        let at = ((y + top) * frame.width + left) as usize * 4;
        &frame.data[at..at + least as usize * 4]
    };
    let data = (0..least).flat_map(row).copied().collect();
    let small = shrink(Picture { width: least, height: least, data }, side);
    small.data
}

/// The sound of a video, unpacked.
struct Sound {
    reader: IMFSourceReader,
    kind: IMFMediaType,
}

impl Sound {
    fn open(path: &Path, from: f64) -> Result<Self> {
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(FIRST_AUDIO, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            wanted.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            reader.SetCurrentMediaType(FIRST_AUDIO, None, &wanted)?;
            if from > 0.0 {
                reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((from * TICKS) as i64))?;
            }
            let kind = reader.GetCurrentMediaType(FIRST_AUDIO)?;
            Ok(Self { reader, kind })
        }
    }

    fn next(&self) -> Option<(f64, IMFSample)> {
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            unsafe { self.reader.ReadSample(FIRST_AUDIO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)) }.ok()?;
            if let Some(sample) = sample {
                return Some((time as f64 / TICKS, sample));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return None;
            }
        }
    }
}

/// Writes an MP4 from single pictures, and sound if there is any.
pub struct Writer {
    writer: IMFSinkWriter,
    pictures: u32,
    sound: Option<u32>,
}

impl Writer {
    /// Both sides must be even.
    pub fn new(path: &Path, width: u32, height: u32, sound: Option<&IMFMediaType>) -> Result<Self> {
        unsafe {
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
            let kind = |subtype: &GUID| -> Result<IMFMediaType> {
                let kind = MFCreateMediaType()?;
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                kind.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
                kind.SetUINT64(&MF_MT_FRAME_RATE, 30 << 32 | 1)?;
                kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
                Ok(kind)
            };
            let output = kind(&MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, (width * height * 3).clamp(300_000, 2_500_000))?;
            let pictures = writer.AddStream(&output)?;
            let input = kind(&MFVideoFormat_RGB32)?;
            // Rows come from top to bottom, which is not what Windows expects.
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
            writer.SetInputMediaType(pictures, &input, None)?;
            let sound = match sound {
                Some(input) => {
                    let output = MFCreateMediaType()?;
                    output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    output.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                    output.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    for name in [&MF_MT_AUDIO_SAMPLES_PER_SECOND, &MF_MT_AUDIO_NUM_CHANNELS] {
                        output.SetUINT32(name, input.GetUINT32(name)?)?;
                    }
                    output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 12_000)?;
                    let sound = writer.AddStream(&output)?;
                    writer.SetInputMediaType(sound, input, None)?;
                    Some(sound)
                }
                None => None,
            };
            writer.BeginWriting()?;
            Ok(Self { writer, pictures, sound })
        }
    }

    /// `data` is BGRA rows from top to bottom; times are in seconds.
    pub fn picture(&self, data: &[u8], at: f64, lasts: f64) -> Result<()> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None)?;
            place.copy_from_nonoverlapping(data.as_ptr(), data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime((at * TICKS) as i64)?;
            sample.SetSampleDuration((lasts * TICKS) as i64)?;
            self.writer.WriteSample(self.pictures, &sample)
        }
    }

    pub fn sound(&self, sample: &IMFSample, at: f64) -> Result<()> {
        let Some(sound) = self.sound else { return Ok(()) };
        unsafe {
            sample.SetSampleTime((at * TICKS) as i64)?;
            self.writer.WriteSample(sound, sample)
        }
    }

    pub fn finish(self) -> Result<()> {
        unsafe { self.writer.Finalize() }
    }
}

/// Writes a short made-up video, for tests.
#[doc(hidden)]
pub fn write_sample(path: &Path, width: u32, height: u32, frames: u32) -> Result<()> {
    unsafe {
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
        let kind = |subtype: &GUID| -> Result<IMFMediaType> {
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            kind.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
            kind.SetUINT64(&MF_MT_FRAME_RATE, 30 << 32 | 1)?;
            kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
            Ok(kind)
        };
        let is_wmv = path.extension().is_some_and(|ending| ending == "wmv");
        let output = kind(if is_wmv { &MFVideoFormat_WMV3 } else { &MFVideoFormat_H264 })?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000)?;
        let stream = writer.AddStream(&output)?;
        writer.SetInputMediaType(stream, &kind(&MFVideoFormat_RGB32)?, None)?;
        writer.BeginWriting()?;
        for index in 0..frames {
            let size = width * height * 4;
            let buffer = MFCreateMemoryBuffer(size)?;
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None)?;
            let pixels = std::slice::from_raw_parts_mut(place, size as usize);
            for (at, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                // Red on the left, blue on the right.
                let left = (at as u32 % width) < width / 2;
                pixel.copy_from_slice(if left { &[0, 0, 220, 255] } else { &[220, 0, 0, 255] });
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(size)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(index as i64 * 333_333)?;
            sample.SetSampleDuration(333_333)?;
            writer.WriteSample(stream, &sample)?;
        }
        writer.Finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideways_pictures_are_turned_upright() {
        // Two pixels wide, one high: A then B.
        let frame = || Frame { width: 2, height: 1, data: vec![1, 1, 1, 1, 2, 2, 2, 2] };
        let first = |frame: &Frame| (frame.width, frame.height, frame.data[0]);
        assert_eq!(first(&rotate(frame(), 0)), (2, 1, 1));
        assert_eq!(first(&rotate(frame(), 180)), (2, 1, 2));
        assert_eq!(first(&rotate(frame(), 90)), (1, 2, 2));
        assert_eq!(first(&rotate(frame(), 270)), (1, 2, 1));
    }

    #[test]
    fn extra_rows_and_columns_are_cut_off() {
        let frame = Frame { width: 3, height: 2, data: (0..24).collect() };
        let cut = crop(frame, 2, 1);
        assert_eq!((cut.width, cut.height, cut.data), (2, 1, (0..8).collect()));
    }

    #[test]
    fn converted_sides_are_even_and_not_larger() {
        assert_eq!(fitted(1920, 1080, LONGEST), (1280, 720));
        assert_eq!(fitted(1080, 1920, LONGEST), (720, 1280));
        assert_eq!(fitted(641, 359, LONGEST), (640, 358));
    }
}

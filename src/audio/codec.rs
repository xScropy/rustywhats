//! Opus sound in an Ogg file, the format of WhatsApp voice notes.

use std::io::{self, Read, Seek, Write};

use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use unsafe_libopus::*;

use super::RATE;

/// 20 ms, the length Opus handles best.
pub const FRAME: usize = RATE as usize / 50;
/// Generous for one voice: phones use about half of this.
const BITRATE: i32 = 40_000;
const LARGEST_PACKET: usize = 1_500;
/// The longest packet Opus allows, 120 ms.
const LARGEST_FRAME: usize = RATE as usize * 120 / 1_000;
const FRAMES_PER_PAGE: u64 = 50;
const SERIAL: u32 = 1;
const VENDOR: &[u8] = b"RustyWhats";

struct Encoder(*mut OpusEncoder);
// The pointer is owned by this value alone and Opus keeps no thread state.
unsafe impl Send for Encoder {}

impl Encoder {
    fn new() -> io::Result<Self> {
        let mut error = 0;
        unsafe {
            // "Audio" keeps the voice natural; "VoIP" would filter it.
            let state = opus_encoder_create(RATE as i32, 1, OPUS_APPLICATION_AUDIO, &mut error);
            if state.is_null() || error != OPUS_OK {
                return Err(io::Error::other(format!("Opus encoder: {error}")));
            }
            let encoder = Self(state);
            for (request, value) in [
                (OPUS_SET_BITRATE_REQUEST, BITRATE),
                (OPUS_SET_VBR_REQUEST, 1),
                (OPUS_SET_COMPLEXITY_REQUEST, 8),
                (OPUS_SET_SIGNAL_REQUEST, OPUS_SIGNAL_VOICE),
            ] {
                if opus_encoder_ctl!(state, request, value) != OPUS_OK {
                    return Err(io::Error::other(format!("Opus setting {request}")));
                }
            }
            Ok(encoder)
        }
    }

    /// Samples of delay the encoder adds, which players must skip.
    fn delay(&self) -> u16 {
        let mut delay = 0i32;
        let result = unsafe { opus_encoder_ctl!(self.0, OPUS_GET_LOOKAHEAD_REQUEST, &mut delay) };
        if result == OPUS_OK { delay as u16 } else { 312 }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.0) };
    }
}

/// Encodes to a file while recording, so little is held in memory and a crash
/// leaves everything up to the last second on disk.
pub struct VoiceWriter<W: Write> {
    encoder: Encoder,
    packets: PacketWriter<'static, W>,
    delay: u64,
    samples: u64,
    frames: u64,
    peaks: Vec<u16>,
    held: Option<Vec<u8>>,
}

pub struct Finished<W> {
    pub file: W,
    pub samples: u64,
    /// 64 loudness steps from 0 to 100, drawn as the wave in the chat.
    pub waveform: Vec<u8>,
}

impl<W: Write> VoiceWriter<W> {
    pub fn new(file: W) -> io::Result<Self> {
        let encoder = Encoder::new()?;
        let delay = encoder.delay();
        let mut packets = PacketWriter::new(file);
        let mut head = b"OpusHead\x01\x01".to_vec();
        head.extend(delay.to_le_bytes());
        head.extend(RATE.to_le_bytes());
        head.extend([0, 0, 0]);
        packets.write_packet(head, SERIAL, PacketWriteEndInfo::EndPage, 0)?;
        let mut tags = b"OpusTags".to_vec();
        // A wrong length here makes phones refuse the whole file.
        tags.extend((VENDOR.len() as u32).to_le_bytes());
        tags.extend(VENDOR);
        tags.extend(0u32.to_le_bytes());
        packets.write_packet(tags, SERIAL, PacketWriteEndInfo::EndPage, 0)?;
        Ok(Self { encoder, packets, delay: delay.into(), samples: 0, frames: 0, peaks: Vec::new(), held: None })
    }

    pub fn write(&mut self, frame: &[i16; FRAME]) -> io::Result<()> {
        self.write_held(false)?;
        let mut packet = vec![0; LARGEST_PACKET];
        let length = unsafe {
            opus_encode(self.encoder.0, frame.as_ptr(), FRAME as i32, packet.as_mut_ptr(), LARGEST_PACKET as i32)
        };
        if length < 0 {
            return Err(io::Error::other(format!("Opus encoding: {length}")));
        }
        packet.truncate(length as usize);
        // One packet waits, because the last one must be marked as the last.
        self.held = Some(packet);
        self.frames += 1;
        self.samples += FRAME as u64;
        self.peaks.push(frame.iter().map(|sample| sample.unsigned_abs()).max().unwrap_or(0));
        Ok(())
    }

    fn write_held(&mut self, last: bool) -> io::Result<()> {
        let Some(packet) = self.held.take() else { return Ok(()) };
        let end = match last {
            true => PacketWriteEndInfo::EndStream,
            false if self.frames.is_multiple_of(FRAMES_PER_PAGE) => PacketWriteEndInfo::EndPage,
            false => PacketWriteEndInfo::NormalPacket,
        };
        // Pages count the sound they hold; only the end says how much of the
        // last one is real, counted from after the encoder's delay.
        let position = if last { self.delay + self.samples } else { self.samples };
        self.packets.write_packet(packet, SERIAL, end, position)
    }

    pub fn finish(mut self) -> io::Result<Finished<W>> {
        // Silence that pushes the final words out of the encoder's delay.
        let samples = self.samples;
        self.write(&[0; FRAME])?;
        self.samples = samples;
        self.write_held(true)?;
        self.peaks.pop();
        let waveform = waveform(&self.peaks);
        let mut file = self.packets.into_inner();
        file.flush()?;
        Ok(Finished { file, samples, waveform })
    }
}

fn waveform(peaks: &[u16]) -> Vec<u8> {
    const STEPS: usize = 64;
    let loudest = peaks.iter().copied().max().unwrap_or(0).max(1) as f32;
    (0..STEPS)
        .map(|step| {
            let from = step * peaks.len() / STEPS;
            let to = ((step + 1) * peaks.len() / STEPS).max(from + 1).min(peaks.len());
            let peak = peaks.get(from..to).and_then(|part| part.iter().max()).copied().unwrap_or(0);
            (peak as f32 / loudest * 100.0) as u8
        })
        .collect()
}

/// Writes a part of a voice note as a file of its own; the places are parts
/// of its length, from 0 to 1.
pub fn cut<R: Read + Seek, W: Write>(file: R, to: W, from: f32, until: f32) -> io::Result<Finished<W>> {
    let samples = decode(file)?;
    let at = |part: f32| ((part.clamp(0.0, 1.0) * samples.len() as f32) as usize).min(samples.len());
    let kept = samples.get(at(from)..at(until)).filter(|kept| !kept.is_empty());
    let kept = kept.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "nothing is left"))?;
    let mut writer = VoiceWriter::new(to)?;
    for part in kept.chunks(FRAME) {
        let mut frame = [0; FRAME];
        frame[..part.len()].copy_from_slice(part);
        writer.write(&frame)?;
    }
    writer.finish()
}

/// Version 0.1.0 wrote a wrong length into its voice notes, which phones then
/// refused to play. Returns the file put right, or nothing if it is fine.
pub fn repaired(mut file: Vec<u8>) -> Option<Vec<u8>> {
    // The first page holds the 19 bytes of the head, the second the tags.
    const PAGE: usize = 28 + 19;
    const TAGS: usize = PAGE + 28;
    const WRONG: &[u8] = b"OpusTags\x06\0\0\0RustyWhats\0\0\0\0";
    let end = TAGS + WRONG.len();
    if !file.get(PAGE..)?.starts_with(b"OggS") || file.get(TAGS..end)? != WRONG {
        return None;
    }
    file[TAGS + 8] = VENDOR.len() as u8;
    file[PAGE + 22..PAGE + 26].fill(0);
    let sum = file[PAGE..end].iter().fold(0u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte) << 24, |sum, _| if sum >> 31 == 1 { sum << 1 ^ 0x04C1_1DB7 } else { sum << 1 })
    });
    file[PAGE + 22..PAGE + 26].copy_from_slice(&sum.to_le_bytes());
    Some(file)
}

/// Decodes a whole voice note to mono samples at [`RATE`].
pub fn decode<R: Read + Seek>(file: R) -> io::Result<Vec<i16>> {
    struct Decoder(*mut OpusDecoder);
    impl Drop for Decoder {
        fn drop(&mut self) {
            unsafe { opus_decoder_destroy(self.0) };
        }
    }
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    let mut packets = PacketReader::new(file);
    let mut next = || packets.read_packet().map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
    let head = next()?.ok_or_else(|| bad("empty file"))?.data;
    if head.len() < 19 || !head.starts_with(b"OpusHead") {
        return Err(bad("not a voice note"));
    }
    let skip = u16::from_le_bytes([head[10], head[11]]) as usize;
    next()?;
    let mut error = 0;
    // Opus mixes stereo down itself when asked for one channel.
    let decoder = Decoder(unsafe { opus_decoder_create(RATE as i32, 1, &mut error) });
    if decoder.0.is_null() || error != OPUS_OK {
        return Err(io::Error::other(format!("Opus decoder: {error}")));
    }
    let mut samples = Vec::new();
    let mut end = 0;
    while let Some(packet) = next()? {
        let start = samples.len();
        samples.resize(start + LARGEST_FRAME, 0);
        let count = unsafe {
            opus_decode(
                decoder.0,
                packet.data.as_ptr(),
                packet.data.len() as i32,
                samples[start..].as_mut_ptr(),
                LARGEST_FRAME as i32,
                0,
            )
        };
        if count < 0 {
            return Err(bad("damaged sound"));
        }
        samples.truncate(start + count as usize);
        end = packet.absgp_page() as usize;
    }
    if end > skip {
        samples.truncate(end);
    }
    samples.drain(..skip.min(samples.len()));
    Ok(samples)
}

//! Records generated sound; no microphone is used.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustywhats::audio::RATE;
use rustywhats::audio::codec::{FRAME, VoiceWriter, cut, decode, repaired};
use rustywhats::audio::recorder::{Health, Recorder, Source};
use rustywhats::audio::ring::Writer;

/// A voice-like tone that never falls silent, so any gap shows.
fn voice(at: usize) -> i16 {
    let t = at as f32 / RATE as f32;
    let pitch = 2.0 * std::f32::consts::PI * 150.0 * t;
    ((pitch.sin() + 0.6 * (2.0 * pitch).sin() + 0.4 * (5.0 * pitch).sin()) * 6_000.0) as i16
}

fn loudness(samples: &[i16]) -> f32 {
    (samples.iter().map(|s| (*s as f32).powi(2)).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Lowest loudness of any 10 ms, compared with the average.
fn weakest_moment(samples: &[i16]) -> f32 {
    let average = loudness(samples);
    samples.as_chunks::<480>().0.iter().map(|part| loudness(part) / average).fold(f32::MAX, f32::min)
}

struct Generator {
    seconds: f32,
}

impl Source for Generator {
    fn run(self, ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), _: &Health) -> Result<(), String> {
        let (started, mut sent) = (Instant::now(), 0);
        ready();
        while !stop.load(Ordering::Acquire) && (sent as f32) < self.seconds * RATE as f32 {
            let due = (started.elapsed().as_secs_f32() * RATE as f32) as usize;
            let block: Vec<i16> = (sent..due).map(voice).collect();
            ring.push(&block);
            sent = due;
            std::thread::sleep(Duration::from_millis(10));
        }
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

struct Broken;

impl Source for Broken {
    fn run(self, _: &Writer, _: &AtomicBool, _: &mut dyn FnMut(), _: &Health) -> Result<(), String> {
        Err("No microphone was found.".into())
    }
}

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("rustywhats-{}-{name}.ogg", std::process::id()))
}

#[test]
fn sound_keeps_its_length_pitch_and_loudness() {
    let mut writer = VoiceWriter::new(Cursor::new(Vec::new())).unwrap();
    for start in (0..RATE as usize * 3).step_by(FRAME) {
        writer.write(&std::array::from_fn(|at| voice(start + at))).unwrap();
    }
    let done = writer.finish().unwrap();
    assert_eq!((done.samples, done.waveform.len()), (RATE as u64 * 3, 64));
    let heard = decode(Cursor::new(done.file.into_inner())).unwrap();
    assert_eq!(heard.len(), RATE as usize * 3);
    let original: Vec<i16> = (0..heard.len()).map(voice).collect();
    // The same instant must line up, which checks the encoder delay as well.
    let middle = RATE as usize..RATE as usize * 2;
    let error: Vec<i16> =
        middle.clone().map(|at| (heard[at] as i32 - original[at] as i32).clamp(-32768, 32767) as i16).collect();
    let ratio = loudness(&error) / loudness(&original[middle]);
    assert!(ratio < 0.15, "error is {ratio} of the signal");
}

/// Phones read these parts strictly, unlike the player here.
#[test]
fn the_file_follows_the_format_exactly() {
    let mut writer = VoiceWriter::new(Cursor::new(Vec::new())).unwrap();
    for start in (0..RATE as usize * 3).step_by(FRAME) {
        writer.write(&std::array::from_fn(|at| voice(start + at))).unwrap();
    }
    let mut packets = ogg::PacketReader::new(Cursor::new(writer.finish().unwrap().file.into_inner()));
    let head = packets.read_packet().unwrap().unwrap().data;
    assert_eq!((head.len(), &head[..8]), (19, &b"OpusHead"[..]));
    let delay = u16::from_le_bytes([head[10], head[11]]) as u64;

    let tags = packets.read_packet().unwrap().unwrap().data;
    let number = |at: usize| u32::from_le_bytes(tags[at..at + 4].try_into().unwrap()) as usize;
    let vendor = number(8);
    assert_eq!((&tags[..8], &tags[12..12 + vendor]), (&b"OpusTags"[..], &b"RustyWhats"[..]));
    assert_eq!((number(12 + vendor), tags.len()), (0, 16 + vendor), "no comments, and nothing after them");

    let (mut held, mut end) = (0, 0);
    while let Some(packet) = packets.read_packet().unwrap() {
        held += FRAME as u64;
        end = packet.absgp_page();
        if packet.last_in_page() && !packet.last_in_stream() {
            assert_eq!(end, held);
        }
    }
    assert_eq!(end, RATE as u64 * 3 + delay);
    assert!(end <= held);
}

#[test]
fn a_recording_has_no_gaps_and_keeps_its_end() {
    let path = path("clean");
    let recorder = Recorder::start(&path, Generator { seconds: 1.5 }).unwrap();
    std::thread::sleep(Duration::from_millis(1_700));
    assert!(recorder.level() > 0.1 && recorder.seconds() > 1.0);
    let recording = recorder.finish().unwrap();
    assert!(recording.pinned);
    assert_eq!((recording.gaps, recording.dropped), (0, 0));
    let heard = decode(std::fs::File::open(&path).unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!((1.48..1.56).contains(&recording.seconds), "{}", recording.seconds);
    let spoken = &heard[480..RATE as usize * 148 / 100];
    assert!(weakest_moment(spoken) > 0.6, "{}", weakest_moment(spoken));
}

#[test]
fn a_part_can_be_cut_out() {
    let mut writer = VoiceWriter::new(Cursor::new(Vec::new())).unwrap();
    // Loud only in the second of four seconds.
    for start in (0..RATE as usize * 4).step_by(FRAME) {
        let loud = (RATE as usize..RATE as usize * 2).contains(&start);
        writer.write(&std::array::from_fn(|at| if loud { voice(start + at) } else { 0 })).unwrap();
    }
    let whole = writer.finish().unwrap().file.into_inner();
    let part = cut(Cursor::new(&whole), Cursor::new(Vec::new()), 0.25, 0.5).unwrap();
    let heard = decode(Cursor::new(part.file.into_inner())).unwrap();
    assert_eq!((part.samples, heard.len(), part.waveform.len()), (RATE as u64, RATE as usize, 64));
    assert!(weakest_moment(&heard[960..RATE as usize - 960]) > 0.6, "only the loud part is left");
    assert!(cut(Cursor::new(&whole), Cursor::new(Vec::new()), 0.5, 0.5).is_err());
}

#[test]
fn a_pause_is_left_out_of_the_recording() {
    let path = path("paused");
    let recorder = Recorder::start(&path, Generator { seconds: 9.0 }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    recorder.toggle_pause();
    std::thread::sleep(Duration::from_millis(100));
    let before = recorder.seconds();
    std::thread::sleep(Duration::from_millis(700));
    assert!(recorder.is_paused() && recorder.seconds() == before && recorder.level() == 0.0);
    recorder.toggle_pause();
    std::thread::sleep(Duration::from_millis(500));
    let recording = recorder.finish().unwrap();
    let heard = decode(std::fs::File::open(&path).unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(recording.seconds > before + 0.3 && recording.seconds < before + 0.68, "{} after {before}", recording.seconds);
    assert_eq!(heard.len(), (recording.seconds * RATE as f32).round() as usize);
}

#[test]
fn a_voice_note_of_the_first_version_is_put_right() {
    let mut writer = VoiceWriter::new(Cursor::new(Vec::new())).unwrap();
    writer.write(&std::array::from_fn(voice)).unwrap();
    let right = writer.finish().unwrap().file.into_inner();
    assert_eq!(repaired(right.clone()), None, "a good one is left alone");
    let mut wrong = right.clone();
    let tags = wrong.windows(8).position(|part| part == b"OpusTags").unwrap();
    wrong[tags + 8] = 6;
    // The checksum comes out the same as the one the writer had made.
    assert_eq!(repaired(wrong), Some(right));
    assert_eq!(repaired(b"OggS".to_vec()), None);
}

#[test]
fn cancelling_leaves_no_file() {
    let path = path("cancelled");
    let recorder = Recorder::start(&path, Generator { seconds: 5.0 }).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    recorder.cancel();
    assert!(!path.exists());
}

#[test]
fn a_missing_microphone_is_explained_and_leaves_no_file() {
    let path = path("missing");
    assert_eq!(Recorder::start(&path, Broken).err().as_deref(), Some("No microphone was found."));
    assert!(!path.exists());
}

#[test]
fn damaged_files_are_refused() {
    assert!(decode(Cursor::new(Vec::new())).is_err());
    assert!(decode(Cursor::new(vec![7; 5_000])).is_err());
}

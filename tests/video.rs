//! Uses short generated videos and Windows' own codecs.

use std::path::PathBuf;

use rustywhats::video::{Cut, Session, Writer, convert, frame_at, frames, inspect, round, write_sample};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

fn start() -> Session {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    Session::start().unwrap()
}

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("rustywhats-video-{}-{name}", std::process::id()))
}

/// Whether the picture is red on the left and blue on the right.
fn is_sample(details: &rustywhats::video::Details) -> bool {
    let frame = &details.frame;
    let pixel = |x: u32| {
        let at = ((frame.height / 2 * frame.width + x) * 4) as usize;
        (frame.data[at], frame.data[at + 2])
    };
    let ((left_blue, left_red), (right_blue, right_red)) = (pixel(frame.width / 4), pixel(frame.width * 3 / 4));
    left_red > 150 && left_blue < 90 && right_blue > 150 && right_red < 90
}

#[test]
fn a_ready_video_is_recognised_and_shows_its_picture() {
    let _session = start();
    let path = path("ready.mp4");
    write_sample(&path, 320, 240, 60).unwrap();
    let details = inspect(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(details.is_ready && !details.has_audio);
    assert_eq!((details.width, details.height), (320, 240));
    assert!((1.8..2.2).contains(&details.seconds), "{}", details.seconds);
    assert!(is_sample(&details));
}

#[test]
fn another_format_becomes_a_ready_video() {
    let _session = start();
    let (from, to) = (path("other.wmv"), path("converted.mp4"));
    write_sample(&from, 640, 360, 45).unwrap();
    let details = inspect(&from).unwrap();
    assert!(!details.is_ready);
    convert(&from, &to, &details, &Cut::whole(&details)).unwrap();
    let made = inspect(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    assert!(made.is_ready && is_sample(&made));
    assert_eq!((made.width, made.height), (640, 360));
    assert!((made.seconds - details.seconds).abs() < 0.4, "{} and {}", made.seconds, details.seconds);
}

/// Green in the first second and blue after, with a white band on top.
fn two_colours(path: &std::path::Path) {
    let writer = Writer::new(path, 320, 180, None).unwrap();
    for at in 0..90 {
        let color = if at < 30 { [0, 200, 0, 255] } else { [200, 0, 0, 255] };
        let data: Vec<u8> = (0..320 * 180).flat_map(|pixel| if pixel < 320 * 40 { [255; 4] } else { color }).collect();
        writer.picture(&data, at as f64 / 30.0, 1.0 / 30.0).unwrap();
    }
    writer.finish().unwrap();
}

fn color(data: &[u8], width: u32, x: u32, y: u32) -> &'static str {
    let at = ((y * width + x) * 4) as usize;
    match data[at..at + 3] {
        [b, g, r] if b > 200 && g > 200 && r > 200 => "white",
        [b, g, _] if g > 120 && b < 90 => "green",
        [b, g, _] if b > 120 && g < 90 => "blue",
        _ => "other",
    }
}

#[test]
fn a_part_is_cut_out_smaller_and_the_right_way_up() {
    let _session = start();
    let (from, to) = (path("two.mp4"), path("part.mp4"));
    two_colours(&from);
    let details = inspect(&from).unwrap();
    let cut = Cut { from: 1.5, to: 2.5, longest: 160, sound: false };
    convert(&from, &to, &details, &cut).unwrap();
    let made = inspect(&to).unwrap();
    let frame = frame_at(&to, 0.2, 160).unwrap();
    std::fs::remove_file(&to).unwrap();
    assert_eq!((made.width, made.height), (160, 90));
    assert!((0.7..1.4).contains(&made.seconds), "{}", made.seconds);
    assert_eq!((color(&frame.data, 160, 80, 8), color(&frame.data, 160, 80, 60)), ("white", "blue"));

    let shown = |at: f64| {
        let frame = frame_at(&from, at, 320).unwrap();
        color(&frame.data, frame.width, 160, 100)
    };
    assert_eq!((shown(0.5), shown(1.6), shown(99.0)), ("green", "blue", "blue"));
    let some = frames(&from, 0.5, 1.5, 10.0, 100).unwrap();
    std::fs::remove_file(&from).unwrap();
    let colors: Vec<_> = some.iter().map(|one| color(&one.data, one.width, 50, 40)).collect();
    assert_eq!(colors.len(), 10);
    assert_eq!((colors[0], colors[9]), ("green", "blue"));
}

#[test]
fn a_round_video_is_the_middle_square() {
    let _session = start();
    let (from, to) = (path("wide.mp4"), path("round.mp4"));
    two_colours(&from);
    let details = inspect(&from).unwrap();
    round(&from, &to, &details, &Cut { from: 0.0, to: 2.0, longest: 0, sound: true }).unwrap();
    let made = inspect(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    assert_eq!((made.width, made.height, made.is_ready), (180, 180, true));
    assert!((1.8..2.2).contains(&made.seconds), "{}", made.seconds);
}

/// A tone of one second, as the sound of a video.
fn tone() -> (IMFMediaType, Vec<IMFSample>) {
    unsafe {
        let kind = MFCreateMediaType().unwrap();
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).unwrap();
        kind.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).unwrap();
        for (name, value) in [
            (&MF_MT_AUDIO_BITS_PER_SAMPLE, 16),
            (&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000),
            (&MF_MT_AUDIO_NUM_CHANNELS, 2),
            (&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4),
            (&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000),
        ] {
            kind.SetUINT32(name, value).unwrap();
        }
        let samples = (0..30).map(|part| {
            let sound: Vec<u8> = (0..1_600)
                .flat_map(|at| ((((part * 1_600 + at) as f32 * 0.06).sin() * 9_000.0) as i16).to_le_bytes().repeat(2))
                .collect();
            let buffer = MFCreateMemoryBuffer(sound.len() as u32).unwrap();
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None).unwrap();
            place.copy_from_nonoverlapping(sound.as_ptr(), sound.len());
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(sound.len() as u32).unwrap();
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(&buffer).unwrap();
            sample.SetSampleDuration(333_333).unwrap();
            sample
        });
        (kind, samples.collect())
    }
}

#[test]
fn a_round_video_keeps_its_sound_unless_it_is_turned_off() {
    let _session = start();
    let (from, to) = (path("speaks.mp4"), path("speaks-round.mp4"));
    let (kind, sound) = tone();
    let writer = Writer::new(&from, 320, 240, Some(&kind)).unwrap();
    for (at, sample) in sound.iter().enumerate() {
        writer.picture(&[90u8; 320 * 240 * 4], at as f64 / 30.0, 1.0 / 30.0).unwrap();
        writer.sound(sample, at as f64 / 30.0).unwrap();
    }
    writer.finish().unwrap();
    let details = inspect(&from).unwrap();
    assert!(details.has_audio && details.is_ready);
    for sound in [true, false] {
        round(&from, &to, &details, &Cut { from: 0.2, to: 0.9, longest: 0, sound }).unwrap();
        let made = inspect(&to).unwrap();
        std::fs::remove_file(&to).unwrap();
        assert_eq!((made.has_audio, made.width, made.height), (sound, 240, 240));
        assert!((0.5..1.0).contains(&made.seconds), "{}", made.seconds);
    }
    std::fs::remove_file(&from).unwrap();
}

#[test]
fn damaged_and_missing_videos_are_refused() {
    let _session = start();
    let path = path("damaged.mp4");
    std::fs::write(&path, vec![7u8; 20_000]).unwrap();
    assert!(inspect(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(inspect(&path).is_err());
}

//! Uses short generated videos and Windows' own codecs.

use std::path::PathBuf;

use rustywhats::video::{Session, convert, inspect, write_sample};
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
    convert(&from, &to, &details).unwrap();
    let made = inspect(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    assert!(made.is_ready && is_sample(&made));
    assert_eq!((made.width, made.height), (640, 360));
    assert!((made.seconds - details.seconds).abs() < 0.4, "{} and {}", made.seconds, details.seconds);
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

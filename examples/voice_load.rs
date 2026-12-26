//! Records generated sound while the computer is under pressure, then checks
//! the file for gaps. No microphone is used.
//!
//!     cargo run --profile measure --no-default-features --example voice_load

use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustywhats::audio::codec::decode;
use rustywhats::audio::recorder::{Health, Recorder, Source};
use rustywhats::audio::{RATE, ring::Writer};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetCurrentProcess;

const SECONDS: u64 = 12;
const ALWAYS_FREE: u64 = 700 * 1024 * 1024;
const BLOCK: usize = 16 * 1024 * 1024;

fn voice(at: usize) -> i16 {
    let pitch = 2.0 * std::f32::consts::PI * 150.0 * (at as f32 / RATE as f32);
    ((pitch.sin() + 0.6 * (2.0 * pitch).sin() + 0.4 * (5.0 * pitch).sin()) * 6_000.0) as i16
}

/// Delivers sound every 10 ms like a microphone, noting its worst delay.
struct Generator(Arc<AtomicU64>);

impl Source for Generator {
    fn run(self, ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), _: &Health) -> Result<(), String> {
        let (started, mut last, mut sent) = (Instant::now(), Instant::now(), 0);
        let mut block = Vec::with_capacity(RATE as usize * 5);
        ready();
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
            self.0.fetch_max(last.elapsed().as_micros() as u64, Ordering::Relaxed);
            last = Instant::now();
            let due = (started.elapsed().as_secs_f64() * RATE as f64) as usize;
            block.clear();
            block.extend((sent..due).map(voice));
            ring.push(&block);
            sent = due;
        }
        Ok(())
    }
}

fn free_memory() -> u64 {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => status.ullAvailPhys,
        Err(_) => 0,
    }
}

fn main() {
    let stop = Arc::new(AtomicBool::new(false));
    let lowest = Arc::new(AtomicU64::new(free_memory()));
    println!("free memory before      {:6} MB", free_memory() >> 20);
    let busy = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1);
    let mut load: Vec<_> = (0..busy)
        .map(|seed| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut value = seed as u64 + 1;
                while !stop.load(Ordering::Relaxed) {
                    value = black_box(value.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
                }
            })
        })
        .collect();
    let (halt, low) = (stop.clone(), lowest.clone());
    load.push(std::thread::spawn(move || {
        let mut held: Vec<Vec<u8>> = Vec::new();
        while !halt.load(Ordering::Relaxed) {
            let free = free_memory();
            low.fetch_min(free, Ordering::Relaxed);
            if free > ALWAYS_FREE + 2 * BLOCK as u64 {
                held.push(vec![1; BLOCK]);
            } else {
                if free < ALWAYS_FREE {
                    held.pop();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            // Pushes this program's own unpinned memory out of RAM.
            let _ = unsafe { EmptyWorkingSet(GetCurrentProcess()) };
        }
    }));
    std::thread::sleep(Duration::from_millis(1_500));

    let path = std::env::temp_dir().join(format!("rustywhats-load-{}.ogg", std::process::id()));
    let delay = Arc::new(AtomicU64::new(0));
    let result = Recorder::start(&path, Generator(delay.clone())).and_then(|recorder| {
        std::thread::sleep(Duration::from_secs(SECONDS));
        recorder.finish()
    });
    stop.store(true, Ordering::Relaxed);
    load.into_iter().for_each(|thread| drop(thread.join()));
    let recording = result.expect("recording");

    let heard = decode(std::fs::File::open(&path).expect("file")).expect("decode");
    let size = std::fs::metadata(&path).map_or(0, |file| file.len());
    let _ = std::fs::remove_file(&path);
    let power = |part: &[i16]| (part.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / part.len() as f64).sqrt();
    let spoken = &heard[RATE as usize / 100..heard.len() - RATE as usize / 25];
    let average = power(spoken);
    let weakest = spoken.as_chunks::<{ RATE as usize / 100 }>().0.iter().map(|part| power(part)).fold(f64::MAX, f64::min) / average;
    println!("busy threads            {busy:6}");
    println!("lowest free memory      {:6} MB", lowest.load(Ordering::Relaxed) >> 20);
    println!("buffer pinned in RAM    {:>6}", recording.pinned);
    println!("recorded                {:6.2} s in {} KB", recording.seconds, size / 1024);
    println!("samples lost            {:6}", recording.dropped);
    println!("longest collection wait {:6.1} ms (Windows holds 2000 ms)", delay.load(Ordering::Relaxed) as f64 / 1000.0);
    println!("weakest 10 ms           {:6.0} % of average loudness", weakest * 100.0);
    println!("{}", if recording.dropped == 0 && weakest > 0.6 { "CLEAN" } else { "GAPS FOUND" });
}

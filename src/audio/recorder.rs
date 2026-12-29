//! Records a voice note with two threads: one only collects sound, at the
//! priority Windows keeps for audio; the other encodes and writes to disk.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::System::Threading::{
    AVRT_PRIORITY_CRITICAL, AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
    AvSetMmThreadPriority, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::core::w;

use super::RATE;
use super::codec::{FRAME, VoiceWriter};
use super::ring::{Reader, Writer, ring};

/// Sound the buffer can hold if the disk or the encoder stalls.
const BUFFER_SECONDS: usize = 30;

/// Where sound comes from: the microphone, or a generator in tests.
pub trait Source: Send + 'static {
    /// Pushes sound until `stop`, calling `ready` once it is flowing.
    fn run(self, ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), health: &Health) -> Result<(), String>;
}

/// A generated tone that swells like speech, for trying the window without
/// switching on a microphone.
pub struct Tone;

impl Source for Tone {
    fn run(self, ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), _: &Health) -> Result<(), String> {
        let (started, mut sent) = (std::time::Instant::now(), 0u64);
        ready();
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
            let due = (started.elapsed().as_secs_f64() * RATE as f64) as u64;
            let sound: Vec<i16> = (sent..due)
                .map(|at| {
                    let t = at as f32 / RATE as f32;
                    let swell = (t * 5.0).sin().abs() * (0.4 + 0.6 * (t * 1.3).sin().abs());
                    ((t * 900.0).sin() * swell * 14_000.0) as i16
                })
                .collect();
            ring.push(&sound);
            sent = due;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Health {
    /// Times Windows reported missing sound.
    pub gaps: AtomicU64,
}

pub struct Recorder {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    samples: Arc<AtomicU64>,
    source: Option<JoinHandle<Result<(), String>>>,
    encoder: Option<JoinHandle<std::io::Result<Encoded>>>,
    health: Arc<Health>,
}

struct Encoded {
    samples: u64,
    waveform: Vec<u8>,
    dropped: u64,
    pinned: bool,
}

#[derive(Debug)]
pub struct Recording {
    pub path: PathBuf,
    pub seconds: f32,
    pub waveform: Vec<u8>,
    /// Reported gaps and lost samples: both zero for a clean recording.
    pub gaps: u64,
    pub dropped: u64,
    pub pinned: bool,
}

impl Recorder {
    /// Starts recording and returns once sound is really arriving, so the
    /// first word is not cut off.
    pub fn start(path: &Path, source: impl Source) -> Result<Self, String> {
        let file = File::create(path).map_err(|error| format!("The recording could not be saved: {error}"))?;
        let writer = VoiceWriter::new(BufWriter::new(file)).map_err(|error| error.to_string())?;
        let (input, output) = ring(RATE as usize * BUFFER_SECONDS);
        let stop = Arc::new(AtomicBool::new(false));
        let (finished, paused) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (level, samples) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU64::new(0)));
        let health = Arc::new(Health::default());

        let encoder = {
            let (finished, paused) = (finished.clone(), paused.clone());
            let (level, samples) = (level.clone(), samples.clone());
            std::thread::Builder::new()
                .name("voice-encoder".into())
                .spawn(move || encode(writer, &output, &finished, &paused, &level, &samples))
                .map_err(|error| error.to_string())?
        };
        let (started, wait) = channel();
        let source = {
            let (stop, health) = (stop.clone(), health.clone());
            std::thread::Builder::new()
                .name("voice-source".into())
                .spawn(move || {
                    let result = at_audio_priority(|| {
                        source.run(&input, &stop, &mut || { let _ = started.send(()); }, &health)
                    });
                    finished.store(true, Ordering::Release);
                    result
                })
                .map_err(|error| error.to_string())?
        };
        let recorder = Self {
            path: path.to_owned(),
            stop,
            paused,
            level,
            samples,
            source: Some(source),
            encoder: Some(encoder),
            health,
        };
        match wait.recv_timeout(Duration::from_secs(5)) {
            Ok(()) => Ok(recorder),
            Err(RecvTimeoutError::Timeout) => {
                recorder.cancel();
                Err("The microphone did not start.".into())
            }
            // The source ended before any sound came.
            Err(RecvTimeoutError::Disconnected) => {
                Err(recorder.finish().err().unwrap_or_else(|| "The microphone stopped.".into()))
            }
        }
    }

    /// Loudness of the last moment, from 0 to 1.
    pub fn level(&self) -> f32 {
        self.level.load(Ordering::Relaxed) as f32 / i16::MAX as f32
    }

    pub fn seconds(&self) -> f32 {
        self.samples.load(Ordering::Relaxed) as f32 / RATE as f32
    }

    /// Leaves out what is heard until it goes on. The microphone stays open,
    /// so that nothing is lost when it does.
    pub fn toggle_pause(&self) {
        self.paused.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Stops, waits until everything spoken is on disk, and returns it.
    pub fn finish(mut self) -> Result<Recording, String> {
        let result = self.join();
        if result.is_err() {
            let _ = std::fs::remove_file(&self.path);
        }
        result
    }

    /// Stops and deletes the recording.
    pub fn cancel(mut self) {
        let _ = self.join();
        let _ = std::fs::remove_file(&self.path);
    }

    fn join(&mut self) -> Result<Recording, String> {
        self.stop.store(true, Ordering::Release);
        let ended = "Recording stopped unexpectedly.";
        let source = self.source.take().ok_or(ended)?.join().map_err(|_| ended)?;
        let encoded = self.encoder.take().ok_or(ended)?.join().map_err(|_| ended)?;
        source?;
        let encoded = encoded.map_err(|error| format!("The recording could not be saved: {error}"))?;
        Ok(Recording {
            path: self.path.clone(),
            seconds: encoded.samples as f32 / RATE as f32,
            waveform: encoded.waveform,
            gaps: self.health.gaps.load(Ordering::Relaxed),
            dropped: encoded.dropped,
            pinned: encoded.pinned,
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // Never leave the microphone on.
        self.stop.store(true, Ordering::Release);
    }
}

fn encode(
    mut writer: VoiceWriter<BufWriter<File>>,
    ring: &Reader,
    finished: &AtomicBool,
    paused: &AtomicBool,
    level: &AtomicU32,
    samples: &AtomicU64,
) -> std::io::Result<Encoded> {
    // Above ordinary programs, below the thread collecting the sound.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    let mut frame = [0i16; FRAME];
    loop {
        // Read before draining, so sound pushed just before the end is kept.
        let ending = finished.load(Ordering::Acquire);
        while ring.pop(&mut frame) {
            if paused.load(Ordering::Relaxed) {
                level.store(0, Ordering::Relaxed);
                continue;
            }
            writer.write(&frame)?;
            let peak = frame.iter().map(|sample| sample.unsigned_abs()).max().unwrap_or(0);
            level.store(peak.into(), Ordering::Relaxed);
            samples.fetch_add(FRAME as u64, Ordering::Relaxed);
        }
        if ending {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let left = ring.waiting();
    if left > 0 && !paused.load(Ordering::Relaxed) {
        frame.fill(0);
        ring.pop(&mut frame[..left]);
        writer.write(&frame)?;
    }
    let done = writer.finish()?;
    let file = done.file.into_inner().map_err(|error| error.into_error())?;
    file.sync_all()?;
    Ok(Encoded { samples: done.samples, waveform: done.waveform, dropped: ring.dropped(), pinned: ring.pinned() })
}

/// Runs `work` as a "Pro Audio" thread, which Windows schedules ahead of
/// everything ordinary even when every processor is busy.
fn at_audio_priority<T>(work: impl FnOnce() -> T) -> T {
    let mut index = 0;
    let task = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut index) };
    if let Ok(task) = task {
        let _ = unsafe { AvSetMmThreadPriority(task, AVRT_PRIORITY_CRITICAL) };
    }
    let result = work();
    if let Ok(task) = task {
        let _ = unsafe { AvRevertMmThreadCharacteristics(task) };
    }
    result
}

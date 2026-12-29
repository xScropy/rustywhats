//! Plays voice notes through the default speaker.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Result;

use super::RATE;
use super::codec::decode;
use super::stretch::Stretch;

#[derive(Default)]
struct State {
    position: AtomicUsize,
    length: AtomicUsize,
    paused: AtomicBool,
    stop: AtomicBool,
    /// In percent; 0 until chosen, which means as recorded.
    speed: AtomicU32,
}

pub struct Player {
    state: Arc<State>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Starts playing at once, from a part of its length on. `ended` runs on another thread, with a message
    /// if the sound could not be played.
    pub fn start(path: &Path, from: f32, ended: impl FnOnce(Option<String>) + Send + 'static) -> std::io::Result<Self> {
        let state = Arc::new(State::default());
        let (shared, path) = (state.clone(), path.to_owned());
        let thread = std::thread::Builder::new().name("voice-player".into()).spawn(move || {
            let sound = std::fs::File::open(path).and_then(|file| decode(std::io::BufReader::new(file)));
            let result = match sound {
                Ok(samples) => {
                    shared.length.store(samples.len(), Ordering::Relaxed);
                    shared.position.store((from.clamp(0.0, 1.0) * samples.len() as f32) as usize, Ordering::Relaxed);
                    unsafe { play(&samples, &shared) }.err().map(|error| error.message())
                }
                Err(error) => Some(error.to_string()),
            };
            if !shared.stop.load(Ordering::Relaxed) {
                ended(result);
            }
        })?;
        Ok(Self { state, thread: Some(thread) })
    }

    pub fn toggle(&self) {
        self.state.paused.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.state.paused.load(Ordering::Relaxed)
    }

    /// In percent of how it was recorded.
    pub fn set_speed(&self, percent: u32) {
        self.state.speed.store(percent, Ordering::Relaxed);
    }

    /// How far playback has come, from 0 to 1.
    pub fn progress(&self) -> f32 {
        let length = self.state.length.load(Ordering::Relaxed).max(1);
        self.state.position.load(Ordering::Relaxed) as f32 / length as f32
    }

    pub fn seek(&self, progress: f32) {
        let length = self.state.length.load(Ordering::Relaxed) as f32;
        self.state.position.store((progress.clamp(0.0, 1.0) * length) as usize, Ordering::Relaxed);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

unsafe fn play(samples: &[i16], state: &State) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = render(samples, state);
        CoUninitialize();
        result
    }
}

unsafe fn render(samples: &[i16], state: &State) -> Result<()> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)?;
        let event = Handle(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let output: IAudioRenderClient = client.GetService()?;
        let capacity = client.GetBufferSize()?;
        client.Start()?;
        let (mut stretch, mut ready) = (Stretch::default(), Vec::<i16>::new());
        while !state.stop.load(Ordering::Relaxed) {
            let queued = client.GetCurrentPadding()?;
            let position = state.position.load(Ordering::Relaxed);
            let left = samples.len().saturating_sub(position);
            if left == 0 && queued == 0 && ready.is_empty() {
                break;
            }
            let room = (capacity - queued) as usize;
            if state.paused.load(Ordering::Relaxed) || (left == 0 && ready.is_empty()) || room == 0 {
                WaitForSingleObject(event.0, 50);
                continue;
            }
            let speed = state.speed.load(Ordering::Relaxed);
            if speed > 100 || !ready.is_empty() {
                if ready.is_empty() {
                    let (piece, next) = stretch.next(samples, position, speed);
                    ready = piece;
                    let _ = state.position.compare_exchange(position, next, Ordering::Relaxed, Ordering::Relaxed);
                }
                let count = room.min(ready.len());
                if count > 0 {
                    let data = output.GetBuffer(count as u32)?.cast::<i16>();
                    data.copy_from_nonoverlapping(ready.as_ptr(), count);
                    output.ReleaseBuffer(count as u32, 0)?;
                    ready.drain(..count);
                }
                // Pieces are short: go on filling until there is no room.
                continue;
            }
            let count = room.min(left);
            let data = output.GetBuffer(count as u32)?.cast::<i16>();
            data.copy_from_nonoverlapping(samples[position..].as_ptr(), count);
            output.ReleaseBuffer(count as u32, 0)?;
            // Fails harmlessly if the listener has jumped elsewhere meanwhile.
            let _ = state.position.compare_exchange(position, position + count, Ordering::Relaxed, Ordering::Relaxed);
            WaitForSingleObject(event.0, 50);
        }
        client.Stop()
    }
}

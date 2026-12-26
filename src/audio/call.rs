//! Sound of a call: the microphone out, the other person's voice in, both in
//! Windows' communications mode, where it removes echo and noise.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::core::{Result, w};

/// Samples per second in a call.
pub const RATE: u32 = 16_000;
/// Samples in one part, 60 milliseconds.
pub const PART: usize = 960;

/// Evens out the arrival of the other person's voice.
#[derive(Default)]
pub struct Playout {
    queue: VecDeque<i16>,
    playing: bool,
}

impl Playout {
    /// Sound kept ready before playing starts, or starts again after a gap.
    const READY: usize = PART * 2;
    /// More than this only makes the conversation lag, so the oldest goes.
    const MOST: usize = PART * 6;

    pub fn push(&mut self, part: &[i16]) {
        self.queue.extend(part);
        if self.queue.len() > Self::MOST {
            self.queue.drain(..self.queue.len() - Self::READY);
        }
    }

    /// Fills `out`, with silence where there is no sound yet.
    pub fn fill(&mut self, out: &mut [i16]) {
        self.playing |= self.queue.len() >= Self::READY;
        for sample in out {
            *sample = match self.queue.pop_front().filter(|_| self.playing) {
                Some(sample) => sample,
                None => {
                    self.playing = false;
                    0
                }
            };
        }
    }
}

/// Both directions, until dropped.
pub struct CallAudio {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl CallAudio {
    /// `spoken` gets the microphone in parts; `heard` is asked for what has
    /// arrived. `problem` is told, once each, what could not be used.
    pub fn start(
        spoken: impl FnMut(Vec<i16>) + Send + 'static,
        heard: impl FnMut() -> Option<Vec<i16>> + Send + 'static,
        problem: impl Fn(String) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let problem = Arc::new(problem);
        let (one, two) = (stop.clone(), stop.clone());
        let (tell_one, tell_two) = (problem.clone(), problem);
        let threads = vec![
            std::thread::Builder::new().name("call-microphone".into()).spawn(move || {
                if let Err(error) = unsafe { in_com(|| capture(spoken, &one)) } {
                    tell_one(super::microphone::explain(&error));
                }
            })?,
            std::thread::Builder::new().name("call-speaker".into()).spawn(move || {
                if let Err(error) = unsafe { in_com(|| render(heard, &two)) } {
                    tell_two(format!("The speaker could not be used: {}", error.message()));
                }
            })?,
        ];
        Ok(Self { stop, threads })
    }
}

impl Drop for CallAudio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

unsafe fn in_com(run: impl FnOnce() -> Result<()>) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        // Sound comes before other work when the computer is busy.
        let mut task = 0;
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task);
        let result = run();
        CoUninitialize();
        result
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The device Windows uses for calls, set up for speech.
unsafe fn open(direction: EDataFlow) -> Result<(IAudioClient2, Event)> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(direction, eCommunications)?;
        let client: IAudioClient2 = device.Activate(CLSCTX_ALL, None)?;
        client.SetClientProperties(&AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            eCategory: AudioCategory_Communications,
            ..Default::default()
        })?;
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
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        Ok((client, event))
    }
}

fn capture(mut spoken: impl FnMut(Vec<i16>), stop: &AtomicBool) -> Result<()> {
    unsafe {
        let (client, event) = open(eCapture)?;
        let input: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut part = Vec::with_capacity(PART);
        while !stop.load(Ordering::Acquire) {
            WaitForSingleObject(event.0, 200);
            while input.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                input.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let samples = std::slice::from_raw_parts(data.cast::<i16>(), frames as usize);
                for sample in samples {
                    part.push(if silent { 0 } else { *sample });
                    if part.len() == PART {
                        spoken(std::mem::replace(&mut part, Vec::with_capacity(PART)));
                    }
                }
                input.ReleaseBuffer(frames)?;
            }
        }
        client.Stop()
    }
}

fn render(mut heard: impl FnMut() -> Option<Vec<i16>>, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let (client, event) = open(eRender)?;
        let output: IAudioRenderClient = client.GetService()?;
        let capacity = client.GetBufferSize()?;
        // Windows keeps only a little ahead; the rest waits in the playout.
        let ahead = capacity.min(RATE / 25);
        let mut playout = Playout::default();
        client.Start()?;
        while !stop.load(Ordering::Acquire) {
            while let Some(part) = heard() {
                playout.push(&part);
            }
            let room = ahead.saturating_sub(client.GetCurrentPadding()?);
            if room > 0 {
                let data = output.GetBuffer(room)?.cast::<i16>();
                playout.fill(std::slice::from_raw_parts_mut(data, room as usize));
                output.ReleaseBuffer(room, 0)?;
            }
            WaitForSingleObject(event.0, 200);
        }
        client.Stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens the real speaker but plays only silence.
    #[test]
    #[ignore]
    fn the_speaker_opens_for_calls_and_closes_again() {
        for round in 0..3 {
            let (stop, mut asked, started) = (AtomicBool::new(false), 0, std::time::Instant::now());
            let mut opened = None;
            let heard = || {
                opened.get_or_insert_with(|| started.elapsed());
                asked += 1;
                if asked == 60 {
                    stop.store(true, Ordering::Release);
                }
                (asked % 3 == 1).then(|| vec![0; PART])
            };
            let result = unsafe { in_com(|| render(heard, &stop)) };
            assert!(result.is_ok(), "{result:?}");
            println!("round {round}: opened in {opened:?}, done in {:?}", started.elapsed());
        }
    }

    #[test]
    fn late_parts_make_one_gap_and_early_ones_no_lag() {
        let mut playout = Playout::default();
        let mut out = [9i16; 320];
        playout.push(&[1; PART]);
        playout.fill(&mut out);
        assert_eq!(out, [0; 320], "waits until enough is ready");
        playout.push(&[1; PART]);
        playout.push(&[1; PART]);
        let mut played = 0;
        for _ in 0..30 {
            playout.fill(&mut out);
            played += out.iter().filter(|sample| **sample == 1).count();
        }
        assert!(played >= PART * 2, "what arrived is heard: {played}");
        assert!(!playout.playing, "and it waits again after running dry");

        for _ in 0..50 {
            playout.push(&[2; PART]);
        }
        assert!(playout.queue.len() <= Playout::MOST, "a burst does not add lasting delay");
    }
}

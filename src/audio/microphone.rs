//! Collects sound from the default microphone.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::core::Result;

use super::RATE;
use super::recorder::{Health, Source};
use super::ring::Writer;

/// How long Windows itself holds sound for us. Even if this thread were
/// stalled for almost this long, nothing would be missing.
const HELD: i64 = 2 * 10_000_000;

pub struct Microphone;

impl Source for Microphone {
    fn run(self, ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), health: &Health) -> std::result::Result<(), String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(|error| error.to_string())?;
            let result = record(ring, stop, ready, health);
            CoUninitialize();
            result.map_err(|error| explain(&error))
        }
    }
}

/// Why there is no sound, in words that say what to do.
pub(super) fn explain(error: &windows::core::Error) -> String {
    match error.code().0 as u32 {
        0x8007_0005 => "Windows does not let RustyWhats use the microphone. Allow it in Settings, Privacy, Microphone.".into(),
        0x8007_0490 => "No microphone was found.".into(),
        _ => format!("The microphone could not be used: {}", error.message()),
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

unsafe fn record(ring: &Writer, stop: &AtomicBool, ready: &mut dyn FnMut(), health: &Health) -> Result<()> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole)?;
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
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            HELD,
            0,
            &format,
            None,
        )?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        ready();
        let mut first = true;
        loop {
            let stopping = stop.load(Ordering::Acquire);
            // A device that vanished sends no events, so the wait has an end.
            if WaitForSingleObject(event.0, 500) != WAIT_OBJECT_0 && !stopping {
                capture.GetNextPacketSize()?;
            }
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                // Windows marks the first packet too, which is not a gap.
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 && !first {
                    health.gaps.fetch_add(1, Ordering::Relaxed);
                }
                first = false;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    for _ in 0..frames {
                        ring.push(&[0]);
                    }
                } else {
                    ring.push(std::slice::from_raw_parts(data.cast::<i16>(), frames as usize));
                }
                capture.ReleaseBuffer(frames)?;
            }
            if stopping {
                break;
            }
        }
        client.Stop()
    }
}

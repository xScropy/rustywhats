//! The buffer between the microphone and the encoder.
//!
//! Windows drops sound if nobody collects it in time. The thread that collects
//! it therefore never allocates, locks or touches the disk: it copies samples
//! in here and returns. The memory is reserved, and pinned in RAM, before
//! recording starts, so a full computer cannot page it out in mid-sentence.

use std::sync::{Arc, Mutex, PoisonError};
use std::sync::atomic::{AtomicI16, AtomicU64, AtomicUsize, Ordering};

use windows::Win32::System::Memory::{VirtualLock, VirtualUnlock};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessWorkingSetSize, SetProcessWorkingSetSize,
};

struct Shared {
    samples: Box<[AtomicI16]>,
    /// Totals since the start; the position is the total modulo the length.
    written: AtomicUsize,
    read: AtomicUsize,
    dropped: AtomicU64,
    pinned: bool,
}

pub struct Writer(Arc<Shared>);
pub struct Reader(Arc<Shared>);

/// A one-writer, one-reader buffer holding `capacity` samples.
pub fn ring(capacity: usize) -> (Writer, Reader) {
    let samples: Box<[AtomicI16]> = (0..capacity.max(1)).map(|_| AtomicI16::new(0)).collect();
    // Without the pin recording still works, only with less protection.
    let pinned = pin(&samples);
    let shared = Arc::new(Shared {
        samples,
        written: AtomicUsize::new(0),
        read: AtomicUsize::new(0),
        dropped: AtomicU64::new(0),
        pinned,
    });
    (Writer(shared.clone()), Reader(shared))
}

/// Windows pins no more than a process has reserved, so the reservation grows
/// by the buffer's size first. Once is enough: later buffers reuse it.
fn pin(samples: &[AtomicI16]) -> bool {
    /// Reading the reservation and raising it are two steps. Two buffers
    /// doing that at once would overwrite each other's room.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let size = size_of_val(samples);
    let lock = || unsafe { VirtualLock(samples.as_ptr().cast(), size).is_ok() };
    // Other parts of the program also use up room, so once may not be enough.
    lock() || (0..3).any(|_| unsafe {
        let process = GetCurrentProcess();
        let (mut least, mut most) = (0, 0);
        let room = size + 1024 * 1024;
        GetProcessWorkingSetSize(process, &mut least, &mut most).is_ok()
            && SetProcessWorkingSetSize(process, least + room, most.max(least + room) + room).is_ok()
            && lock()
    })
}

impl Writer {
    /// Adds samples without ever waiting. What does not fit is counted.
    pub fn push(&self, samples: &[i16]) {
        let ring = &*self.0;
        let written = ring.written.load(Ordering::Relaxed);
        let free = ring.samples.len() - (written - ring.read.load(Ordering::Acquire));
        let fits = samples.len().min(free);
        for (offset, sample) in samples[..fits].iter().enumerate() {
            ring.samples[(written + offset) % ring.samples.len()].store(*sample, Ordering::Relaxed);
        }
        ring.written.store(written + fits, Ordering::Release);
        if fits < samples.len() {
            ring.dropped.fetch_add((samples.len() - fits) as u64, Ordering::Relaxed);
        }
    }
}

impl Reader {
    /// Fills `out` and returns true, or leaves the samples if there are too few.
    pub fn pop(&self, out: &mut [i16]) -> bool {
        let ring = &*self.0;
        let read = ring.read.load(Ordering::Relaxed);
        if ring.written.load(Ordering::Acquire) - read < out.len() {
            return false;
        }
        for (offset, sample) in out.iter_mut().enumerate() {
            *sample = ring.samples[(read + offset) % ring.samples.len()].load(Ordering::Relaxed);
        }
        ring.read.store(read + out.len(), Ordering::Release);
        true
    }

    pub fn waiting(&self) -> usize {
        self.0.written.load(Ordering::Acquire) - self.0.read.load(Ordering::Relaxed)
    }

    /// Samples lost because the encoder fell a whole buffer behind.
    pub fn dropped(&self) -> u64 {
        self.0.dropped.load(Ordering::Relaxed)
    }

    pub fn pinned(&self) -> bool {
        self.0.pinned
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if self.pinned {
            let _ = unsafe { VirtualUnlock(self.samples.as_ptr().cast(), size_of_val(&*self.samples)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_come_out_in_order_across_the_wrap() {
        let (writer, reader) = ring(10);
        let mut out = [0; 4];
        for start in (0..400i16).step_by(4) {
            writer.push(&[start, start + 1, start + 2, start + 3]);
            assert!(reader.pop(&mut out));
            assert_eq!(out, [start, start + 1, start + 2, start + 3]);
        }
        assert!(!reader.pop(&mut out));
        assert_eq!(reader.dropped(), 0);
    }

    #[test]
    fn overflow_is_counted_and_keeps_what_was_there() {
        let (writer, reader) = ring(4);
        writer.push(&[1, 2, 3]);
        writer.push(&[4, 5, 6]);
        let mut out = [0; 4];
        assert!(reader.pop(&mut out));
        assert_eq!((out, reader.dropped()), ([1, 2, 3, 4], 2));
        // Afterwards it carries on normally.
        writer.push(&[7, 8, 9, 10]);
        assert!(reader.pop(&mut out));
        assert_eq!((out, reader.dropped()), ([7, 8, 9, 10], 2));
    }

    #[test]
    fn nothing_is_lost_between_two_threads() {
        // Small, so it wraps a hundred times. The sender waits for room, as a
        // full buffer drops sound by design and has its own test.
        const ROOM: usize = 4_800;
        let (writer, reader) = ring(ROOM);
        let total = 480_000usize;
        let taken = Arc::new(AtomicUsize::new(0));
        let progress = taken.clone();
        let sender = std::thread::spawn(move || {
            let mut sent = 0;
            while sent < total {
                let block: Vec<i16> = (sent..sent + 480).map(|n| n as i16).collect();
                while sent + block.len() - progress.load(Ordering::Acquire) > ROOM {
                    std::thread::yield_now();
                }
                writer.push(&block);
                sent += block.len();
            }
        });
        let (mut seen, mut block) = (0usize, [0i16; 960]);
        while seen < total {
            if reader.pop(&mut block) {
                assert!(block.iter().enumerate().all(|(at, sample)| *sample == (seen + at) as i16));
                seen += block.len();
                taken.store(seen, Ordering::Release);
            } else {
                assert!(!sender.is_finished() || reader.waiting() >= block.len(), "samples missing");
                std::thread::yield_now();
            }
        }
        assert_eq!(reader.dropped(), 0);
    }

    #[test]
    fn buffers_made_at_the_same_moment_are_all_pinned() {
        for _ in 0..20 {
            let makers: Vec<_> = (0..4).map(|_| std::thread::spawn(|| ring(crate::audio::RATE as usize * 10))).collect();
            let made: Vec<_> = makers.into_iter().map(|maker| maker.join().unwrap()).collect();
            assert!(made.iter().all(|(_, reader)| reader.pinned()));
        }
    }

    #[test]
    fn a_minute_of_sound_is_pinned_in_memory() {
        let (_, reader) = ring(crate::audio::RATE as usize * 60);
        assert!(reader.pinned());
    }
}

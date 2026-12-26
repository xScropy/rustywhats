//! Figures for `--measure`: start-up, chat switching, scrolling and memory.

use std::time::Duration;

use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;

#[derive(Default)]
pub struct Report {
    pub ready: Option<Duration>,
    pub idle_memory: Option<f64>,
    pub switches: Vec<Duration>,
    pub frames: Vec<Duration>,
    /// Per paint: total, issuing the drawing, and text layout within that.
    pub steps: Vec<(Duration, Duration, Duration)>,
}

/// Memory that belongs to this process alone, in megabytes.
pub fn private_memory() -> f64 {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let read =
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size) };
    if read.is_err() { f64::NAN } else { counters.PrivateUsage as f64 / 1_048_576.0 }
}

impl Report {
    pub fn print(&mut self) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        println!("ready after            {:8.1} ms", self.ready.map_or(f64::NAN, ms));
        println!("private memory, idle   {:8.1} MB", self.idle_memory.unwrap_or(f64::NAN));
        println!("private memory, after  {:8.1} MB", private_memory());
        self.steps.sort();
        for part in [50, 90, 99] {
            if let Some((total, issued, layout)) = self.steps.get(self.steps.len() * part / 100) {
                println!(
                    "paint p{part}: {:6.2} ms = layout {:5.2} + issue {:5.2} + render {:5.2}",
                    ms(*total), ms(*layout), ms(issued.saturating_sub(*layout)), ms(*total - *issued)
                );
            }
        }
        for (name, times) in [("chat switch", &mut self.switches), ("scroll frame", &mut self.frames)] {
            times.sort();
            if let (Some(middle), Some(high), Some(worst)) =
                (times.get(times.len() / 2), times.get(times.len() * 99 / 100), times.last())
            {
                println!(
                    "{name:14} n={:<5} median {:6.2}  p99 {:6.2}  worst {:6.2} ms",
                    times.len(), ms(*middle), ms(*high), ms(*worst)
                );
            }
        }
    }
}

//! A short log for finding faults. It records events and counts only: never
//! message text, names, numbers or keys.

use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

const LIMIT: u64 = 512 * 1024;

pub struct Diary(Option<Mutex<File>>);

impl Diary {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("rustywhats.log");
        let full = std::fs::metadata(&path).is_ok_and(|file| file.len() > LIMIT);
        let mut options = OpenOptions::new();
        options.create(true).write(true);
        if full { options.truncate(true) } else { options.append(true) };
        Self(options.open(path).ok().map(Mutex::new))
    }

    pub fn note(&self, event: Arguments) {
        let Some(Ok(mut file)) = self.0.as_ref().map(Mutex::lock) else { return };
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        // A log that cannot be written must not stop the app.
        let _ = writeln!(file, "{seconds} {event}");
    }
}

//! Moves files to and from WhatsApp without holding large ones in memory.

use std::fs::File;
use std::collections::HashSet;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use whatsapp_rust::Client;
use whatsapp_rust::download::{DownloadLimits, MediaType};
use whatsapp_rust::upload::{UploadOptions, UploadResponse};
use whatsapp_rust::wacore::download::{DownloadWriter, Downloadable};
use whatsapp_rust::wacore::upload::{UploadSource, encrypt_media_streaming};
use whatsapp_rust::waproto::whatsapp as wa;

use crate::link::{Notify, Update};

/// Up to this size a file is simply read; larger ones go through the disk.
const SMALL: u64 = 256 * 1024;

/// Said of a download the user has stopped.
pub const STOPPED: &str = "Stopped";

pub enum Problem {
    /// Worth trying again: the network, most likely.
    Later,
    /// The file is gone or cannot be read.
    Never,
}

struct Encrypted {
    path: PathBuf,
    length: u64,
    meter: Meter,
}

/// Those the user has stopped, by message.
pub type Stopped = Arc<Mutex<HashSet<i64>>>;

/// Tells how far a file is, a few times a second.
#[derive(Clone)]
pub struct Meter {
    pub message_id: i64,
    pub up: bool,
    pub total: u64,
    pub notify: Notify,
    pub stopped: Stopped,
}

impl Meter {
    pub fn is_stopped(&self) -> bool {
        self.stopped.lock().is_ok_and(|stopped| stopped.contains(&self.message_id))
    }

    fn tell(&self, done: u64) {
        let Self { message_id, up, total, .. } = *self;
        (self.notify)(Update::Moved { message_id, up, done, total });
    }

    fn check(&self) -> std::io::Result<()> {
        if self.is_stopped() { Err(std::io::Error::other("stopped")) } else { Ok(()) }
    }
}

/// Counts what goes through it.
struct Counted<T> {
    inner: T,
    done: u64,
    told: Instant,
    meter: Meter,
}

impl<T> Counted<T> {
    fn new(inner: T, done: u64, meter: Meter) -> Self {
        meter.tell(done);
        Self { inner, done, told: Instant::now(), meter }
    }

    fn count(&mut self, more: usize) {
        self.done += more as u64;
        if self.told.elapsed() > Duration::from_millis(150) {
            self.told = Instant::now();
            self.meter.tell(self.done);
        }
    }
}

impl<T: Read> Read for Counted<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.meter.check()?;
        let count = self.inner.read(buffer)?;
        self.count(count);
        Ok(count)
    }
}

impl<T: Write> Write for Counted<T> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.meter.check()?;
        let count = self.inner.write(data)?;
        self.count(count);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl<T: Seek> Seek for Counted<T> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = self.inner.seek(to)?;
        // Going back means that another try starts there.
        self.done = self.done.min(at);
        Ok(at)
    }
}

impl DownloadWriter for Counted<File> {
    fn truncate(&mut self, length: u64) -> std::io::Result<()> {
        self.inner.truncate(length)
    }
}

impl UploadSource for Encrypted {
    fn len(&self) -> u64 {
        self.length
    }

    fn reader_from(&self, offset: u64) -> std::io::Result<Box<dyn Read + Send>> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Box::new(Counted::new(BufReader::new(file), offset, self.meter.clone())))
    }
}

/// Deletes a working file whatever happens.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Puts right a voice note of version 0.1.0, which phones could not play. A
/// crash meanwhile leaves the old file.
pub fn repair_voice(path: &Path) -> std::io::Result<()> {
    if let Some(right) = crate::audio::codec::repaired(std::fs::read(path)?) {
        let mut beside = path.as_os_str().to_owned();
        beside.push(".part");
        let beside = Temporary(beside.into());
        std::fs::write(&beside.0, right)?;
        std::fs::rename(&beside.0, path)?;
    }
    Ok(())
}

pub async fn upload(client: &Client, path: PathBuf, kind: MediaType, folder: &Path, mut meter: Meter) -> Result<UploadResponse, Problem> {
    let length = std::fs::metadata(&path).map_err(|_| Problem::Never)?.len();
    if length <= SMALL {
        let data = tokio::task::spawn_blocking(move || std::fs::read(path))
            .await
            .map_err(|_| Problem::Later)?
            .map_err(|_| Problem::Never)?;
        return client.upload(data, kind, UploadOptions::new()).await.map_err(|_| Problem::Later);
    }
    let name = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let sealed = Temporary(folder.join(format!("upload-{name}.tmp")));
    let (target, folder) = (sealed.0.clone(), folder.to_owned());
    let info = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(folder).map_err(|_| Problem::Later)?;
        let from = File::open(path).map_err(|_| Problem::Never)?;
        let to = File::create(target).map_err(|_| Problem::Later)?;
        encrypt_media_streaming(BufReader::new(from), BufWriter::new(to), kind).map_err(|_| Problem::Later)
    })
    .await
    .map_err(|_| Problem::Later)??;
    let length = std::fs::metadata(&sealed.0).map_err(|_| Problem::Later)?.len();
    meter.total = length;
    let source = Encrypted { path: sealed.0.clone(), length, meter: meter.clone() };
    let problem = || if meter.is_stopped() { Problem::Never } else { Problem::Later };
    client.upload_stream(source, info, kind).await.map_err(|_| problem())
}

/// Runs `$use` with the one media part a message has.
macro_rules! with_media {
    ($message:expr, $access:ident, $part:ident => $use:expr, else $none:expr) => {
        if let Some($part) = $message.image_message.$access() {
            $use
        } else if let Some($part) = $message.video_message.$access() {
            $use
        } else if let Some($part) = $message.ptv_message.$access() {
            $use
        } else if let Some($part) = $message.audio_message.$access() {
            $use
        } else if let Some($part) = $message.document_message.$access() {
            $use
        } else if let Some($part) = $message.sticker_message.$access() {
            $use
        } else {
            $none
        }
    };
}

pub fn kind(message: &wa::Message) -> Option<MediaType> {
    with_media!(message, as_option, part => Some(part.app_info()), else None)
}

pub fn is_uploaded(message: &wa::Message) -> bool {
    with_media!(message, as_option, part => part.direct_path.is_some(), else false)
}

/// Takes out where the file was uploaded, so it is uploaded afresh. Old
/// uploads disappear from WhatsApp, and a copy of one could not be opened.
pub fn without_upload(message: &mut wa::Message) {
    with_media!(message, as_option_mut, part => part.direct_path = None, else ());
}

/// Notes the new place of a file the phone has uploaded again.
pub fn moved(message: &mut wa::Message, place: String) {
    if let Some(round) = message.ptv_message.as_option_mut() {
        (round.url, round.direct_path) = (None, Some(place));
        return;
    }
    with_media!(message, as_option_mut, part => {
        part.url = None;
        part.direct_path = Some(place);
    }, else ());
}

pub fn media_key(message: &wa::Message) -> Option<[u8; 32]> {
    let key = match message.ptv_message.as_option() {
        Some(round) => round.media_key.clone(),
        None => with_media!(message, as_option, part => part.media_key.clone(), else None),
    };
    key?.try_into().ok()
}

pub fn set_upload(message: &mut wa::Message, upload: UploadResponse) {
    let sidecar = upload.streaming_sidecar.clone();
    with_media!(message, as_option_mut, part => {
        part.url = Some(upload.url);
        part.direct_path = Some(upload.direct_path);
        part.media_key = Some(upload.media_key.to_vec());
        part.file_sha256 = Some(upload.file_sha256.to_vec());
        part.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
        part.file_length = Some(upload.file_length);
        part.media_key_timestamp = Some(upload.media_key_timestamp);
    }, else ());
    if let Some(audio) = message.audio_message.as_option_mut() {
        audio.streaming_sidecar = sidecar;
    } else if let Some(video) = message.video_message.as_option_mut().or(message.ptv_message.as_option_mut()) {
        video.streaming_sidecar = sidecar;
    }
}

/// Downloads to `path`. A half-finished file never appears under that name.
pub async fn download(client: &Client, message: &wa::Message, path: &Path, meter: Option<Meter>) -> Result<(), String> {
    let gone = "This file is no longer available on WhatsApp.";
    let part: &dyn Downloadable = match message.ptv_message.as_option() {
        Some(round) => round,
        None => with_media!(message, as_option, part => part, else return Err(gone.into())),
    };
    let unsaved = |error: std::io::Error| format!("The file could not be saved: {error}");
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(unsaved)?;
    }
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".part");
    let unfinished = Temporary(unfinished.into());
    let file = File::options()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&unfinished.0)
        .map_err(unsaved)?;
    match meter {
        Some(meter) => {
            let counted = Counted::new(file, 0, meter.clone());
            let done = client.download_to_writer(part, counted, DownloadLimits::default()).await;
            drop(done.map_err(|_| if meter.is_stopped() { STOPPED } else { gone })?);
        }
        None => drop(client.download_to_writer(part, file, DownloadLimits::default()).await.map_err(|_| gone)?),
    }
    std::fs::rename(&unfinished.0, path).map_err(unsaved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_counted_told_and_can_be_stopped() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let stopped = Stopped::default();
        let notify: Notify = {
            let told = told.clone();
            Arc::new(move |update| {
                if let Update::Moved { done, total, .. } = update {
                    told.lock().unwrap().push((done, total));
                }
            })
        };
        let meter = Meter { message_id: 7, up: false, total: 100, notify, stopped: stopped.clone() };
        let mut counted = Counted::new(std::io::Cursor::new(Vec::new()), 0, meter);
        counted.write_all(&[1; 40]).unwrap();
        std::thread::sleep(Duration::from_millis(170));
        counted.write_all(&[1; 20]).unwrap();
        assert_eq!(*told.lock().unwrap(), [(0, 100), (60, 100)]);
        counted.seek(SeekFrom::Start(0)).unwrap();
        assert_eq!(counted.done, 0, "another try starts over");
        stopped.lock().unwrap().insert(7);
        assert!(counted.write_all(&[1]).is_err());
    }
}

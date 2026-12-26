//! Moves files to and from WhatsApp without holding large ones in memory.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use whatsapp_rust::Client;
use whatsapp_rust::download::{DownloadLimits, MediaType};
use whatsapp_rust::upload::{UploadOptions, UploadResponse};
use whatsapp_rust::wacore::download::Downloadable;
use whatsapp_rust::wacore::upload::{UploadSource, encrypt_media_streaming};
use whatsapp_rust::waproto::whatsapp as wa;

/// Up to this size a file is simply read; larger ones go through the disk.
const SMALL: u64 = 4 * 1024 * 1024;

pub enum Problem {
    /// Worth trying again: the network, most likely.
    Later,
    /// The file is gone or cannot be read.
    Never,
}

struct Encrypted {
    path: PathBuf,
    length: u64,
}

impl UploadSource for Encrypted {
    fn len(&self) -> u64 {
        self.length
    }

    fn reader_from(&self, offset: u64) -> std::io::Result<Box<dyn Read + Send>> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Box::new(BufReader::new(file)))
    }
}

/// Deletes a working file whatever happens.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub async fn upload(client: &Client, path: PathBuf, kind: MediaType, folder: &Path) -> Result<UploadResponse, Problem> {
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
    let source = Encrypted { path: sealed.0.clone(), length };
    client.upload_stream(source, info, kind).await.map_err(|_| Problem::Later)
}

/// Runs `$use` with the one media part a message has.
macro_rules! with_media {
    ($message:expr, $access:ident, $part:ident => $use:expr, else $none:expr) => {
        if let Some($part) = $message.image_message.$access() {
            $use
        } else if let Some($part) = $message.video_message.$access() {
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
    } else if let Some(video) = message.video_message.as_option_mut() {
        video.streaming_sidecar = sidecar;
    }
}

/// Downloads to `path`. A half-finished file never appears under that name.
pub async fn download(client: &Client, message: &wa::Message, path: &Path) -> Result<(), String> {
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
    drop(client.download_to_writer(part, file, DownloadLimits::default()).await.map_err(|_| gone)?);
    std::fs::rename(&unfinished.0, path).map_err(unsaved)
}

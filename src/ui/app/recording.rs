//! What the window does with voice notes.

use std::path::PathBuf;

use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows::core::Result;

use super::super::voice::{self, Playback, Recorded};
use super::{ANIMATION_TIMER, App, Dirty, Event};
use crate::audio::recorder::{Recorder, Recording};
use crate::link::{Activity, Reply, Command, Voice};
use crate::store::{Kind, Media, NewMessage};

impl App {
    /// The round button: starts recording, or sends what there is.
    pub(super) fn press_button(&mut self) -> Result<()> {
        match std::mem::take(&mut self.recorded) {
            Recorded::Idle if self.has_text || self.attachment.is_some() => self.send_message()?,
            Recorded::Idle => self.start_recording(),
            Recorded::Active { chat_id, recorder, .. } => {
                self.stop_activity();
                if recorder.seconds() < voice::SHORTEST.as_secs_f32() {
                    voice::cancel(recorder);
                    self.notice = Some("That was too short to send. Tap, speak, then tap again.".into());
                } else {
                    self.recorded = Recorded::Saving;
                    // The answer goes with the message it was started for.
                    let here = self.conversation.chat_id == Some(chat_id);
                    let reply_to = if here { self.take_reply() } else { None }.or(self.voice_reply.take());
                    let notifier = self.notifier.clone();
                    voice::finish(recorder, move |result| {
                        notifier.send(Event::Recorded { chat_id, reply_to, result });
                    });
                }
            }
            waiting => self.recorded = waiting,
        }
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    fn start_recording(&mut self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        // Otherwise the speaker would be recorded too.
        self.playback = None;
        self.emoji = None;
        self.recorded = Recorded::Starting { chat_id, cancelled: false };
        let notifier = self.notifier.clone();
        voice::start(self.media_folder(), self.options.tone, move |result| {
            notifier.send(Event::RecorderReady(result));
        });
    }

    pub(super) fn media_folder(&self) -> PathBuf {
        self.options.folder.join(if self.options.demo { "demo-media" } else { "media" })
    }

    pub(super) fn cancel_recording(&mut self) {
        self.voice_reply = None;
        self.stop_activity();
        match std::mem::take(&mut self.recorded) {
            Recorded::Active { recorder, .. } => voice::cancel(recorder),
            Recorded::Starting { chat_id, .. } => {
                self.recorded = Recorded::Starting { chat_id, cancelled: true };
            }
            other => self.recorded = other,
        }
        self.place_boxes();
        self.redraw();
    }

    pub(super) fn recorder_ready(&mut self, result: std::result::Result<Recorder, String>) {
        match (std::mem::take(&mut self.recorded), result) {
            (Recorded::Starting { chat_id, cancelled: false }, Ok(recorder)) => {
                self.recorded = Recorded::Active { chat_id, recorder, levels: Vec::new() };
                self.show_activity(chat_id, Activity::Recording);
                self.animate();
            }
            (_, Ok(recorder)) => voice::cancel(recorder),
            (_, Err(problem)) => self.notice = Some(problem),
        }
        self.place_boxes();
    }

    pub(super) fn recording_saved(
        &mut self,
        chat_id: i64,
        reply_to: Option<Reply>,
        result: std::result::Result<Recording, String>,
    ) -> Result<()> {
        self.recorded = Recorded::Idle;
        self.place_boxes();
        let recording = match result {
            Ok(recording) => recording,
            Err(problem) => {
                self.notice = Some(problem);
                return Ok(());
            }
        };
        if recording.gaps + recording.dropped > 0 {
            self.notice =
                Some("Your computer missed a moment of sound. Please listen to this voice note.".into());
        }
        let seconds = recording.seconds.round().max(1.0) as u32;
        let (path, waveform) = (recording.path, recording.waveform);
        if self.backend.is_some() {
            self.tell(Command::Voice { chat_id, voice: Voice { path, seconds, waveform }, reply_to });
        } else {
            self.store_locally(NewMessage {
                chat_id,
                kind: Kind::Voice,
                file: Some(path.to_string_lossy().into_owned()),
                media: Media { seconds, waveform, ..Default::default() },
                ..Default::default()
            }, reply_to);
        }
        if self.conversation.chat_id == Some(chat_id) {
            self.show_newest(chat_id)?;
        }
        Ok(())
    }

    /// Plays or pauses, downloading the sound first if needed.
    pub(super) fn press_voice(&mut self, message_id: i64) {
        if let Some(playback) = &self.playback
            && playback.message_id == message_id
        {
            playback.player.toggle();
            self.animate();
            return;
        }
        let file = self.conversation.message(message_id).and_then(|message| message.file.clone());
        match file.map(PathBuf::from).filter(|file| file.exists()) {
            Some(file) => self.play(message_id, file),
            None => {
                self.play_next = Some(message_id);
                self.tell(Command::Fetch { message_id, asked: true });
            }
        }
    }

    pub(super) fn play(&mut self, message_id: i64, path: PathBuf) {
        if !self.recorded.is_idle() {
            return;
        }
        self.playback = None;
        let notifier = self.notifier.clone();
        let ended = move |problem| notifier.send(Event::Played { message_id, problem });
        match Playback::start(message_id, &path, self.speed, ended) {
            Ok(playback) => self.playback = Some(playback),
            Err(error) => self.notice = Some(error.to_string()),
        }
        self.animate();
    }

    /// The next of the three speeds, kept for the voice notes after this one.
    pub(super) fn change_speed(&mut self) {
        self.speed = match self.speed {
            100 => 150,
            150 => 200,
            _ => 100,
        };
        if let Some(playback) = &mut self.playback {
            playback.set_speed(self.speed);
        }
        self.redraw_messages();
    }

    pub(super) fn played(&mut self, message_id: i64, problem: Option<String>) {
        if self.playback.as_ref().is_some_and(|playback| playback.message_id == message_id) {
            self.playback = None;
        }
        if problem.is_some() {
            self.notice = problem;
        }
    }

    /// Keeps the wave or the recording strip moving while there is one.
    pub(super) fn animate(&mut self) {
        self.recorded.tick();
        let playing = self.playback.as_ref().is_some_and(|playback| !playback.player.is_paused());
        let recording = matches!(self.recorded, Recorded::Active { .. });
        if recording {
            self.redraw_part(Dirty::Composer);
        }
        if self.playback.is_some() {
            self.redraw_part(Dirty::Messages);
        }
        if playing || recording {
            unsafe { SetTimer(Some(self.hwnd), ANIMATION_TIMER, 60, None) };
        }
    }
}

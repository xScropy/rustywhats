//! What the window does with voice notes.

use std::path::PathBuf;

use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows::core::Result;

use super::super::canvas::Rect;
use super::super::voice::{self, Playback, Recorded};
use super::viewing::Source;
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
            Recorded::Ready { chat_id, recording, from, to } => {
                self.playback = None;
                let here = self.conversation.chat_id == Some(chat_id);
                let reply_to = if here { self.take_reply() } else { None }.or(self.voice_reply.take());
                if from > 0.0 || to < 1.0 {
                    self.recorded = Recorded::Saving;
                    let notifier = self.notifier.clone();
                    voice::cut(recording, from, to, move |result| notifier.send(Event::Recorded { chat_id, reply_to, result }));
                } else {
                    self.recording_saved(chat_id, reply_to, Ok(recording))?;
                }
            }
            waiting => self.recorded = waiting,
        }
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    /// Ends the recording without sending it.
    fn stop_to_listen(&mut self) {
        if !matches!(&self.recorded, Recorded::Active { recorder, .. } if recorder.seconds() >= voice::SHORTEST.as_secs_f32()) {
            return;
        }
        let Recorded::Active { chat_id, recorder, .. } = std::mem::take(&mut self.recorded) else { return };
        self.stop_activity();
        self.recorded = Recorded::Saving;
        let notifier = self.notifier.clone();
        voice::finish(recorder, move |result| notifier.send(Event::ToListen { chat_id, result }));
    }

    pub(super) fn ready_to_listen(&mut self, chat_id: i64, result: std::result::Result<Recording, String>) {
        self.recorded = match result {
            Ok(recording) => Recorded::Ready { chat_id, recording, from: 0.0, to: 1.0 },
            Err(problem) => {
                self.notice = Some(problem);
                Recorded::Idle
            }
        };
        self.place_boxes();
    }

    /// How far the recording has been played, and whether it plays now.
    pub(super) fn review(&self) -> Option<(f32, bool)> {
        let playback = self.playback.as_ref().filter(|playback| playback.message_id == voice::REVIEW)?;
        Some((playback.player.progress(), !playback.player.is_paused()))
    }

    /// A click on the strip shown while there is a recording.
    pub(super) fn click_strip(&mut self, x: f32, y: f32, strip: Rect) {
        if voice::cancel_area(strip).contains(x, y) {
            return self.cancel_recording();
        }
        match &mut self.recorded {
            Recorded::Active { .. } if voice::stop_area(strip).contains(x, y) => self.stop_to_listen(),
            Recorded::Active { recorder, .. } if voice::pause_area(strip).contains(x, y) => recorder.toggle_pause(),
            Recorded::Ready { recording, from, to, .. } => {
                let wave = voice::wave_area(strip);
                if voice::listen_area(strip).contains(x, y) {
                    if let Some(playback) = self.playback.as_ref().filter(|playback| playback.message_id == voice::REVIEW) {
                        playback.player.toggle();
                    } else {
                        let notifier = self.notifier.clone();
                        let ended = move |problem| notifier.send(Event::Played { message_id: voice::REVIEW, problem });
                        self.playback = Playback::start(voice::REVIEW, &recording.path, *from, 100, ended).ok();
                    }
                    self.animate();
                } else if x >= wave.x - 10.0 {
                    let part = (x - wave.x) / wave.width;
                    let is_end = (part - *to).abs() < (part - *from).abs();
                    voice::move_end(from, to, is_end, x, strip);
                    // It plays from the new start next time.
                    self.playback = None;
                    self.trimming = Some(is_end);
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            _ => {}
        }
        self.redraw();
    }

    /// Follows the mouse while an end of the recording is moved.
    pub(super) fn drag_recording(&mut self, x: f32, strip: Rect) -> bool {
        let (Some(is_end), Recorded::Ready { from, to, .. }) = (self.trimming, &mut self.recorded) else { return false };
        voice::move_end(from, to, is_end, x, strip);
        self.redraw_part(Dirty::Composer);
        true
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
            Recorded::Ready { recording, .. } => {
                self.playback = None;
                // The player lets go of the file first.
                let _ = std::fs::remove_file(recording.path);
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
        let file = self.known_message(message_id).and_then(|message| message.file.clone());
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
        self.source = self.known_message(message_id).map(|message| Source {
            chat_id: message.chat_id,
            at: message.cursor(),
            name: self.chats.iter().find(|chat| chat.id == message.chat_id).map(|chat| chat.name.clone()).unwrap_or_default(),
        });
        self.playback = None;
        let notifier = self.notifier.clone();
        let ended = move |problem| notifier.send(Event::Played { message_id, problem });
        match Playback::start(message_id, &path, 0.0, self.speed, ended) {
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
            self.place_boxes();
        }
        if problem.is_some() {
            self.notice = problem;
        } else if self.playback.is_none()
            && let Some(next) = self.conversation.next_voice(message_id)
        {
            self.press_voice(next);
        }
    }

    /// Keeps the wave or the recording strip moving while there is one.
    pub(super) fn animate(&mut self) {
        self.recorded.tick();
        if let (Recorded::Ready { to, .. }, Some((at, _))) = (&self.recorded, self.review()) {
            // Only what is kept is played.
            if at >= *to {
                self.playback = None;
            }
            self.redraw_part(Dirty::Composer);
        }
        let playing = self.playback.as_ref().is_some_and(|playback| !playback.player.is_paused());
        let recording = matches!(self.recorded, Recorded::Active { .. });
        if recording {
            self.redraw_part(Dirty::Composer);
        }
        if self.playback.is_some() {
            self.redraw_panes();
            if self.statuses_page.is_some() || self.plays_elsewhere() { self.redraw() } else { self.redraw_part(Dirty::Messages) }
        }
        if playing || recording {
            unsafe { SetTimer(Some(self.hwnd), ANIMATION_TIMER, 60, None) };
        }
    }
}

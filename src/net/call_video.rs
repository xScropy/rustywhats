//! The picture side of a call. The camera opens only when the user asks for
//! it, and closes as soon as it is turned off or the call ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use tokio::sync::mpsc::UnboundedSender;
use whatsapp_rust::voip::{CallEvent, CallHandle, KeyframeUrgency, TimedVideoFrame, VideoFrame, VideoSource, VideoState, VideoUpgradeToken};
use whatsapp_rust::wacore::time::Instant;

use super::session::Shared;
use crate::link::{Pictures, Update};
use crate::live_video::{self, Camera, Quality, Received};

/// What the user, or the camera itself, asks of a call that is running.
pub(super) enum Ask {
    Camera(bool),
    /// Turns the other side's picture a quarter to the right.
    Turn,
    /// The camera failed; its reason has been shown.
    CameraLost,
    /// The other side's picture cannot go on without a whole one.
    Whole,
}

/// The library's end of the camera.
pub(super) struct Source(async_channel::Receiver<TimedVideoFrame>);

impl VideoSource for Source {
    fn frames(&self) -> async_channel::Receiver<Vec<u8>> {
        // Unused, as the timed ones are offered.
        async_channel::bounded(1).1
    }

    fn timed_frames(&self) -> Option<async_channel::Receiver<TimedVideoFrame>> {
        Some(self.0.clone())
    }
}

pub(super) struct Video {
    shared: Arc<Shared>,
    asks: UnboundedSender<Ask>,
    camera: Option<Camera>,
    request: Option<VideoUpgradeToken>,
    quality: Quality,
    shown: Pictures,
    /// Quarters the user turned the other side's picture by.
    turned: Arc<AtomicU8>,
}

impl Video {
    pub fn new(shared: Arc<Shared>, asks: UnboundedSender<Ask>) -> Self {
        Self { shared, asks, camera: None, request: None, quality: Quality::new(), shown: Pictures::default(), turned: Arc::default() }
    }

    /// Whether either side has shown a picture.
    pub fn is_on(&self) -> bool {
        self.shown.mine || self.shown.theirs
    }

    fn tell(&mut self, change: impl FnOnce(&mut Pictures)) {
        let before = self.shown;
        change(&mut self.shown);
        if self.shown != before {
            (self.shared.notify)(Update::Pictures(self.shown));
        }
    }

    /// Opens the camera and gives the two ends the library needs.
    pub fn open(&mut self) -> Option<(Source, async_channel::Sender<VideoFrame>)> {
        let (camera_out, frames) = async_channel::bounded(6);
        let (sink, arriving) = async_channel::bounded::<VideoFrame>(30);
        let missed = Arc::new(AtomicBool::new(false));
        let began = Instant::now();
        let (mirror, problem) = (self.shared.clone(), (self.shared.clone(), self.asks.clone()));
        let (asks_whole, asks_after_loss) = (self.asks.clone(), missed.clone());
        let camera = Camera::start(
            false,
            move |data, time| {
                // After one was dropped the rest make no sense until a whole
                // one comes; the camera hears of it through `Ask::Whole`.
                let is_start = live_video::is_start(&data);
                if asks_after_loss.load(Ordering::Relaxed) && !is_start {
                    return;
                }
                let timestamp = (time.as_micros() * 9 / 100) as u32;
                let frame = TimedVideoFrame::builder().data(data).timestamp(timestamp).captured_at(began + time).build();
                asks_after_loss.store(camera_out.try_send(frame).is_err(), Ordering::Relaxed);
            },
            move |picture| (mirror.notify)(Update::Picture { mine: true, picture }),
            move |reason| {
                let (shared, asks) = problem;
                (shared.notify)(Update::Notice(reason));
                let _ = asks.send(Ask::CameraLost);
            },
        );
        self.camera = camera.ok();
        let (shared, waiting, turned) = (self.shared.clone(), arriving.clone(), self.turned.clone());
        live_video::watch(
            move || {
                let VideoFrame { data, orientation, .. } = arriving.recv_blocking().ok()?;
                Some(Received { data, turns: live_video::upright(orientation, turned.load(Ordering::Relaxed)) })
            },
            move || !waiting.is_empty(),
            move |picture| (shared.notify)(Update::Picture { mine: false, picture }),
            move || {
                let _ = asks_whole.send(Ask::Whole);
            },
        )
        .ok()?;
        self.camera.as_ref()?;
        self.tell(|shown| shown.mine = true);
        Some((Source(frames), sink))
    }

    /// Lets go of the camera. Stopping waits for its thread.
    async fn close(&mut self) {
        let camera = self.camera.take();
        let _ = tokio::task::spawn_blocking(move || drop(camera)).await;
        self.tell(|shown| shown.mine = false);
    }

    pub async fn handle(&mut self, handle: &CallHandle, ask: Ask) {
        match ask {
            Ask::Camera(true) if self.camera.is_none() => self.turn_on(handle).await,
            Ask::Camera(false) | Ask::CameraLost if self.camera.is_some() || self.shown.mine => {
                self.close().await;
                if handle.stop_video().await.is_err() {
                    self.shared.diary.note(format_args!("the other side was not told the camera is off"));
                }
            }
            Ask::Turn => {
                self.turned.fetch_add(1, Ordering::Relaxed);
            }
            Ask::Whole => handle.request_peer_keyframe(KeyframeUrgency::Immediate),
            _ => {}
        }
    }

    async fn turn_on(&mut self, handle: &CallHandle) {
        let request = self.request.take();
        let Some((source, sink)) = self.open() else { return };
        let peer_shows = handle.video_states().is_some_and(|(_, peer)| peer == VideoState::Enabled);
        let started = match request {
            Some(request) => handle.accept_video(request, source, sink).await,
            None if peer_shows => handle.resume_video(source, sink).await,
            None => handle.start_video(source, sink).await,
        };
        self.shared.diary.note(format_args!("camera turned on, accepted: {}", started.is_ok()));
        self.tell(|shown| shown.asked = false);
        if started.is_err() {
            self.close().await;
            (self.shared.notify)(Update::Notice("Video could not be turned on in this call.".into()));
        }
    }

    /// Follows what the call reports about pictures.
    pub async fn heard(&mut self, event: &CallEvent) {
        match event {
            CallEvent::PeerVideoStateChanged { state, upgrade_token, .. } => {
                self.shared.diary.note(format_args!("the other side's video: {state:?}"));
                if state.is_upgrade_request() {
                    self.request = *upgrade_token;
                    let asked = self.request.is_some() && self.camera.is_none();
                    self.tell(|shown| shown.asked = asked);
                    return;
                }
                let refused = matches!(state, VideoState::UpgradeReject | VideoState::UpgradeRejectByTimeout);
                let ended = state.is_inactive_for_call_mode();
                self.tell(|shown| {
                    shown.theirs = !ended && (shown.theirs || *state == VideoState::Enabled);
                    shown.asked = false;
                });
                if refused && self.camera.is_some() {
                    self.close().await;
                    (self.shared.notify)(Update::Notice("They did not turn on video.".into()));
                }
            }
            CallEvent::VideoKeyframeNeeded => {
                if let Some(camera) = &self.camera {
                    camera.send_whole();
                }
            }
            CallEvent::RtcpReceived { reports_video: true, report_blocks, .. } => {
                let lost = report_blocks.iter().map(|block| block.fraction_lost).max();
                self.line(lost.unwrap_or(0));
            }
            CallEvent::OutboundMediaDropped { video_access_units, .. } if *video_access_units > 0 => {
                // Our own line is full before anything reaches the other side.
                self.line(100);
                if let Some(camera) = &self.camera {
                    camera.send_whole();
                }
            }
            _ => {}
        }
    }

    fn line(&mut self, lost: u8) {
        if let Some(camera) = &self.camera
            && let Some(bitrate) = self.quality.heard(lost)
        {
            self.shared.diary.note(format_args!("video now {} kbit/s", bitrate / 1000));
            camera.set_bitrate(bitrate);
        }
    }

    /// The call is over.
    pub async fn end(mut self) {
        self.close().await;
    }
}

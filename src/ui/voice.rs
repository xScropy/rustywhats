//! Recording and playing voice notes from the window. Starting and finishing
//! can take a moment, so both happen on other threads.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::clock;
use super::conversation::Playing;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::audio::microphone::Microphone;
use crate::audio::player::Player;
use crate::audio::recorder::{Recorder, Recording, Tone};

/// Anything shorter is taken for an accidental tap.
pub const SHORTEST: Duration = Duration::from_millis(600);
const BARS: usize = 60;

#[derive(Default)]
pub enum Recorded {
    #[default]
    Idle,
    /// Waiting for the microphone.
    Starting { chat_id: i64, cancelled: bool },
    Active { chat_id: i64, recorder: Recorder, levels: Vec<f32> },
    /// Writing the last words to disk.
    Saving,
}

impl Recorded {
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Notes the current loudness for the moving bars.
    pub fn tick(&mut self) {
        if let Self::Active { recorder, levels, .. } = self {
            levels.push(recorder.level());
            if levels.len() > BARS {
                levels.remove(0);
            }
        }
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let ink = canvas.brush(theme.ink)?;
        let text = match self {
            Self::Idle => return Ok(()),
            Self::Starting { .. } => "Starting the microphone…".to_owned(),
            Self::Saving => "Saving…".to_owned(),
            Self::Active { recorder, levels, .. } => {
                let bin = engine.label(icon::DELETE, Style::Icon, 30.0)?;
                bin.draw(&canvas.target, area.x + 14.0, area.y + 18.0, &canvas.brush(theme.muted)?);
                let dot = Rect { x: area.x + 52.0, y: area.y + 23.0, width: 10.0, height: 10.0 };
                canvas.fill_rounded(dot, 5.0, theme.recording)?;
                let left = area.x + 126.0;
                let step = (area.width - 140.0) / BARS as f32;
                for (at, level) in levels.iter().enumerate() {
                    // Speech is quiet on a straight scale.
                    let height = 3.0 + level.sqrt().min(1.0) * 34.0;
                    let bar = Rect {
                        x: left + (BARS - levels.len() + at) as f32 * step,
                        y: area.y + (area.height - height) / 2.0,
                        width: step * 0.55,
                        height,
                    };
                    canvas.fill_rounded(bar, 1.2, theme.accent)?;
                }
                clock::length(recorder.seconds() as u32)
            }
        };
        let x = if matches!(self, Self::Active { .. }) { area.x + 72.0 } else { area.x + 18.0 };
        engine.label(&text, Style::Body, area.width - 40.0)?.draw(&canvas.target, x, area.y + 18.0, &ink);
        Ok(())
    }
}

/// The part of the strip that throws the recording away.
pub fn cancel_area(area: Rect) -> Rect {
    Rect { width: 44.0, ..area }
}

/// Starts the microphone and reports back when sound arrives.
pub fn start(folder: PathBuf, tone: bool, ready: impl FnOnce(std::result::Result<Recorder, String>) + Send + 'static) {
    std::thread::spawn(move || {
        let name = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let result = std::fs::create_dir_all(&folder)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                let path = folder.join(format!("voice-{name}.ogg"));
                if tone { Recorder::start(&path, Tone) } else { Recorder::start(&path, Microphone) }
            });
        ready(result);
    });
}

pub fn finish(recorder: Recorder, done: impl FnOnce(std::result::Result<Recording, String>) + Send + 'static) {
    std::thread::spawn(move || done(recorder.finish()));
}

pub fn cancel(recorder: Recorder) {
    std::thread::spawn(move || recorder.cancel());
}

/// The voice note being played, if any.
pub struct Playback {
    pub message_id: i64,
    pub player: Player,
    speed: u32,
}

impl Playback {
    pub fn start(message_id: i64, path: &Path, speed: u32, ended: impl FnOnce(Option<String>) + Send + 'static) -> std::io::Result<Self> {
        let player = Player::start(path, ended)?;
        player.set_speed(speed);
        Ok(Self { message_id, player, speed })
    }

    pub fn set_speed(&mut self, speed: u32) {
        self.speed = speed;
        self.player.set_speed(speed);
    }

    pub fn view(&self) -> Playing {
        Playing {
            message_id: self.message_id,
            progress: self.player.progress(),
            paused: self.player.is_paused(),
            speed: self.speed,
        }
    }
}

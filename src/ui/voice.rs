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
use crate::audio::RATE;
use crate::audio::codec;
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
    /// Done, to be listened to and cut before it is sent.
    Ready { chat_id: i64, recording: Recording, from: f32, to: f32 },
}

/// The playback of what was just recorded has no message yet.
pub const REVIEW: i64 = -9;

impl Recorded {
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Notes the current loudness for the moving bars.
    pub fn tick(&mut self) {
        if let Self::Active { recorder, levels, .. } = self
            && !recorder.is_paused()
        {
            levels.push(recorder.level());
            if levels.len() > BARS {
                levels.remove(0);
            }
        }
    }

    /// `heard` is how far it has been played and whether it plays now.
    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect, heard: Option<(f32, bool)>) -> Result<()> {
        let ink = canvas.brush(theme.ink)?;
        let text = match self {
            Self::Ready { recording, from, to, .. } => {
                let bin = engine.label(icon::DELETE, Style::Icon, 30.0)?;
                bin.draw(&canvas.target, area.x + 14.0, area.y + 18.0, &canvas.brush(theme.muted)?);
                let plays = heard.is_some_and(|(_, plays)| plays);
                let symbol = engine.label(if plays { icon::PAUSE } else { icon::PLAY }, Style::Icon, 30.0)?;
                let button = listen_area(area);
                symbol.draw(&canvas.target, button.x + (button.width - symbol.width) / 2.0, area.y + 18.0, &canvas.brush(theme.accent)?);
                let wave = wave_area(area);
                let step = wave.width / recording.waveform.len().max(1) as f32;
                for (at, level) in recording.waveform.iter().enumerate() {
                    let part = (at as f32 + 0.5) / recording.waveform.len() as f32;
                    let kept = (*from..=*to).contains(&part);
                    let is_heard = heard.is_some_and(|(place, _)| part <= place);
                    let height = 3.0 + f32::from(*level) / 100.0 * 30.0;
                    let bar = Rect { x: wave.x + at as f32 * step, y: area.y + (area.height - height) / 2.0, width: step * 0.55, height };
                    let color = if !kept { theme.selected } else if is_heard { theme.accent } else { theme.muted };
                    canvas.fill_rounded(bar, 1.2, color)?;
                }
                for part in [from, to] {
                    let edge = Rect { x: wave.x + part * wave.width - 2.0, y: area.y + 8.0, width: 4.0, height: area.height - 16.0 };
                    canvas.fill_rounded(edge, 2.0, theme.accent)?;
                }
                clock::length((recording.seconds * (to - from)).round().max(1.0) as u32)
            }
            Self::Idle => return Ok(()),
            Self::Starting { .. } => "Starting the microphone…".to_owned(),
            Self::Saving => "Saving…".to_owned(),
            Self::Active { recorder, levels, .. } => {
                let bin = engine.label(icon::DELETE, Style::Icon, 30.0)?;
                bin.draw(&canvas.target, area.x + 14.0, area.y + 18.0, &canvas.brush(theme.muted)?);
                let dot = Rect { x: area.x + 52.0, y: area.y + 23.0, width: 10.0, height: 10.0 };
                let paused = recorder.is_paused();
                canvas.fill_rounded(dot, 5.0, if paused { theme.muted } else { theme.recording })?;
                let symbol = engine.label(if paused { icon::MICROPHONE } else { icon::PAUSE }, Style::Icon, 30.0)?;
                let button = pause_area(area);
                let x = button.x + (button.width - symbol.width) / 2.0;
                symbol.draw(&canvas.target, x, area.y + 18.0, &canvas.brush(theme.accent)?);
                let stop = engine.label(icon::STOP, Style::Icon, 30.0)?;
                let button = stop_area(area);
                stop.draw(&canvas.target, button.x + (button.width - stop.width) / 2.0, area.y + 18.0, &canvas.brush(theme.accent)?);
                let left = area.x + 126.0;
                let step = (area.width - 228.0).max(0.0) / BARS as f32;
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
        let x = match self {
            Self::Active { .. } => area.x + 72.0,
            Self::Ready { .. } => area.x + 88.0,
            _ => area.x + 18.0,
        };
        engine.label(&text, Style::Body, area.width - 40.0)?.draw(&canvas.target, x, area.y + 18.0, &ink);
        Ok(())
    }
}

/// The part of the strip that throws the recording away.
pub fn cancel_area(area: Rect) -> Rect {
    Rect { width: 44.0, ..area }
}

/// The part of the strip that pauses the recording, or goes on with it.
pub fn pause_area(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 48.0, width: 44.0, ..area }
}

/// Ends the recording, to listen to it before it is sent.
pub fn stop_area(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 92.0, width: 44.0, ..area }
}

/// Plays what was recorded.
pub fn listen_area(area: Rect) -> Rect {
    Rect { x: area.x + 44.0, width: 40.0, ..area }
}

/// The wave of what was recorded, whose ends can be moved.
pub fn wave_area(area: Rect) -> Rect {
    Rect { x: area.x + 136.0, width: (area.width - 152.0).max(1.0), ..area }
}

/// The least part of a recording that can be left.
const LEAST: f32 = 0.04;

/// Moves an end of what is kept to this place of the wave.
pub fn move_end(from: &mut f32, to: &mut f32, is_end: bool, x: f32, area: Rect) {
    let wave = wave_area(area);
    let part = ((x - wave.x) / wave.width).clamp(0.0, 1.0);
    if is_end {
        *to = part.max(*from + LEAST).min(1.0);
    } else {
        *from = part.min(*to - LEAST).max(0.0);
    }
}

/// Writes the part that is kept as a recording of its own.
pub fn cut(recording: Recording, from: f32, to: f32, done: impl FnOnce(std::result::Result<Recording, String>) + Send + 'static) {
    std::thread::spawn(move || {
        let path = recording.path.with_extension("cut.ogg");
        let made = std::fs::File::open(&recording.path)
            .and_then(|file| codec::cut(std::io::BufReader::new(file), std::io::BufWriter::new(std::fs::File::create(&path)?), from, to));
        done(match made {
            Ok(made) => {
                let _ = std::fs::remove_file(&recording.path);
                Ok(Recording { path, seconds: made.samples as f32 / RATE as f32, waveform: made.waveform, ..recording })
            }
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                Err(format!("The recording could not be cut: {error}"))
            }
        });
    });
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
    pub fn start(message_id: i64, path: &Path, from: f32, speed: u32, ended: impl FnOnce(Option<String>) + Send + 'static) -> std::io::Result<Self> {
        let player = Player::start(path, from, ended)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ends_of_a_recording_never_cross() {
        let area = Rect { x: 100.0, y: 0.0, width: 600.0, height: 50.0 };
        let wave = wave_area(area);
        let (mut from, mut to) = (0.0, 1.0);
        move_end(&mut from, &mut to, false, wave.x + wave.width * 0.25, area);
        move_end(&mut from, &mut to, true, wave.x + wave.width * 0.5, area);
        assert!((from - 0.25).abs() < 0.01 && (to - 0.5).abs() < 0.01);
        move_end(&mut from, &mut to, true, 0.0, area);
        assert!((to - from - LEAST).abs() < 0.001);
        move_end(&mut from, &mut to, false, 9_999.0, area);
        assert!(from < to && from >= 0.0);
        for other in [cancel_area(area), listen_area(area)] {
            assert!(other.x + other.width <= wave.x);
        }
    }
}

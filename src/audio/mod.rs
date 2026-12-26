//! Voice notes: recording, encoding and playback; and the sound of calls.

pub mod call;
pub mod codec;
pub mod microphone;
pub mod player;
pub mod recorder;
pub mod stretch;
pub mod ring;

/// Samples per second. Opus works at this rate inside, so nothing is resampled.
pub const RATE: u32 = 48_000;

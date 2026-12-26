//! Speech played faster without sounding higher: short pieces are taken
//! further apart than they are played, each where it fits the one before.

use super::RATE;

const MS: usize = RATE as usize / 1000;
/// Played from each piece.
const PIECE: usize = 30 * MS;
const FADE: usize = 10 * MS;
/// How far a piece may move to fit.
const REACH: usize = 9 * MS;
/// Comparing every fourth sample finds the same place at a sixteenth of the work.
const SKIP: usize = 4;

#[derive(Default)]
pub struct Stretch {
    /// What would follow the last piece, and the position it left at.
    after: Option<(usize, usize)>,
}

impl Stretch {
    /// The next piece from `position`, and the position to go on from.
    /// `speed` is in percent.
    pub fn next(&mut self, samples: &[i16], position: usize, speed: u32) -> (Vec<i16>, usize) {
        let step = PIECE * speed as usize / 100;
        let follows = self.after.take().filter(|(_, expected)| *expected == position).map(|(next, _)| next);
        let last = position + step.max(PIECE) + FADE + REACH;
        if last >= samples.len() {
            // Too little is left to fit pieces together.
            let start = follows.unwrap_or(position).min(samples.len());
            return (samples[start..].to_vec(), samples.len());
        }
        let Some(natural) = follows else {
            // The start of the sound, or a jump elsewhere.
            self.after = Some((position + PIECE, position + step));
            return (samples[position..position + PIECE].to_vec(), position + step);
        };
        let from = position.saturating_sub(REACH);
        let start = best_place(samples, natural, from, position + REACH);
        let mut piece = samples[start..start + PIECE].to_vec();
        for (at, sample) in piece.iter_mut().take(FADE).enumerate() {
            let (old, new) = (i32::from(samples[natural + at]), i32::from(*sample));
            let (at, fade) = (at as i32, FADE as i32);
            *sample = ((old * (fade - at) + new * at) / fade) as i16;
        }
        self.after = Some((start + PIECE, position + step));
        (piece, position + step)
    }
}

/// Where the sound is most like what would have followed.
fn best_place(samples: &[i16], natural: usize, from: usize, to: usize) -> usize {
    let wanted = &samples[natural..natural + FADE];
    let likeness = |place: usize| {
        let (mut product, mut power) = (0i64, 1i64);
        for (a, b) in wanted.iter().zip(&samples[place..place + FADE]).step_by(SKIP) {
            product += i64::from(*a) * i64::from(*b);
            power += i64::from(*b) * i64::from(*b);
        }
        product as f64 / (power as f64).sqrt()
    };
    let rough = (from..=to).step_by(SKIP).max_by(|a, b| likeness(*a).total_cmp(&likeness(*b))).unwrap_or(from);
    let near = rough.saturating_sub(SKIP).max(from)..=(rough + SKIP).min(to);
    near.max_by(|a, b| likeness(*a).total_cmp(&likeness(*b))).unwrap_or(rough)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f32, seconds: f32) -> Vec<i16> {
        let count = (RATE as f32 * seconds) as usize;
        (0..count).map(|at| ((at as f32 * hertz * std::f32::consts::TAU / RATE as f32).sin() * 12_000.0) as i16).collect()
    }

    fn whole(samples: &[i16], speed: u32) -> Vec<i16> {
        let (mut stretch, mut position, mut out) = (Stretch::default(), 0, Vec::new());
        while position < samples.len() {
            let (piece, next) = stretch.next(samples, position, speed);
            assert!(next > position);
            out.extend(piece);
            position = next;
        }
        out
    }

    #[test]
    fn faster_is_shorter_but_not_higher_and_has_no_clicks() {
        let sound = tone(210.0, 4.0);
        let steepest = |sound: &[i16]| sound.windows(2).map(|w| (i32::from(w[1]) - i32::from(w[0])).abs()).max().unwrap();
        for speed in [150, 200] {
            let fast = whole(&sound, speed);
            let length = fast.len() as f32 / sound.len() as f32;
            assert!((length - 100.0 / speed as f32).abs() < 0.03, "{speed}: {length}");
            let rises = fast.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f32;
            let hertz = rises / (fast.len() as f32 / RATE as f32);
            assert!((hertz - 210.0).abs() < 6.0, "{speed}: {hertz}");
            assert!(steepest(&fast) < steepest(&sound) * 2, "{speed}: a click");
        }
    }

    #[test]
    fn short_empty_and_jumped_sounds_are_safe() {
        assert!(whole(&[], 200).is_empty());
        assert_eq!(whole(&[5; 100], 200), [5; 100]);
        let sound = tone(100.0, 1.0);
        let mut stretch = Stretch::default();
        stretch.next(&sound, 0, 200);
        let (piece, _) = stretch.next(&sound, 30_000, 200);
        assert_eq!(piece[..], sound[30_000..30_000 + PIECE], "a jump starts afresh");
        assert_eq!(stretch.next(&sound, sound.len(), 200), (Vec::new(), sound.len()));
    }
}

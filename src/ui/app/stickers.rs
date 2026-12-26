//! Stickers: fetching them, making them move, and their sound.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::super::emoji::EmojiPanel;
use super::super::images::{Decoder, Pixels, STICKER};
use super::super::settings::Switch;
use super::{App, Dirty, Event, MOVING_TIMER};
use crate::link::Command;
use crate::sticker::{self, Frame};

/// Shown smaller in the tray, so more of them fit in the same memory.
const SMALL: u32 = 116;
/// For the frames of one sticker.
const MEMORY: usize = 5 * 1024 * 1024;
const MEMORY_SMALL: usize = 2 * 1024 * 1024;
/// Those furthest from the end of a chat full of stickers wait.
const MOST: usize = 8;
/// How many stickers are read at the same time.
const READERS: usize = 3;

struct Reel {
    frames: Vec<(Rc<Pixels>, Duration)>,
    at: usize,
    due: Instant,
}

/// The stickers moving on the screen.
#[derive(Default)]
pub(super) struct Motion {
    /// By file, so one sent again goes on moving at once.
    reels: HashMap<String, Reel>,
    /// Being read.
    loading: HashSet<String>,
    /// Known to be a single picture.
    still: HashSet<String>,
    /// The messages showing them now.
    shown: Vec<(i64, String)>,
    /// Whether they are those of the tray.
    in_tray: bool,
    ticking: bool,
    /// Read frames, apart from the pictures so neither waits for the other.
    readers: Vec<Decoder>,
    turn: usize,
}

impl App {
    /// Downloads a file nobody clicked on, once, and without complaints.
    pub(super) fn fetch_quietly(&mut self, message_id: i64) {
        if message_id > 0 && self.fetched.insert(message_id) {
            self.tell(Command::Fetch { message_id, asked: false });
        }
    }

    /// The stickers on the screen, with their file, and whether they are the
    /// tray's.
    fn stickers_on_screen(&self) -> (Vec<(i64, String)>, bool) {
        if !self.active || self.link_panel.is_some() || self.viewer.is_some() || self.has_page() {
            return Default::default();
        }
        if let Some(panel) = &self.emoji {
            // Those of the chat behind it rest meanwhile.
            return (panel.stickers_shown(EmojiPanel::area(self.areas().messages)), true);
        }
        let mut shown = self.conversation.stickers_shown();
        if !self.settings.is_on(Switch::Motion) {
            let hovered = self.conversation.hovered().map(|message| message.id);
            shown.retain(|(id, _)| Some(*id) == hovered);
        }
        shown.truncate(MOST);
        (shown, false)
    }

    /// After every paint: starts what came into view and drops what left it.
    pub(super) fn keep_moving(&mut self) {
        let (wanted, in_tray) = self.stickers_on_screen();
        if self.motion.in_tray != in_tray {
            // The other place shows them in another size.
            self.motion.reels.clear();
            self.motion.in_tray = in_tray;
        }
        self.motion.reels.retain(|file, _| wanted.iter().any(|(_, wanted)| wanted == file));
        self.motion.shown = wanted;
        for (_, file) in self.motion.shown.clone() {
            let motion = &mut self.motion;
            let known = motion.reels.contains_key(&file) || motion.still.contains(&file);
            if known || !motion.loading.insert(file.clone()) {
                continue;
            }
            if motion.readers.is_empty() {
                motion.readers = (0..READERS).filter_map(|_| Decoder::start().ok()).collect();
            }
            motion.turn += 1;
            let Some(reader) = motion.readers.get(motion.turn % motion.readers.len().max(1)).cloned() else { return };
            let notifier = self.notifier.clone();
            let (longest, memory) = if in_tray { (SMALL, MEMORY_SMALL) } else { (STICKER, MEMORY) };
            reader.run(move || {
                let frames = std::fs::read(&file).ok().and_then(|data| sticker::frames(&data, longest, memory));
                notifier.send(Event::Frames { file, frames: frames.unwrap_or_default(), in_tray });
            });
        }
        if !self.motion.reels.is_empty() && !self.motion.ticking {
            self.move_stickers();
        }
    }

    pub(super) fn frames_read(&mut self, file: String, frames: Vec<Frame>, in_tray: bool) {
        self.motion.loading.remove(&file);
        if frames.is_empty() {
            self.motion.still.insert(file);
            return;
        }
        if in_tray != self.motion.in_tray {
            return;
        }
        let frames = frames
            .into_iter()
            .map(|Frame { picture, milliseconds }| {
                let (width, height, data) = (picture.width, picture.height, picture.data);
                let pixels = Rc::new(Pixels { id: self.images.new_id(), width, height, data });
                (pixels, Duration::from_millis(u64::from(milliseconds)))
            })
            .collect();
        self.motion.reels.insert(file, Reel { frames, at: 0, due: Instant::now() });
    }

    /// Shows the next picture of every sticker whose time has come.
    pub(super) fn move_stickers(&mut self) {
        self.motion.ticking = false;
        if self.motion.reels.is_empty() || !self.active {
            return;
        }
        let now = Instant::now();
        let mut next = Duration::from_secs(1);
        for reel in self.motion.reels.values_mut() {
            if now >= reel.due {
                reel.at = (reel.at + 1) % reel.frames.len();
                reel.due = now + reel.frames[reel.at].1;
            }
            next = next.min(reel.due - now);
        }
        // Several move together rather than each asking for its own paint.
        let wait = next.max(Duration::from_millis(45)).as_millis() as u32;
        unsafe { SetTimer(Some(self.hwnd), MOVING_TIMER, wait, None) };
        self.motion.ticking = true;
        let Motion { shown, reels, in_tray, .. } = &self.motion;
        let picture = |file: &String| reels.get(file).map(|reel| reel.frames[reel.at].0.clone());
        let moving = shown.iter().filter_map(|(id, file)| Some((*id, picture(file)?))).collect();
        let part = if *in_tray { Dirty::Panel } else { Dirty::Messages };
        self.conversation.moving = moving;
        self.redraw_part(part);
    }

    /// Emoji you react with, for the row over a message and the panel.
    pub(super) fn load_favorite_emoji(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.favorite_emoji(18).map(Event::FavoriteEmoji)));
    }

    pub(super) fn move_favorite(&mut self, hash: String, by: Option<i32>) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let moved = store.move_favorite(&hash, by).and_then(|()| store.stickers(300));
            notifier.finish(moved.map(Event::Stickers));
        });
    }

    /// Plays the sound that came with a sticker, fetching it first if needed.
    pub(super) fn play_sticker(&mut self, message_id: i64) {
        self.photo_pressed = Some(message_id);
        self.tell(Command::Sound { message_id });
    }
}

//! Who is there, who is typing, and telling others when you are.

use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::super::settings::Switch;
use super::{App, TYPING_TIMER, clock};
use crate::link::{Activity, Command};
use crate::store::Chat;

/// WhatsApp repeats this while it goes on, so silence means it stopped.
const STALE: Duration = Duration::from_secs(20);
/// How often the others are told again that you are still typing.
const REPEAT: Duration = Duration::from_secs(8);
const PAUSE: Duration = Duration::from_secs(5);

/// Someone writing or recording now.
pub(super) struct Writer {
    name: String,
    recording: bool,
    since: Instant,
}

/// What the others were last told about you.
pub(super) struct Told {
    chat_id: i64,
    activity: Activity,
    at: Instant,
    last_key: Instant,
}

impl App {
    /// Asks to hear about the person of the open chat.
    pub(super) fn watch_open(&self) {
        let open = self.conversation.chat_id;
        if let Some(chat) = self.chats.iter().find(|chat| Some(chat.id) == open && !chat.is_group) {
            self.tell(Command::Watch { jid: chat.jid.clone() });
        }
    }

    pub(super) fn presence_arrived(&mut self, jid: String, online: bool, last_seen: i64) {
        self.presence.insert(jid, (online, last_seen));
    }

    pub(super) fn typing_arrived(&mut self, chat: String, name: String, recording: Option<bool>) {
        match recording {
            Some(recording) => {
                self.writers.insert(chat, Writer { name, recording, since: Instant::now() });
                unsafe { SetTimer(Some(self.hwnd), TYPING_TIMER, 1000, None) };
            }
            None => {
                self.writers.remove(&chat);
            }
        }
        if self.query.is_empty() {
            self.show_chats(true);
        }
    }

    /// No longer online ourselves, so what we knew of others is old.
    pub(super) fn forget_presence(&mut self) {
        self.presence.clear();
        self.writers.clear();
    }

    /// "typing…", with a name in a group.
    pub(super) fn typing_text(&self, chat: &Chat) -> Option<String> {
        let writer = self.writers.get(&chat.jid)?;
        let doing = if writer.recording { "recording…" } else { "typing…" };
        Some(if chat.is_group { format!("{} is {doing}", writer.name) } else { doing.to_owned() })
    }

    /// The line under the name, and whether it is about right now.
    pub(super) fn header_line(&self, chat: &Chat) -> (String, bool) {
        if let Some(typing) = self.typing_text(chat) {
            return (typing, true);
        }
        if chat.blocked {
            return ("Blocked".into(), false);
        }
        if chat.is_group {
            let names: Vec<_> = self.members.iter().take(12).map(|person| person.name()).collect();
            return (names.join(", "), false);
        }
        match self.presence.get(&chat.jid) {
            Some((true, _)) => ("online".into(), true),
            Some((false, seen)) if *seen > 0 => {
                let (today, seen) = (clock::local(clock::now()), clock::local(*seen));
                let day = if seen.same_day(today) { "today".to_owned() } else { seen.brief(today) };
                (format!("last seen {day} at {}", seen.time()), false)
            }
            _ => (String::new(), false),
        }
    }

    /// A key was pressed in the message box.
    pub(super) fn note_typing(&mut self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        if !self.has_text {
            return self.stop_activity();
        }
        self.show_activity(chat_id, Activity::Typing);
    }

    pub(super) fn show_activity(&mut self, chat_id: i64, activity: Activity) {
        if !self.settings.is_on(Switch::Typing) {
            return;
        }
        let now = Instant::now();
        if let Some(told) = &mut self.told
            && (told.chat_id, told.activity) == (chat_id, activity)
        {
            told.last_key = now;
            if now - told.at < REPEAT {
                return;
            }
        }
        self.told = Some(Told { chat_id, activity, at: now, last_key: now });
        self.tell(Command::Activity { chat_id, activity });
        unsafe { SetTimer(Some(self.hwnd), TYPING_TIMER, 1000, None) };
    }

    pub(super) fn stop_activity(&mut self) {
        if let Some(told) = self.told.take() {
            self.tell(Command::Activity { chat_id: told.chat_id, activity: Activity::None });
        }
    }

    /// Runs each second while someone types.
    pub(super) fn typing_tick(&mut self) {
        let count = self.writers.len();
        self.writers.retain(|_, writer| writer.since.elapsed() < STALE);
        if self.writers.len() != count && self.query.is_empty() {
            self.show_chats(true);
        }
        match &self.told {
            Some(told) if told.activity == Activity::Typing && told.last_key.elapsed() > PAUSE => self.stop_activity(),
            Some(told) if told.activity == Activity::Recording => self.show_activity(told.chat_id, Activity::Recording),
            _ => {}
        }
        if self.writers.is_empty() && self.told.is_none() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TYPING_TIMER);
            }
        }
    }
}

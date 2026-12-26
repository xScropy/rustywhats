//! Calls: ringing, answering, and the page that shows them.

use std::rc::Rc;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_LOOP, SND_NODEFAULT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::super::calls::{self, CallsPage, LiveCall};
use super::super::images::{Key, Pixels};
use super::{App, CALL_TIMER, Event};
use crate::link::{Call, Command, Phase, Pictures};
use crate::live_video::Picture;
use crate::store::people::Person;

/// How long the words of an ended call stay on the screen.
const LINGER: u32 = 2_500;

impl App {
    pub(super) fn open_calls(&mut self) {
        self.calls_page = Some(CallsPage::default());
        self.load_calls();
    }

    pub(super) fn load_calls(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.calls(300).map(Event::Calls)));
    }

    /// The phone button over a chat.
    pub(super) fn call_open_chat(&mut self, video: bool) {
        let open = self.conversation.chat_id;
        let Some(chat) = self.chats.iter().find(|chat| Some(chat.id) == open && !chat.is_group) else { return };
        let jid = chat.jid.clone();
        self.call_person(jid, video);
    }

    fn call_person(&mut self, jid: String, video: bool) {
        if self.call.as_ref().is_some_and(|call| !call.is_over()) {
            self.call_page = true;
            self.place_boxes();
            return self.redraw();
        }
        self.tell(Command::Call { jid, video });
    }

    pub(super) fn call_changed(&mut self, news: Call) {
        // The person is read from the store; the call shows when they arrive.
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.person(&news.jid).map(|person| Event::Call { news, person }));
        });
    }

    pub(super) fn call_shown(&mut self, news: Call, person: Person) {
        let is_new = self.call.as_ref().is_none_or(|call| call.id != news.id);
        if is_new {
            if matches!(news.phase, Phase::Ended(_)) {
                return;
            }
            // Two sounds at once help nobody.
            self.playback = None;
            self.close_video();
            if !self.recorded.is_idle() {
                self.cancel_recording();
            }
            self.close_pages();
            self.call_page = true;
        }
        let old = self.call.take().filter(|_| !is_new);
        let (muted, pictures, theirs, mine) = match old {
            Some(old) => (old.muted, old.pictures, old.theirs, old.mine),
            None => Default::default(),
        };
        let Call { id, incoming, video, phase, .. } = news;
        let call = LiveCall { id, person, incoming, video, phase, muted, pictures, theirs, mine };
        // Tests stay silent.
        ring(call.is_ringing_here() && !self.options.tone);
        if is_new && call.is_ringing_here() {
            self.show_ringing(&call);
        }
        let wait = if call.is_over() { LINGER } else { 500 };
        self.call = Some(call);
        unsafe { SetTimer(Some(self.hwnd), CALL_TIMER, wait, None) };
        self.place_boxes();
        self.redraw();
    }

    /// Brings the window out without taking the keyboard from other work.
    fn show_ringing(&mut self, call: &LiveCall) {
        let name = call.person.name();
        let face = self.images.get(&Key::Profile(call.person.jid.clone()));
        if let Some(tray) = &mut self.tray {
            tray.notify(&name, "is calling you", face);
            self.alert_chat = None;
        }
        unsafe {
            let hidden = !IsWindowVisible(self.hwnd).as_bool();
            if hidden || IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            // On top for a moment, so it is not left behind other windows.
            for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
                let _ = SetWindowPos(self.hwnd, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Counts the seconds of a call, and clears one that is over.
    pub(super) fn call_tick(&mut self) {
        let Some(call) = &self.call else { return };
        if call.is_over() {
            self.call = None;
            self.call_page = false;
            self.place_boxes();
        } else {
            unsafe { SetTimer(Some(self.hwnd), CALL_TIMER, 500, None) };
        }
        self.redraw();
    }

    pub(super) fn press_call(&mut self, press: calls::Press) {
        match press {
            calls::Press::Close if self.call_page => self.call_page = false,
            calls::Press::Close => self.calls_page = None,
            calls::Press::CallBack(index) => {
                let person = self.calls_page.as_ref().and_then(|page| page.calls.get(index));
                if let Some(jid) = person.map(|call| call.person.jid.clone()) {
                    self.call_person(jid, false);
                }
            }
            calls::Press::Person(index) => {
                let person = self.calls_page.as_ref().and_then(|page| page.calls.get(index));
                if let Some(jid) = person.map(|call| call.person.jid.clone()) {
                    self.close_pages();
                    self.open_person(jid);
                }
            }
            calls::Press::Turn => self.tell(Command::TurnPicture),
            calls::Press::Answer { .. } | calls::Press::HangUp | calls::Press::Mute | calls::Press::Camera => {
                let Some(call) = self.call.as_mut().filter(|call| !call.is_over()) else { return };
                let id = call.id.clone();
                ring(false);
                match press {
                    calls::Press::Answer { video } => {
                        call.phase = Phase::Connecting;
                        self.tell(Command::Answer { id, video });
                    }
                    calls::Press::Camera => {
                        let on = !call.pictures.mine;
                        self.tell(Command::Camera(on));
                    }
                    calls::Press::Mute => {
                        call.muted = !call.muted;
                        let muted = call.muted;
                        self.tell(Command::Mute(muted));
                    }
                    _ => self.tell(Command::HangUp { id }),
                }
            }
        }
        self.place_boxes();
        self.redraw();
    }
}

impl App {
    pub(super) fn pictures_changed(&mut self, pictures: Pictures) {
        let Some(call) = &mut self.call else { return };
        call.pictures = pictures;
        if !pictures.mine {
            call.mine = None;
        }
        if !pictures.theirs {
            call.theirs = None;
        }
    }

    /// A new picture of a video call. Returns whether it has to be drawn now:
    /// your own waits for theirs, which come as often.
    pub(super) fn picture_arrived(&mut self, mine: bool, picture: Picture) -> bool {
        let id = self.images.new_id();
        let Some(call) = self.call.as_mut().filter(|call| !call.is_over()) else { return false };
        let Picture { width, height, data } = picture;
        let pixels = Some(Rc::new(Pixels { id, width, height, data }));
        if mine {
            if call.pictures.mine {
                call.mine = pixels;
            }
            return self.call_page && call.theirs.is_none();
        }
        // A picture says more than what was announced.
        call.pictures.theirs = true;
        call.theirs = pixels;
        self.call_page
    }
}

/// Windows' own sound for calls, following the user's sound settings.
pub(super) fn ring(on: bool) {
    unsafe {
        let _ = if on {
            PlaySoundW(w!("Notification.Looping.Call"), None, SND_ALIAS | SND_ASYNC | SND_LOOP | SND_NODEFAULT)
        } else {
            PlaySoundW(PCWSTR::null(), None, Default::default())
        };
    }
}

//! Calls: ringing, answering, and the page that shows them.

use std::rc::Rc;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_LOOP, SND_NODEFAULT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::core::{PCWSTR, Result, w};

use super::super::calls::{self, CallsPage, LiveCall};
use super::super::forward::{CallWith, ForwardPage};
use super::super::images::{Key, Pixels};
use super::actions::{Modal, copy_text};
use super::{App, CALL_TIMER, Event, clock};
use crate::link::{Call, Command, Crowd, Phase, Pictures};
use crate::live_video::Picture;
use crate::store::people::Person;

/// How long the words of an ended call stay on the screen.
const LINGER: u32 = 2_500;
/// WhatsApp's limit, without you.
const MOST_CALLED: usize = 31;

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
        let Some(chat) = self.chats.iter().find(|chat| Some(chat.id) == open) else { return };
        let jid = chat.jid.clone();
        self.call_person(jid, video);
    }

    fn call_person(&mut self, jid: String, video: bool) {
        if self.call.as_ref().is_some_and(|call| !call.is_over()) {
            self.call_page = true;
            self.place_boxes();
            return self.redraw();
        }
        if jid.ends_with("@g.us") {
            // One press must not ring everybody.
            let name = self.chats.iter().find(|chat| chat.jid == jid).map_or_else(|| "this group".into(), |chat| chat.name.clone());
            self.modal = Some(Modal::ConfirmGroupCall { jid, name, video });
            return;
        }
        self.tell(Command::Call { jid, video });
    }

    pub(super) fn choose_for_call(&self, with: CallWith) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.saved_contacts().map(|people| Event::PeopleForCall { people, with })));
    }

    pub(super) fn people_for_call(&mut self, mut people: Vec<Person>, with: CallWith) -> Result<()> {
        if with == CallWith::More && let Some(call) = &self.call {
            people.retain(|person| !call.crowd.people.iter().any(|one| one.here && one.jid == person.jid));
        }
        if people.is_empty() {
            self.notice = Some("There is nobody to choose. Your contacts may not have arrived from your phone yet.".into());
            return Ok(());
        }
        self.close_pages();
        self.forward = Some(ForwardPage::to_call(people, with));
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        Ok(())
    }

    pub(super) fn call_people(&mut self, people: Vec<String>, with: CallWith) {
        let is_running = self.call.as_ref().is_some_and(|call| !call.is_over());
        self.call_page = is_running;
        self.place_boxes();
        match with {
            _ if people.is_empty() => {}
            _ if people.len() > MOST_CALLED => self.notice = Some(format!("A call takes up to {MOST_CALLED} others.")),
            CallWith::New { .. } if is_running => self.notice = Some("You are already in a call.".into()),
            CallWith::New { video } => self.tell(Command::CallMany { people, video }),
            CallWith::More => self.tell(Command::CallMore { people }),
        }
        self.redraw();
    }

    pub(super) fn look_at_call(&mut self, address: String, video: bool) {
        self.notice = Some("Looking at the call…".into());
        self.tell(Command::LookAtCall { address, video });
        self.redraw();
    }

    pub(super) fn call_link_made(&mut self, address: &str) {
        self.notice = Some(match copy_text(self.hwnd, address) {
            Ok(()) => "The call link is copied. Send it to whoever should join.".into(),
            Err(_) => address.to_owned(),
        });
    }

    pub(super) fn crowd_changed(&mut self, crowd: Crowd) {
        if let Some(call) = &mut self.call {
            call.others.retain(|(who, ..)| crowd.people.iter().any(|one| one.here && one.address == *who));
            call.crowd = crowd;
            self.redraw();
        }
    }

    pub(super) fn call_changed(&mut self, news: Call) {
        // The person is read from the store; the call shows when they arrive.
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.caller(&news.jid).map(|person| Event::Call { news, person }));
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
        let Call { id, incoming, video, phase, .. } = news;
        let call = match old {
            Some(old) => LiveCall { person, video, phase, ..old },
            None => LiveCall {
                id,
                person,
                incoming,
                video,
                phase,
                muted: false,
                pictures: Pictures::default(),
                theirs: None,
                mine: None,
                crowd: Crowd::default(),
                others: Vec::new(),
            },
        };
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
        let Some(call) = &mut self.call else { return };
        // Whoever turned their camera off sends no more.
        call.others.retain(|(.., came)| came + 4 > clock::now());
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
            calls::Press::New => self.modal = Some(Modal::NewCall),
            calls::Press::More => self.choose_for_call(CallWith::More),
            calls::Press::Screen => {
                let on = self.call.as_ref().is_some_and(|call| !call.pictures.screen);
                self.tell(Command::Screen(on));
            }
            calls::Press::Hand => {
                let up = self.call.as_ref().is_some_and(|call| !call.crowd.hand);
                self.tell(Command::Hand(up));
            }
            calls::Press::Admit(let_in) => {
                // Shown at once; the call says who still waits.
                let first = self.call.as_mut().filter(|call| !call.crowd.waiting.is_empty()).map(|call| call.crowd.waiting.remove(0));
                if let Some((address, _)) = first {
                    self.tell(Command::Admit { address, let_in });
                }
            }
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
                        // While the screen is shown this goes over to the camera.
                        let on = !call.pictures.mine || call.pictures.screen;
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
    pub(super) fn picture_arrived(&mut self, mine: bool, from: Option<String>, picture: Picture) -> bool {
        let id = self.images.new_id();
        let Some(call) = self.call.as_mut().filter(|call| !call.is_over()) else { return false };
        let Picture { width, height, data } = picture;
        let pixels = Some(Rc::new(Pixels { id, width, height, data }));
        if mine {
            if call.pictures.mine {
                call.mine = pixels;
            }
            return self.call_page && call.theirs.is_none() && call.others.is_empty();
        }
        if let (Some(from), Some(pixels)) = (from, &pixels) {
            let (pixels, now) = (pixels.clone(), clock::now());
            match call.others.iter_mut().find(|(who, ..)| *who == from) {
                Some(one) => (one.1, one.2) = (pixels, now),
                None => call.others.push((from, pixels, now)),
            }
            return self.call_page;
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

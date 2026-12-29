//! Sending things that are not files: people, places, a picture of the
//! screen, and the same words to several people.

use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionAccuracy};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNORMAL, SetTimer};
use windows::core::{Result, w};

use super::super::forward::ForwardPage;
use super::actions::Modal;
use super::{App, CLIP_TIMER, Event};
use crate::link::{Command, Update};
use crate::store::people::Person;
use crate::store::{Kind, Media, NewMessage};
use crate::text::parts::{self, Card};

/// How often the clipboard is looked at while a picture of the screen is
/// being taken, and how many times.
const LOOK: u32 = 300;
const LOOKS: u32 = 400;

impl App {
    /// Lets Windows' own tool cut a piece out of the screen. It puts it on the
    /// clipboard, where it is waited for.
    pub(super) fn cut_screen(&mut self) {
        self.clip = Some((unsafe { GetClipboardSequenceNumber() }, LOOKS));
        unsafe {
            ShellExecuteW(None, w!("open"), w!("ms-screenclip:"), None, None, SW_SHOWNORMAL);
            SetTimer(Some(self.hwnd), CLIP_TIMER, LOOK, None);
        }
    }

    pub(super) fn look_at_clipboard(&mut self) {
        let Some((before, left)) = self.clip.take() else { return };
        if unsafe { GetClipboardSequenceNumber() } != before {
            self.attach_clipboard();
            self.show_window();
        } else if left > 0 {
            self.clip = Some((before, left - 1));
            unsafe { SetTimer(Some(self.hwnd), CLIP_TIMER, LOOK, None) };
        }
    }

    /// The phone's contacts, to share some of them here.
    pub(super) fn pick_contacts(&self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.saved_contacts().map(|people| Event::PeopleToShare { chat_id, people })));
    }

    pub(super) fn people_to_share(&mut self, chat_id: i64, people: Vec<Person>) -> Result<()> {
        if people.is_empty() {
            self.notice = Some("Your contacts have not arrived from your phone yet.".into());
            return Ok(());
        }
        self.choose_on(ForwardPage::to_share(people, chat_id))
    }

    /// The words in the box, for several people at once.
    pub(super) fn send_to_several(&mut self) -> Result<()> {
        let words = self.composer.text()?.trim().to_owned();
        if words.is_empty() {
            self.notice = Some("Write the message first, then choose who gets it.".into());
            return Ok(());
        }
        self.choose_on(ForwardPage::of_words(words))
    }

    fn choose_on(&mut self, page: ForwardPage) -> Result<()> {
        self.emoji = None;
        self.forward = Some(page);
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        self.redraw();
        Ok(())
    }

    pub(super) fn send_words(&mut self, words: String, chats: &[i64]) -> Result<()> {
        for chat_id in chats {
            let (chat_id, text) = (*chat_id, words.clone());
            if self.backend.is_some() {
                self.tell(Command::Send { chat_id, text, reply_to: None, mentions: Vec::new(), card: None });
            } else {
                self.store_locally(NewMessage { chat_id, text, ..Default::default() }, None);
            }
        }
        self.notice = Some(format!("Sent to {} chats, to each by itself.", chats.len()));
        self.clear_composer()
    }

    pub(super) fn send_cards(&self, chat_id: i64, people: &[Person]) {
        let card = |person: &Person| Card { name: person.name(), number: person.number().unwrap_or_default(), jid: person.jid.clone() };
        let cards: Vec<Card> = people.iter().map(card).collect();
        if self.backend.is_some() {
            return self.tell(Command::Cards { chat_id, cards });
        }
        let text = cards.iter().map(|card| card.name.as_str()).collect::<Vec<_>>().join(", ");
        let media = Media { extra: parts::cards_text(&cards), ..Default::default() };
        self.store_locally(NewMessage { chat_id, kind: Kind::Contact, text, media, ..Default::default() }, None);
    }

    /// Asks Windows where this computer is; the user agrees before it is sent.
    pub(super) fn find_place(&mut self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        self.notice = Some("Finding where you are…".into());
        let notifier = self.notifier.clone();
        std::thread::spawn(move || {
            notifier.send(match locate() {
                Ok(Some((latitude, longitude, metres))) => Event::Located { chat_id, latitude, longitude, metres },
                Ok(None) => Event::Update(Update::Notice(
                    "Windows does not give apps your location. Allow it under Settings, Privacy, Location.".into(),
                )),
                Err(_) => Event::Update(Update::Notice("Windows could not find where you are.".into())),
            });
        });
    }

    pub(super) fn located(&mut self, chat_id: i64, latitude: f64, longitude: f64, metres: f64) {
        self.notice = None;
        self.ask(Modal::ConfirmPlace { chat_id, latitude, longitude, metres });
    }

    pub(super) fn send_place(&self, chat_id: i64, latitude: f64, longitude: f64) {
        if self.backend.is_some() {
            return self.tell(Command::Place { chat_id, latitude, longitude });
        }
        let media = Media { extra: parts::place_text(latitude, longitude), title: "Location".into(), ..Default::default() };
        self.store_locally(NewMessage { chat_id, kind: Kind::Location, media, ..Default::default() }, None);
    }
}

fn locate() -> Result<Option<(f64, f64, f64)>> {
    if Geolocator::RequestAccessAsync()?.join()? != GeolocationAccessStatus::Allowed {
        return Ok(None);
    }
    let finder = Geolocator::new()?;
    finder.SetDesiredAccuracy(PositionAccuracy::High)?;
    let found = finder.GetGeopositionAsync()?.join()?.Coordinate()?;
    let place = found.Point()?.Position()?;
    Ok(Some((place.Latitude, place.Longitude, found.Accuracy()?)))
}

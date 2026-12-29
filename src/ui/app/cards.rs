//! The card for a link being written.

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::Result;

use super::super::settings::Switch;
use super::actions::ATTACHED;
use super::{App, Event, LINK_TIMER};
use crate::link::{Card, Command};
use crate::text::links::first_web;

/// Pause in typing after which a link is taken as finished.
const PAUSE: u32 = 700;

impl App {
    /// Watches for a link while writing.
    pub(super) fn note_link(&mut self) -> Result<()> {
        let text = self.composer.text()?;
        let address = first_web(&text).map(|link| link.address).filter(|address| address.starts_with("https://"));
        if address != self.linked {
            self.linked = address;
            if self.card.take().is_some() {
                self.place_boxes();
                self.redraw();
            }
            unsafe { SetTimer(Some(self.hwnd), LINK_TIMER, PAUSE, None) };
        }
        Ok(())
    }

    pub(super) fn ask_for_card(&mut self) {
        if !self.settings.is_on(Switch::Previews) {
            return;
        }
        if let Some(address) = self.linked.clone().filter(|address| self.card_closed.as_ref() != Some(address)) {
            self.tell(Command::Preview { address });
        }
    }

    pub(super) fn page_read(&mut self, address: String, card: Option<Card>) {
        let Some(card) = card else { return };
        let notifier = self.notifier.clone();
        match card.picture.clone() {
            Some(data) => self.decoder.small(data, move |picture| {
                notifier.send(Event::CardReady { address, card: Card { picture, ..card } });
            }),
            None => self.card_ready(address, card),
        }
    }

    /// Shows a card, unless the link has changed or been sent meanwhile.
    pub(super) fn card_ready(&mut self, address: String, card: Card) {
        if self.linked.as_ref() != Some(&address) || self.card_closed.as_ref() == Some(&address) {
            return;
        }
        if self.attachment.is_none() && let Some(picture) = card.picture.clone() {
            self.images.forget(&ATTACHED);
            let notifier = self.notifier.clone();
            self.decoder.decode(ATTACHED, picture, move |key, pixels| {
                notifier.send(Event::Image { key, pixels });
            });
        }
        self.card = Some(card);
        self.place_boxes();
        self.redraw();
    }

    /// The card to send with this text, if it still holds the same link.
    pub(super) fn card_for(&mut self, text: &str) -> Option<Card> {
        let address = first_web(text).map(|link| link.address);
        self.card.take().filter(|_| address.is_some() && address == self.linked)
    }

    pub(super) fn dismiss_card(&mut self) {
        self.card = None;
        self.card_closed = self.linked.clone();
    }

    pub(super) fn forget_link(&mut self) {
        (self.linked, self.card, self.card_closed) = (None, None, None);
        let _ = unsafe { KillTimer(Some(self.hwnd), LINK_TIMER) };
    }
}

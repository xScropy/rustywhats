//! The gallery page, and downloads that need no click.

use super::super::gallery::{self, GalleryPage};
use super::{App, Event, main_area};
use crate::link::State;
use crate::store::shelves::Shelf;

const SHELF_PAGE: usize = 120;

impl App {
    pub(super) fn open_gallery(&mut self, chat_id: i64, title: String, shelf: Shelf) {
        self.gallery = Some(GalleryPage::new(chat_id, title, shelf));
        self.place_boxes();
        self.redraw();
    }

    /// Every message with a star, of all chats.
    pub(super) fn open_starred(&mut self) {
        let mut page = GalleryPage::new(0, "Starred messages".into(), Shelf::Starred);
        page.chats = self.chats.iter().map(|chat| (chat.id, chat.name.clone())).collect();
        self.gallery = Some(page);
    }

    /// Asks for the next part of the gallery once its end is near.
    pub(super) fn fill_gallery(&mut self) {
        let main = main_area(self.areas());
        let Some(page) = self.gallery.as_mut().filter(|page| page.wants_more(main)) else { return };
        page.loading = true;
        let (chat_id, shelf, before) = (page.chat_id, page.shelf, page.items.last().map(|message| message.cursor()));
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let found = store.shelf(chat_id, shelf, before, SHELF_PAGE);
            notifier.finish(found.map(|messages| Event::Shelf { chat_id, shelf, before, messages }));
        });
    }

    pub(super) fn press_gallery(&mut self, press: gallery::Press) {
        let Some(page) = &mut self.gallery else { return };
        match press {
            gallery::Press::Close => {
                self.gallery = None;
                self.place_boxes();
                self.redraw();
            }
            gallery::Press::Shelf(shelf) => {
                let (chat_id, title) = (page.chat_id, std::mem::take(&mut page.title));
                self.open_gallery(chat_id, title, shelf);
            }
            gallery::Press::Item(index) => {
                let (chat_id, at) = (page.items[index].chat_id, page.items[index].cursor());
                self.gallery = None;
                self.profile = None;
                self.open_chat(chat_id, Some(at));
                self.redraw();
            }
        }
    }

    /// Fetches the files of messages on screen, as far as the settings allow.
    pub(super) fn fetch_visible(&mut self) {
        if self.state != Some(State::Online) || self.has_page() {
            return;
        }
        // One that may be seen once is opened only by a click.
        for (message_id, kind, size) in self.conversation.without_file() {
            if self.settings.fetches(kind, size) {
                self.fetch_quietly(message_id);
            }
        }
    }
}

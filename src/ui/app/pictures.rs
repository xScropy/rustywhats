//! Loads the pictures that painting asked for.

use super::super::images::Key;
use super::{App, Event};
use crate::store::{Kind, Store};
use crate::ui::clock;

/// A profile picture is checked again after a day.
const FRESH: i64 = 24 * 60 * 60;

impl App {
    pub(super) fn load_images(&mut self) {
        for key in self.images.take_wanted() {
            let (notifier, decoder) = (self.notifier.clone(), self.decoder.clone());
            self.worker.run(move |store| {
                let (data, old) = read(store, &key).unwrap_or_default();
                if old && let Key::Profile(jid) = &key {
                    notifier.send(Event::OldPicture { jid: jid.clone() });
                }
                match data {
                    Some(data) => decoder.decode(key, data, move |key, pixels| {
                        notifier.send(Event::Image { key, pixels });
                    }),
                    None => {
                        if let Key::Sticker(message_id) = key {
                            notifier.send(Event::StickerWanted { message_id });
                        }
                        notifier.send(Event::Image { key, pixels: None });
                    }
                }
            });
        }
    }
}

/// The picture's file, and whether to look for a newer one.
fn read(store: &mut Store, key: &Key) -> crate::store::Result<(Option<Vec<u8>>, bool)> {
    Ok(match key {
        Key::Profile(jid) => match store.picture(jid)? {
            Some(picture) => (picture.data, picture.checked + FRESH < clock::now()),
            None => (None, true),
        },
        Key::Preview(id) => (store.thumb(*id)?, false),
        Key::Photo(id) | Key::Sticker(id) => (store.target(*id)?.file.and_then(|file| std::fs::read(file).ok()), false),
        Key::Tile(id) => {
            // The file is sharper than its preview, if it is a photo and here.
            let target = store.target(*id)?;
            let file = target.file.filter(|_| target.kind == Kind::Photo).and_then(|file| std::fs::read(file).ok());
            (match file {
                Some(file) => Some(file),
                None => store.thumb(*id)?,
            }, false)
        }
        Key::Large(file) | Key::Back(file) | Key::Portrait(file) | Key::StickerFile(file) => (std::fs::read(file).ok(), false),
    })
}

//! The page of downloads and uploads, and where files are saved.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::super::images::Key;
use super::super::transfers::{Press, TransfersPage};
use super::actions::Modal;
use super::{App, Event};
use crate::link::{Command, SAVE_FOLDER};
use crate::store::Kind;

impl App {
    pub(super) fn open_transfers(&mut self) {
        self.transfers_page = Some(TransfersPage::default());
    }

    pub(super) fn save_folder_shown(&self) -> String {
        if self.save_folder.is_empty() { self.media_folder().to_string_lossy().into_owned() } else { self.save_folder.clone() }
    }

    pub(super) fn transfer_moved(&mut self, message_id: i64, up: bool, done: u64, total: u64) {
        if self.transfers.moved(message_id, up, done, total, Instant::now()) {
            // Its name and chat are looked up once.
            let notifier = self.notifier.clone();
            self.worker.run(move |store| {
                let Ok(target) = store.target(message_id) else { return };
                let name = store.media(message_id).map(|media| media.name).unwrap_or_default();
                let name = if name.is_empty() { target.kind.label().to_owned() } else { name };
                let chat = store.person(&target.chat).map(|person| person.name()).unwrap_or_default();
                notifier.send(Event::TransferNamed { message_id, name, jid: target.chat, chat, kind: target.kind });
            });
        }
        self.show_progress(message_id);
    }

    pub(super) fn transfer_named(&mut self, message_id: i64, name: String, jid: &str, chat: String, kind: Kind) {
        // A group is known by its chat only.
        let chat = self.chats.iter().find(|one| one.jid == jid).map_or(chat, |one| one.name.clone());
        self.transfers.name(message_id, name, chat, kind);
        self.redraw();
    }

    pub(super) fn transfer_ended(&mut self, message_id: i64, problem: Option<String>) {
        self.transfers.ended(message_id, problem);
        self.show_progress(message_id);
    }

    /// On the message itself, wherever it is shown.
    fn show_progress(&mut self, message_id: i64) {
        let shown = self.transfers.of(message_id).filter(|one| one.is_running()).map(|one| (one.part(), one.brief()));
        self.conversation.set_progress(message_id, shown.clone());
        for pane in &mut self.panes {
            pane.conversation.set_progress(message_id, shown.clone());
        }
        if self.transfers_page.is_some() {
            self.redraw();
        } else {
            self.redraw_messages();
        }
        self.redraw_panes();
    }

    /// Whether a file is on its way already, so it is not asked for twice.
    pub(super) fn is_coming(&self, message_id: i64) -> bool {
        self.transfers.of(message_id).is_some_and(|one| one.is_running())
    }

    pub(super) fn choose_save_folder(&mut self, folder: Option<PathBuf>) {
        let folder = folder.map(|folder| folder.to_string_lossy().into_owned()).unwrap_or_default();
        self.save_folder.clone_from(&folder);
        self.keep_text(SAVE_FOLDER.into(), folder);
        self.redraw();
    }

    pub(super) fn press_transfers(&mut self, press: Press) {
        match press {
            Press::Close => {
                self.transfers_page = None;
                self.place_boxes();
                self.focus_composer();
            }
            Press::Choose => self.modal = Some(Modal::PickSaveFolder),
            Press::Usual => self.choose_save_folder(None),
            Press::OpenFolder => {
                let folder = PathBuf::from(self.save_folder_shown());
                let _ = std::fs::create_dir_all(&folder);
                super::actions::open_folder(&folder);
            }
            Press::ClearEnded => self.transfers.clear_ended(),
            Press::Stop(message_id) => self.tell(Command::StopMoving { message_id }),
            Press::Again(message_id) => self.tell(Command::Fetch { message_id, asked: true }),
            Press::Open(message_id) | Press::ShowInFolder(message_id) => {
                let (notifier, select) = (self.notifier.clone(), matches!(press, Press::ShowInFolder(_)));
                self.worker.run(move |store| {
                    if let Some(file) = store.target(message_id).ok().and_then(|target| target.file) {
                        notifier.send(Event::FileFound { file: file.into(), select });
                    }
                });
            }
        }
        self.redraw();
    }

    pub(super) fn file_found(&mut self, file: &Path, select: bool) {
        if !file.exists() {
            self.notice = Some("The file is no longer there.".into());
        } else if select {
            super::actions::show_in_folder(file);
        } else {
            self.images.forget(&Key::Large(file.to_string_lossy().into_owned()));
            super::actions::open_file(file.to_owned());
        }
    }
}

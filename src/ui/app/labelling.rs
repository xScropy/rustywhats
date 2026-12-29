//! Labels, answers kept ready, and the look of single chats.

use std::collections::HashMap;

use windows::core::Result;

use super::super::filters::Filter;
use super::super::gallery::GalleryPage;
use super::super::theme::Theme;
use super::actions::Modal;
use super::{App, Event};
use crate::link::Command;
use crate::store::labels::{Label, LabelChange, Labelled, QuickReply, look_setting};
use crate::store::people::Person;
use crate::store::shelves::Shelf;
use crate::store::Store;
use crate::store::worker::Worker;

/// How an answer in the list over the message box is told from a person.
const ANSWER: &str = "answer:";

/// Small things that are read together.
pub(super) struct Extras {
    pub labels: Vec<Label>,
    pub replies: Vec<QuickReply>,
    pub looks: HashMap<i64, u32>,
}

pub(super) fn load(worker: &Worker, notifier: super::Notifier) {
    worker.run(move |store| notifier.finish(read(store)));
}

pub(super) fn read(store: &Store) -> crate::store::Result<Event> {
    let extras = Extras { labels: store.labels()?, replies: store.quick_replies()?, looks: store.looks()? };
    Ok(Event::Extras(Box::new(extras)))
}

/// What is being written after "/" at the very start of a message.
pub(super) fn answer_typed(before_caret: &str) -> Option<&str> {
    let typed = before_caret.strip_prefix('/')?;
    (typed.chars().count() <= 24 && !typed.contains(['\n', '/'])).then_some(typed)
}

impl App {
    pub(super) fn extras_loaded(&mut self, extras: Extras) {
        let is_gone = matches!(self.filter, Filter::Label(key) if !extras.labels.iter().any(|label| label.key == key));
        if is_gone {
            self.filter = Filter::All;
            self.show_chats(true);
        }
        (self.labels, self.replies, self.looks) = (extras.labels, extras.replies, extras.looks);
    }

    /// Asks which labels to put on something.
    pub(super) fn ask_labels(&mut self, what: Labelled) {
        let has: Vec<i64> = match what {
            Labelled::Nothing => None,
            Labelled::Chat(id) => self.chats.iter().find(|chat| chat.id == id).map(|chat| chat.labels.iter().map(|label| label.key).collect()),
            Labelled::Message(id) => self.conversation.message(id).map(|message| message.labels.iter().map(|label| label.key).collect()),
        }
        .unwrap_or_default();
        let labels = self.labels.iter().map(|label| (label.clone(), has.contains(&label.key))).collect();
        self.modal = Some(Modal::Labels { what, labels });
    }

    pub(super) fn change_label(&mut self, change: LabelChange) {
        if self.backend.is_some() {
            return self.tell(Command::Label(change));
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let id = store.free_label_id().unwrap_or(1).to_string();
            notifier.finish(store.change_label(&change, &id).map(|()| Event::Update(crate::link::Update::Changed)));
        });
    }

    pub(super) fn show_label(&mut self, key: i64, messages: bool) {
        let Some(label) = self.labels.iter().find(|label| label.key == key).cloned() else { return };
        self.close_pages();
        if messages {
            let mut page = GalleryPage::new(0, format!("Messages labelled “{}”", label.name), Shelf::Label(key));
            page.chats = self.chats.iter().map(|chat| (chat.id, chat.name.clone())).collect();
            self.gallery = Some(page);
        } else {
            self.filter = Filter::Label(key);
            self.show_chats(false);
            self.notice = Some(format!("Only chats labelled “{}” are listed. Press All chats to see the others.", label.name));
        }
    }

    /// The answers that fit what is typed, as lines of the list that also
    /// shows people.
    pub(super) fn answers(&self) -> Vec<Person> {
        let line = |reply: &QuickReply| Person {
            jid: format!("{ANSWER}{}", reply.id),
            push_name: reply.shortcut.clone(),
            about: reply.text.replace('\n', " "),
            ..Default::default()
        };
        self.replies.iter().map(line).collect()
    }

    /// Writes the chosen answer; `None` if the line is a person.
    pub(super) fn write_answer(&mut self, line: &Person) -> Option<Result<()>> {
        let id = line.jid.strip_prefix(ANSWER)?;
        let text = self.replies.iter().find(|reply| reply.id == id)?.text.clone();
        Some(self.composer.before_caret().map(|before| {
            self.composer.replace_before(before.encode_utf16().count() as i32, &text);
        }))
    }

    pub(super) fn keep_answer(&mut self, shortcut: String, text: String) {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());
        let shortcut = shortcut.trim_start_matches('/').trim().to_owned();
        if shortcut.is_empty() {
            return;
        }
        self.notice = Some(format!("Kept. Write /{shortcut} at the start of a message to use it."));
        self.change_answers(move |store| store.keep_quick_reply(&QuickReply { id: format!("here-{time}"), shortcut, text }));
    }

    pub(super) fn change_answers(&self, change: impl FnOnce(&mut Store) -> crate::store::Result<()> + Send + 'static) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = change(store) {
                notifier.send(Event::Failed(error.to_string()));
            }
        });
        load(&self.worker, self.notifier.clone());
    }

    /// The colours for the messages of a chat.
    pub(super) fn theme_of(&self, chat_id: Option<i64>) -> Theme {
        match chat_id.and_then(|chat_id| self.looks.get(&chat_id)) {
            Some(color) => self.theme.colored(*color),
            None => self.theme,
        }
    }

    /// Only here, unless a look is meant for everyone in the chat.
    pub(super) fn choose_look(&mut self, chat_id: i64, color: Option<u32>) {
        match color {
            Some(color) => drop(self.looks.insert(chat_id, color)),
            None => drop(self.looks.remove(&chat_id)),
        }
        self.keep_text(look_setting(chat_id), color.map(|color| format!("#{color:06x}")).unwrap_or_default());
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_offered_only_at_the_start() {
        assert_eq!((answer_typed("/"), answer_typed("/شك")), (Some(""), Some("شك")));
        assert_eq!((answer_typed("a /b"), answer_typed("/usr/bin"), answer_typed("/a\nb")), (None, None, None));
    }
}

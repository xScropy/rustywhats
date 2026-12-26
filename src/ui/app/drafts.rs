//! What was written in a chat stays with that chat.

use super::actions::{Attachment, Draft};
use super::App;

impl App {
    /// Notes what is in the message box for the open chat, and empties it.
    pub(super) fn keep_draft(&mut self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        self.stop_activity();
        if !self.has_text && !self.drafts.contains_key(&chat_id) && !matches!(self.draft, Draft::Edit { .. }) {
            // Mostly nothing was written, and there is nothing to do.
            let had = self.chats.iter().any(|chat| chat.id == chat_id && !chat.draft.is_empty());
            if !had {
                self.picked.clear();
                return;
            }
        }
        // Words changed in an old message are not a new one.
        let is_edit = matches!(self.draft, Draft::Edit { .. });
        let text = self.composer.text().unwrap_or_default();
        let text = if is_edit || text.trim().is_empty() { String::new() } else { text };
        let named = std::mem::take(&mut self.picked);
        let _ = self.clear_composer();
        let shown = crate::text::mentions::to_send(text.trim(), &[]).0;
        if text.is_empty() {
            self.drafts.remove(&chat_id);
        } else {
            self.drafts.insert(chat_id, (text, named));
        }
        let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id) else { return };
        if chat.draft == shown {
            return;
        }
        chat.draft = shown.clone();
        if self.query.is_empty() {
            self.show_chats(true);
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.set_draft(chat_id, &shown) {
                notifier.send(super::Event::Failed(error.to_string()));
            }
        });
    }

    /// Puts back what was being written in this chat.
    pub(super) fn show_draft(&mut self, chat_id: i64) {
        let kept = self.drafts.remove(&chat_id).or_else(|| {
            // From before RustyWhats was last closed.
            let chat = self.chats.iter().find(|chat| chat.id == chat_id)?;
            Some((chat.draft.clone(), Vec::new())).filter(|(text, _)| !text.is_empty())
        });
        let Some((text, named)) = kept else { return };
        self.picked = named;
        self.composer.insert(&text);
        self.has_text = true;
        let _ = self.update_mentions();
        let _ = self.composer.text_changed();
        let _ = self.note_link();
    }

    /// The message was sent: nothing is left to keep.
    pub(super) fn forget_draft(&mut self, chat_id: i64) {
        self.drafts.remove(&chat_id);
        let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id) else { return };
        if !std::mem::take(&mut chat.draft).is_empty() {
            self.show_chats(true);
            self.worker.run(move |store| {
                let _ = store.set_draft(chat_id, "");
            });
        }
    }

    pub(super) fn has_photo(&self) -> bool {
        let all = self.attachment.iter().chain(&self.more);
        all.into_iter().any(|attachment| matches!(attachment, Attachment::Photo(_)))
    }
}

//! Mentioning people while writing in a group.

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::Result;

use super::super::mention_list::MentionList;
use super::super::settings::Switch;
use super::{App, Event, labelling};
use crate::store::people::Person;
use crate::text::mentions;

/// The first line of the list: every member at once.
fn everyone() -> Person {
    Person { jid: mentions::EVERYONE.into(), push_name: "all".into(), about: "Everyone in the group".into(), ..Default::default() }
}

impl App {
    pub(super) fn load_members(&self, chat_id: i64) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.members(chat_id).map(|people| Event::Members { chat_id, people }));
        });
    }

    /// Opens, narrows or closes the list as the text changes, and colours the
    /// names that will be sent as mentions.
    pub(super) fn update_mentions(&mut self) -> Result<()> {
        let before = self.composer.before_caret()?;
        let list = if let Some(typed) = labelling::answer_typed(&before).filter(|_| !self.replies.is_empty()) {
            MentionList::new(&self.answers(), typed)
        } else if self.members.is_empty() {
            None
        } else {
            mentions::being_typed(&before)
                // A name already picked and complete needs no list.
                .filter(|(_, typed)| !self.picked.iter().any(|(name, _)| typed.trim_end() == name))
                .and_then(|(_, typed)| {
                    let mut people = vec![everyone()];
                    people.extend_from_slice(&self.members);
                    MentionList::new(&people, typed)
                })
        };
        if list.is_some() || self.mention_list.is_some() {
            self.composer.set_list_open(list.is_some());
            self.mention_list = list;
            self.redraw_messages();
        }
        if self.picked.is_empty() {
            return Ok(());
        }
        let text = self.composer.text()?;
        let units = |text: &str| text.encode_utf16().count() as i32;
        let mut ranges = Vec::new();
        for (name, _) in &self.picked {
            let shown = format!("@{name}");
            for (at, _) in text.match_indices(&shown) {
                let start = units(&text[..at]);
                ranges.push((start, start + units(&shown)));
            }
        }
        self.composer.mark(&ranges, self.theme.accent, self.theme.ink)
    }

    /// Looks for words that seem wrong, after a pause in typing.
    pub(super) fn check_words(&mut self) {
        let text = if self.settings.is_on(Switch::Spelling) { self.composer.text().unwrap_or_default() } else { String::new() };
        if text.is_empty() {
            return self.words_checked("", &[]);
        }
        let notifier = self.notifier.clone();
        std::thread::spawn(move || {
            let ready = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let ranges = crate::spelling::wrong(&text);
            notifier.send(Event::Misspelt { text, ranges });
            if ready.is_ok() {
                unsafe { CoUninitialize() };
            }
        });
    }

    pub(super) fn words_checked(&mut self, text: &str, ranges: &[(i32, i32)]) {
        // More may have been written meanwhile; that is checked next.
        let is_same = text.is_empty() || self.composer.text().is_ok_and(|now| now == text);
        if is_same && self.misspelt != ranges {
            self.misspelt = ranges.to_vec();
            let _ = self.composer.underline(ranges);
        }
    }

    pub(super) fn close_mentions(&mut self) {
        if self.mention_list.take().is_some() {
            self.composer.set_list_open(false);
            self.redraw_messages();
        }
    }

    /// Writes the chosen person's name in place of what was typed.
    pub(super) fn pick_mention(&mut self, row: Option<usize>) -> Result<()> {
        let Some(mut list) = self.mention_list.take() else { return Ok(()) };
        list.selected = row.unwrap_or(list.selected);
        self.composer.set_list_open(false);
        if let Some(written) = list.chosen().cloned().and_then(|line| self.write_answer(&line)) {
            written?;
            self.has_text = true;
            self.composer.text_changed()?;
            self.focus_composer();
            self.redraw();
            return Ok(());
        }
        let before = self.composer.before_caret()?;
        if let (Some(person), Some((_, typed))) = (list.chosen(), mentions::being_typed(&before)) {
            let (name, jid) = (person.name().trim_start_matches('+').to_owned(), person.jid.clone());
            let units = typed.encode_utf16().count() as i32 + 1;
            // Two people can share a name; the one picked last is meant.
            self.picked.retain(|(known, _)| *known != name);
            self.picked.push((name.clone(), jid));
            self.composer.replace_before(units, &mentions::in_box(&name));
        }
        // The change notice arrives while the app is busy, so do it here.
        self.has_text = true;
        self.update_mentions()?;
        self.composer.text_changed()?;
        self.focus_composer();
        self.redraw();
        Ok(())
    }
}

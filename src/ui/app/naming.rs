//! Mentioning people while writing in a group.

use windows::core::Result;

use super::super::mention_list::MentionList;
use super::{App, Event};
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
        let list = if self.members.is_empty() {
            None
        } else {
            let before = self.composer.before_caret()?;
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

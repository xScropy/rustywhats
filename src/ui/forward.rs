//! Choosing chats to forward a message to, or people who see a status.

use windows::core::Result;

use super::avatar;
use super::canvas::{Canvas, Rect};
use super::images::Images;
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;
use crate::store::Chat;
use crate::store::people::Person;
use crate::text::direction::normalize_for_search;

/// WhatsApp's own limit for one forward.
pub const MOST: usize = 5;
/// The same words to more people at once look like advertising to WhatsApp.
pub const MOST_WORDS: usize = 20;
const ROW: f32 = 54.0;
const TOP: f32 = 112.0;
const BOTTOM: f32 = 70.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    Chat(i64),
    /// Everyone, when choosing people.
    All,
    Plain,
    Send,
}

/// What a choice of people is for, when they are to be called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallWith {
    New { video: bool },
    /// Into the call that is going on.
    More,
}

pub struct ForwardPage {
    pub messages: Vec<i64>,
    /// Send them without saying that they were forwarded.
    pub plain: bool,
    pub chosen: Vec<i64>,
    /// For a status: the contacts to choose from, in place of the chats.
    people: Option<Vec<Chat>>,
    /// The group these people will be added to; without one they are for a
    /// status.
    pub group: Option<i64>,
    /// They will make up a new group.
    pub for_new: bool,
    /// They are shared as contacts with this chat.
    pub share_with: Option<i64>,
    /// They are called together.
    pub call: Option<CallWith>,
    /// These words go to each of the chats chosen.
    pub words: Option<String>,
    filter: String,
    scroll: f32,
}

impl ForwardPage {
    pub fn new(messages: Vec<i64>) -> Self {
        Self { messages, plain: false, chosen: Vec::new(), people: None, group: None, for_new: false, share_with: None, call: None, words: None, filter: String::new(), scroll: 0.0 }
    }

    pub fn to_group(people: Vec<Person>, chat_id: i64) -> Self {
        Self { group: Some(chat_id), ..Self::of_people(people, &[]) }
    }

    pub fn to_share(people: Vec<Person>, chat_id: i64) -> Self {
        Self { share_with: Some(chat_id), ..Self::of_people(people, &[]) }
    }

    pub fn to_call(people: Vec<Person>, call: CallWith) -> Self {
        Self { call: Some(call), ..Self::of_people(people, &[]) }
    }

    pub fn of_words(words: String) -> Self {
        Self { words: Some(words), ..Self::new(Vec::new()) }
    }

    /// How many chats may be chosen.
    pub fn most(&self) -> usize {
        if self.words.is_some() { MOST_WORDS } else { MOST }
    }

    pub fn to_new_group(people: Vec<Person>) -> Self {
        Self { for_new: true, ..Self::of_people(people, &[]) }
    }

    pub fn of_people(people: Vec<Person>, chosen: &[String]) -> Self {
        let row = |(id, person): (usize, Person)| Chat {
            id: id as i64,
            name: person.name(),
            jid: person.jid,
            ..Default::default()
        };
        let people: Vec<Chat> = people.into_iter().enumerate().map(row).collect();
        let chosen = people.iter().filter(|row| chosen.contains(&row.jid)).map(|row| row.id).collect();
        Self { chosen, people: Some(people), ..Self::new(Vec::new()) }
    }

    /// The people chosen, or nothing if this page is for forwarding.
    pub fn chosen_people(&self) -> Option<Vec<String>> {
        let people = self.people.as_ref()?;
        Some(people.iter().filter(|row| self.chosen.contains(&row.id)).map(|row| row.jid.clone()).collect())
    }

    pub fn is_of_people(&self) -> bool {
        self.people.is_some()
    }

    /// Chooses everyone shown, or no one if they all are already.
    pub fn toggle_all(&mut self) {
        let shown: Vec<i64> = self.shown(&[]).map(|row| row.id).collect();
        if shown.iter().all(|id| self.chosen.contains(id)) {
            self.chosen.retain(|id| !shown.contains(id));
        } else {
            self.chosen.retain(|id| !shown.contains(id));
            self.chosen.extend(shown);
        }
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = normalize_for_search(text.trim());
        self.scroll = 0.0;
    }

    /// Adds or removes a chat; returns false when no more can be added.
    pub fn toggle(&mut self, chat_id: i64) -> bool {
        if let Some(at) = self.chosen.iter().position(|chosen| *chosen == chat_id) {
            self.chosen.remove(at);
            return true;
        }
        let room = self.people.is_some() || self.chosen.len() < self.most();
        if room {
            self.chosen.push(chat_id);
        }
        room
    }

    fn shown<'a>(&'a self, chats: &'a [Chat]) -> impl Iterator<Item = &'a Chat> {
        self.people.as_deref().unwrap_or(chats).iter().filter(|chat| normalize_for_search(&chat.name).contains(&self.filter))
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 460.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y, width, height: area.height }
    }

    fn list(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { y: column.y + TOP, height: (column.height - TOP - BOTTOM).max(0.0), ..column }
    }

    fn filter_box(area: Rect) -> Rect {
        Rect { y: area.y + 62.0, height: 38.0, ..Self::column(area) }
    }

    /// Where the text box for searching goes.
    pub fn field_area(area: Rect) -> Rect {
        let place = Self::filter_box(area);
        Rect { x: place.x + 38.0, y: place.y + 8.0, width: place.width - 50.0, height: 24.0 }
    }

    /// Adding every contact to a group is never meant.
    fn has_all(&self) -> bool {
        self.people.is_some() && self.group.is_none() && !self.for_new && self.share_with.is_none()
    }

    fn all(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { x: column.x + column.width - 130.0, y: area.y + 14.0, width: 90.0, height: 34.0 }
    }

    fn plain_place(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { x: column.x + column.width - 224.0, y: area.y + 14.0, width: 184.0, height: 34.0 }
    }

    fn send(area: Rect) -> Rect {
        let column = Self::column(area);
        Rect { x: column.x, y: column.bottom() - 56.0, width: column.width, height: 42.0 }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    pub fn scroll_by(&mut self, delta: f32, area: Rect, chats: &[Chat]) {
        let content = self.shown(chats).count() as f32 * ROW;
        self.scroll = (self.scroll + delta).clamp(0.0, (content - Self::list(area).height).max(0.0));
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect, chats: &[Chat]) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if self.has_all() && Self::all(area).contains(x, y) {
            return Some(Press::All);
        }
        if self.people.is_none() && self.words.is_none() && Self::plain_place(area).contains(x, y) {
            return Some(Press::Plain);
        }
        if Self::send(area).contains(x, y) && !self.chosen.is_empty() {
            return Some(Press::Send);
        }
        let list = Self::list(area);
        if !list.contains(x, y) {
            return None;
        }
        let row = ((y - list.y + self.scroll) / ROW) as usize;
        self.shown(chats).nth(row).map(|chat| Press::Chat(chat.id))
    }

    pub fn paint(
        &self,
        canvas: &Canvas,
        engine: &TextEngine,
        images: &Images,
        theme: &Theme,
        area: Rect,
        chats: &[Chat],
    ) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let column = Self::column(area);
        let title = match (self.group, &self.people) {
            _ if self.share_with.is_some() => "Contacts to share",
            _ if self.words.is_some() => "Send to several people",
            _ if self.for_new => "Who will be in the group",
            (Some(_), _) => "Add to the group",
            (None, Some(_)) => "Who will see it",
            (None, None) => "Forward to",
        };
        engine.label(title, Style::Strong, column.width)?.draw(target, column.x, area.y + 20.0, &ink);
        if self.has_all() {
            let all = Self::all(area);
            canvas.fill_rounded(all, 10.0, theme.selected)?;
            let label = engine.label("Everyone", Style::Small, all.width)?;
            label.draw(target, all.x + (all.width - label.width) / 2.0, all.y + 8.0, &ink);
        }
        if self.people.is_none() && self.words.is_none() {
            let place = Self::plain_place(area);
            canvas.fill_rounded(place, 10.0, if self.plain { theme.accent } else { theme.selected })?;
            let label = engine.label("Without “forwarded”", Style::Small, place.width)?;
            let tone = canvas.brush(if self.plain { theme.on_accent } else { theme.ink })?;
            label.draw(target, place.x + (place.width - label.width) / 2.0, place.y + 8.0, &tone);
        }
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        let filter = Self::filter_box(area);
        canvas.fill_rounded(filter, 12.0, theme.field)?;
        engine.label(icon::SEARCH, Style::Icon, 30.0)?.draw(target, filter.x + 11.0, filter.y + 10.0, &muted);

        let list = Self::list(area);
        let first = (self.scroll / ROW) as usize;
        let count = (list.height / ROW) as usize + 2;
        canvas.clipped(list, || {
            for (index, chat) in self.shown(chats).enumerate().skip(first).take(count) {
                let y = list.y + index as f32 * ROW - self.scroll;
                let chosen = self.chosen.contains(&chat.id);
                if chosen {
                    canvas.fill_rounded(Rect { y: y + 2.0, height: ROW - 4.0, ..list }, 8.0, theme.selected)?;
                }
                let face = Rect { x: list.x + 10.0, y: y + 9.0, width: 36.0, height: 36.0 };
                avatar::paint(canvas, engine, images, &chat.jid, &chat.name, face)?;
                engine.label(&chat.name, Style::Body, list.width - 110.0)?.draw(target, list.x + 58.0, y + 16.0, &ink);
                let mark = Rect { x: list.x + list.width - 34.0, y: y + 17.0, width: 20.0, height: 20.0 };
                canvas.fill_rounded(mark, 6.0, if chosen { theme.accent } else { theme.line })?;
                if chosen {
                    let number = self.chosen.iter().position(|id| *id == chat.id).unwrap_or(0) + 1;
                    let number = if self.people.is_some() { "✓".to_owned() } else { number.to_string() };
                    let number = engine.label(&number, Style::Small, 20.0)?;
                    let x = mark.x + (mark.width - number.width) / 2.0;
                    number.draw(target, x, mark.y + 2.0, &canvas.brush(theme.on_accent)?);
                }
            }
            Ok(())
        })?;
        let send = Self::send(area);
        let ready = !self.chosen.is_empty();
        canvas.fill_rounded(send, 10.0, if ready { theme.accent } else { theme.selected })?;
        let text = match self.chosen.len() {
            0 if self.people.is_some() => "Choose at least one person".into(),
            count if self.share_with.is_some() => format!("Share {count}"),
            count if self.words.is_some() && count > 0 => format!("Send to {count}, to each by itself"),
            count if self.for_new => format!("Go on with {count}"),
            count if self.group.is_some() => format!("Add {count}"),
            count if self.people.is_some() => format!("Show it to {count}"),
            0 => format!("Choose up to {} chats", self.most()),
            1 => "Forward to 1 chat".into(),
            count => format!("Forward to {count} chats"),
        };
        let label = engine.label(&text, Style::Strong, send.width)?;
        let tone = canvas.brush(if ready { theme.on_accent } else { theme.muted })?;
        label.draw(target, send.x + (send.width - label.width) / 2.0, send.y + 10.0, &tone);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 335.0, y: 0.0, width: 700.0, height: 700.0 };

    fn chats() -> Vec<Chat> {
        let names = ["سارة أحمد", "Omar", "العائلة", "أحمد", "Lina", "Yusuf", "نورة"];
        let chat = |(id, name): (usize, &&str)| Chat {
            id: id as i64,
            jid: id.to_string(),
            name: name.to_string(),
            ..Default::default()
        };
        names.iter().enumerate().map(chat).collect()
    }

    #[test]
    fn clicks_choose_the_chat_shown_while_searching() {
        let chats = chats();
        let mut page = ForwardPage::new(vec![1]);
        page.set_filter("احمد");
        let list = ForwardPage::list(AREA);
        let second = page.hit(list.x + 20.0, list.y + ROW * 1.5, AREA, &chats);
        assert_eq!(second, Some(Press::Chat(3)));
        assert_eq!(page.hit(list.x + 20.0, list.y + ROW * 2.5, AREA, &chats), None);
    }

    #[test]
    fn everyone_can_be_chosen_at_once_for_a_status() {
        let person = |id: usize| Person { jid: id.to_string(), saved_name: format!("أ{id}"), ..Default::default() };
        let mut page = ForwardPage::of_people((0..9).map(person).collect(), &["3".into(), "gone".into()]);
        assert_eq!(page.chosen_people().unwrap(), ["3"]);
        page.toggle_all();
        assert_eq!(page.chosen_people().unwrap().len(), 9, "no limit as in forwarding");
        page.toggle_all();
        assert!(page.chosen_people().unwrap().is_empty());
        assert!(ForwardPage::new(vec![1]).chosen_people().is_none());
    }

    #[test]
    fn sending_needs_a_choice_and_stops_at_five() {
        let chats = chats();
        let mut page = ForwardPage::new(vec![1]);
        let send = ForwardPage::send(AREA);
        assert_eq!(page.hit(send.x + 5.0, send.y + 5.0, AREA, &chats), None);
        assert!((0..5).all(|id| page.toggle(id)));
        assert!(!page.toggle(5));
        assert!(page.toggle(2), "taking one out is always possible");
        assert!(page.toggle(5));
        assert_eq!(page.chosen, [0, 1, 3, 4, 5]);
        assert_eq!(page.hit(send.x + 5.0, send.y + 5.0, AREA, &chats), Some(Press::Send));
    }
}

//! Statuses and messages for later: what their pages do.

use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows::core::Result;

use super::super::forward::ForwardPage;
use super::super::later::{self, LaterPage};
use super::super::statuses::{self, Mode, StatusPage};
use super::actions::{Attachment, Modal, Next};
use super::{App, Event, PASSING_TIMER, clock, main_area};
use crate::link::{Command, Reply, ONCE_FILE, Photo, Post, Update, Video};
use crate::store::later::Plan;
use crate::store::passing::Purged;
use crate::store::people::Person;
use crate::store::statuses::{Audience, Author};
use crate::store::sync::Unread;
use crate::store::{Kind, NewMessage, Status, Store};
use crate::text::mentions;

/// Who sees your statuses, while the phone has not said.
const PEOPLE: &str = "status.people";

impl App {
    pub(super) fn open_statuses(&mut self) -> Result<()> {
        self.statuses_page = Some(StatusPage::new()?);
        self.load_statuses();
        // Those older than a day go, with the files they left.
        let media = self.media_folder();
        self.worker.run(move |store| {
            for file in store.expire_statuses(clock::now()).unwrap_or_default() {
                // Only copies RustyWhats made itself; never the file you picked.
                if std::path::Path::new(&file).starts_with(&media) {
                    let _ = std::fs::remove_file(file);
                }
            }
        });
        Ok(())
    }

    pub(super) fn load_statuses(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.statuses(clock::now()).map(Event::Statuses)));
    }

    pub(super) fn statuses_loaded(&mut self, authors: Vec<Author>) {
        self.statuses = authors;
        if let Some(StatusPage { mode: Mode::View { sender, .. }, .. }) = &self.statuses_page
            && !self.statuses.iter().any(|author| author.items[0].sender == *sender)
        {
            self.show_status_mode(Mode::List);
        }
    }

    pub(super) fn shown_statuses(&self) -> statuses::Shown<'_> {
        statuses::Shown {
            authors: &self.statuses,
            own: self.own.as_ref(),
            audience: self.audience.as_ref(),
            picked: self.audience_picked,
            quick: &self.conversation.quick,
            art: &self.conversation.art,
            playing: self.playback.as_ref().map(|playback| playback.view()),
        }
    }

    fn show_status_mode(&mut self, mode: Mode) {
        // The sound of a status ends with it.
        let is_status = |id: i64| self.statuses.iter().flat_map(|author| &author.items).any(|item| item.id == id);
        if self.playback.as_ref().is_some_and(|playback| is_status(playback.message_id)) {
            self.playback = None;
        }
        self.play_next = self.play_next.filter(|id| !is_status(*id));
        // A full-size picture takes several megabytes.
        self.forget_status_picture();
        if let Some(page) = &mut self.statuses_page {
            page.mode = mode;
        }
        let _ = self.field.clear();
        self.place_boxes();
        self.focus_field();
        self.status_shown();
        self.redraw();
    }

    fn focus_field(&self) {
        let main = main_area(self.areas());
        if self.statuses_page.as_ref().is_some_and(|page| page.field_area(&self.statuses, main).is_some()) {
            unsafe {
                let _ = SetFocus(Some(self.field.hwnd));
            }
        }
    }

    fn forget_status_picture(&mut self) {
        let file = self
            .statuses_page
            .as_ref()
            .and_then(|page| page.current(&self.statuses))
            .and_then(|(_, item)| item.file.clone());
        if let Some(file) = file {
            self.images.forget(&super::Key::Large(file));
        }
    }

    /// Fetches the status now on screen and tells its author it was seen.
    fn status_shown(&mut self) {
        let Some((author, item)) = self.statuses_page.as_ref().and_then(|page| page.current(&self.statuses)) else {
            return;
        };
        let (id, is_me) = (item.id, author.is_me);
        let wants_file = item.kind == Kind::Photo && item.file.is_none();
        let unseen = !is_me && item.status != Status::Read;
        let (chat_id, seen) = (item.chat_id, Unread { sender: item.sender.clone(), remote_id: item.remote_id.clone() });
        if wants_file {
            self.fetch_quietly(id);
        }
        if !unseen {
            return;
        }
        for item in self.statuses.iter_mut().flat_map(|author| &mut author.items) {
            if item.id == id {
                item.status = Status::Read;
            }
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.mark_seen(id) {
                notifier.send(Event::Failed(error.to_string()));
            }
        });
        self.tell(Command::Read { chat_id, messages: vec![seen] });
    }

    pub(super) fn close_statuses(&mut self) {
        let Some(page) = &self.statuses_page else { return };
        match page.mode {
            Mode::List => {
                self.statuses_page = None;
                self.place_boxes();
                self.redraw();
            }
            _ => {
                self.new_status = None;
                self.show_status_mode(Mode::List);
            }
        }
    }

    pub(super) fn press_statuses(&mut self, press: statuses::Press) -> Result<()> {
        use statuses::Press::*;
        let Some(page) = &self.statuses_page else { return Ok(()) };
        let current = page.current(&self.statuses).map(|(author, item)| (author.items.len(), item.clone()));
        match press {
            Close => self.close_statuses(),
            Write => {
                self.new_status = None;
                self.ask_audience();
                self.show_status_mode(Mode::New { tint: 0, has_picture: false });
            }
            PickFile => self.modal = Some(Modal::PickStatusFile),
            Author(index) => {
                if let Some(author) = self.statuses.get(index) {
                    let (sender, at) = (author.items[0].sender.clone(), author.first_new());
                    self.show_status_mode(Mode::View { sender, at });
                }
            }
            Next | Previous => self.turn_status(press == Next),
            Watch => {
                if let Some((_, item)) = current {
                    match item.kind {
                        Kind::Voice => self.hear_status(item.id, item.file),
                        _ => self.watch_status(item.id, item.file),
                    }
                }
            }
            Viewers => {
                if let Some((_, item)) = current {
                    self.show_info(item.id);
                }
            }
            Delete => {
                if let Some((_, item)) = current {
                    self.modal = Some(Modal::ConfirmDeleteStatus { message_id: item.id });
                }
            }
            Quick(index) => {
                if let Some((_, item)) = current {
                    let mine = item.reactions.iter().any(|reaction| reaction.mine && reaction.emoji == self.conversation.quick[index]);
                    let emoji = if mine { String::new() } else { self.conversation.quick[index].clone() };
                    self.act(Command::React { message_id: item.id, emoji });
                }
            }
            Tint(tint) => {
                if let Some(StatusPage { mode: Mode::New { tint: old, .. }, .. }) = &mut self.statuses_page {
                    *old = tint;
                }
                self.place_boxes();
            }
            People => self.pick_people(),
            Send => return self.send_from_statuses(),
        }
        self.redraw();
        Ok(())
    }

    /// Goes to the next or previous status, then on to the next person.
    fn turn_status(&mut self, forward: bool) {
        let Some(StatusPage { mode: Mode::View { sender, at }, .. }) = &self.statuses_page else { return };
        let Some(person) = self.statuses.iter().position(|author| author.items[0].sender == *sender) else { return };
        let count = self.statuses[person].items.len();
        let mode = if forward && at + 1 < count {
            Mode::View { sender: sender.clone(), at: at + 1 }
        } else if !forward && *at > 0 {
            Mode::View { sender: sender.clone(), at: at - 1 }
        } else {
            let other = if forward { person.checked_add(1) } else { person.checked_sub(1) };
            // Someone muted is opened only by clicking them.
            let other = other.and_then(|index| self.statuses.get(index)).filter(|author| !author.muted);
            match other {
                Some(author) => Mode::View { sender: author.items[0].sender.clone(), at: author.first_new() },
                None => Mode::List,
            }
        };
        self.show_status_mode(mode);
    }

    fn watch_status(&mut self, message_id: i64, file: Option<String>) {
        match file.map(std::path::PathBuf::from).filter(|file| file.exists()) {
            Some(file) => self.use_file(file, Next::Watch),
            None => {
                self.waiting_files.retain(|(waiting, _)| *waiting != message_id);
                self.waiting_files.push((message_id, Next::Watch));
                self.notice = None;
                self.tell(Command::Fetch { message_id, asked: true });
            }
        }
    }

    /// Plays a spoken status, or pauses it.
    fn hear_status(&mut self, message_id: i64, file: Option<String>) {
        if let Some(playback) = self.playback.as_ref().filter(|playback| playback.message_id == message_id) {
            playback.player.toggle();
            return self.animate();
        }
        match file.map(std::path::PathBuf::from).filter(|file| file.exists()) {
            Some(file) => self.play(message_id, file),
            None => {
                self.play_next = Some(message_id);
                self.tell(Command::Fetch { message_id, asked: true });
            }
        }
    }

    pub(super) fn delete_status(&mut self, message_id: i64) {
        self.act(Command::Revoke { message_id });
    }

    /// A photo or video is ready for a new status.
    pub(super) fn status_attached(&mut self, attachment: Attachment) {
        let preview = match &attachment {
            Attachment::Photo(photo) => photo.ready.preview.clone(),
            Attachment::Video(video) => video.preview.clone(),
            _ => {
                self.notice = Some("Only photos and videos can be a status.".into());
                return;
            }
        };
        self.notice = None;
        self.images.forget(&statuses::ATTACHED);
        let notifier = self.notifier.clone();
        self.decoder.decode(statuses::ATTACHED, preview, move |key, pixels| {
            notifier.send(Event::Image { key, pixels });
        });
        self.new_status = Some(attachment);
        self.ask_audience();
        self.show_status_mode(Mode::New { tint: 0, has_picture: true });
    }

    /// The phone's own setting comes first; without it, the people chosen
    /// here the last time.
    fn ask_audience(&mut self) {
        if self.backend.is_some() {
            return self.tell(Command::Audience);
        }
        self.audience_known(None);
    }

    pub(super) fn audience_known(&mut self, audience: Option<(Audience, Vec<String>)>) {
        self.audience_picked = audience.is_none();
        if audience.is_some() {
            self.audience = audience;
            return;
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.setting(PEOPLE).map(|people| {
                Event::PeoplePicked(people.unwrap_or_default().lines().map(str::to_owned).collect())
            }));
        });
    }

    pub(super) fn people_picked(&mut self, people: Vec<String>) {
        if self.audience_picked {
            self.audience = Some((Audience::Only, people)).filter(|(_, people)| !people.is_empty());
        }
    }

    fn pick_people(&mut self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.saved_contacts().map(Event::Contacts)));
    }

    /// The phone's contacts, to choose who sees a status.
    pub(super) fn contacts_loaded(&mut self, people: Vec<Person>) -> Result<()> {
        if people.is_empty() {
            self.notice = Some("Your contacts have not arrived from your phone yet.".into());
            return Ok(());
        }
        let chosen = self.audience.as_ref().map_or(&[][..], |(_, chosen)| chosen);
        // Choosing goes on in the box the status was being written in.
        self.status_text = self.field.text()?;
        self.forward = Some(ForwardPage::of_people(people, chosen));
        self.field.clear()?;
        self.place_boxes();
        unsafe {
            let _ = SetFocus(Some(self.field.hwnd));
        }
        Ok(())
    }

    pub(super) fn people_chosen(&mut self, people: Vec<String>) {
        let kept = people.join("\n");
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.set_setting(PEOPLE, &kept) {
                notifier.send(Event::Failed(error.to_string()));
            }
        });
        self.people_picked(people);
    }

    /// Puts back what was being written before people were chosen.
    pub(super) fn back_to_status(&mut self) {
        let text = std::mem::take(&mut self.status_text);
        let _ = self.field.clear();
        self.field.insert(&text);
        self.focus_field();
    }

    /// The button beside the reply box, or "Post".
    pub(super) fn send_from_statuses(&mut self) -> Result<()> {
        let Some(page) = &self.statuses_page else { return Ok(()) };
        let text = self.field.text()?.trim().to_owned();
        match page.mode {
            Mode::List => {}
            Mode::View { .. } => {
                let Some((author, item)) = page.current(&self.statuses).filter(|_| !text.is_empty()) else {
                    return Ok(());
                };
                let (jid, reply_to) = (author.person.jid.clone(), item.id);
                self.field.clear()?;
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    notifier.finish(store.open_person(&jid).map(|chat_id| Event::StatusReply { chat_id, text, reply_to }));
                });
                self.notice = None;
            }
            Mode::New { tint, .. } => {
                let Some((_, people)) = &self.audience else {
                    self.pick_people();
                    return Ok(());
                };
                if people.is_empty() || (text.is_empty() && self.new_status.is_none()) {
                    return Ok(());
                }
                match self.new_status.take() {
                    None => self.post(Post::Text { text, tint: 0xFF00_0000 | statuses::TINTS[tint] }),
                    Some(Attachment::Video(ready)) => self.post(Post::Video(Video {
                        look: ready.look,
                        path: ready.path,
                        caption: text,
                        preview: ready.preview,
                        seconds: ready.seconds,
                        width: ready.width,
                        height: ready.height,
                        size: ready.size,
                    })),
                    Some(Attachment::Photo(photo)) => {
                        self.save_photo(photo, false, text, |photo| Event::PostPhoto(Box::new(photo)));
                    }
                    Some(_) => {}
                }
                self.show_status_mode(Mode::List);
            }
        }
        self.redraw();
        Ok(())
    }

    pub(super) fn send_status_reply(&mut self, chat_id: i64, text: String, reply_to: i64) {
        if self.backend.is_some() {
            self.tell(Command::Send { chat_id, text, reply_to: Some(Reply { message_id: reply_to, part: None }), mentions: Vec::new(), card: None });
        } else {
            self.store_locally(NewMessage { chat_id, text, ..Default::default() }, Some(Reply { message_id: reply_to, part: None }));
        }
    }

    pub(super) fn post_photo(&mut self, photo: Photo) {
        self.post(Post::Photo(photo));
    }

    fn post(&mut self, post: Post) {
        let Some((audience, people)) = self.audience.clone() else { return };
        if self.backend.is_some() {
            return self.tell(Command::Post { post, audience, people });
        }
        // Demo mode has nobody to post to, so it counts as sent.
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let queue = |store: &mut Store| {
                let mut message = NewMessage {
                    chat_id: store.status_chat()?,
                    sender: "me".into(),
                    remote_id: format!("status-{}", clock::now()),
                    time: clock::now(),
                    outgoing: true,
                    ..Default::default()
                };
                match &post {
                    Post::Text { text, tint } => (message.text, message.media.tint) = (text.clone(), *tint),
                    Post::Photo(Photo { path, caption, preview, .. }) | Post::Video(Video { path, caption, preview, .. }) => {
                        message.kind = if matches!(post, Post::Photo(_)) { Kind::Photo } else { Kind::Video };
                        message.text = caption.clone();
                        message.thumb = Some(preview.clone());
                        message.file = Some(path.to_string_lossy().into_owned());
                    }
                }
                if let Some(id) = store.queue_status(&message, audience, &people)? {
                    store.advance_status(id, Status::Sent)?;
                }
                Ok(Event::Update(Update::Changed))
            };
            notifier.finish(queue(store));
        });
    }

    /// Deletes messages whose time is over, now and every minute.
    pub(super) fn clear_passed(&self) {
        unsafe { SetTimer(Some(self.hwnd), PASSING_TIMER, 60_000, None) };
        let (notifier, media) = (self.notifier.clone(), self.media_folder());
        {
            let notifier = self.notifier.clone();
            self.worker.run(move |store| match store.due_reminders(clock::now()) {
                Ok(due) if due.is_empty() => {}
                Ok(due) => {
                    notifier.send(Event::Reminded(due));
                    notifier.send(Event::Update(Update::Changed));
                }
                Err(error) => notifier.send(Event::Failed(error.to_string())),
            });
        }
        self.worker.run(move |store| match store.purge(clock::now()) {
            Ok(Purged { count, files }) => {
                // Only copies RustyWhats made itself; never a file you picked.
                for file in files.iter().map(std::path::Path::new).filter(|file| file.starts_with(&media)) {
                    let _ = std::fs::remove_file(file);
                }
                if count > 0 {
                    notifier.send(Event::Update(Update::Changed));
                }
            }
            Err(error) => notifier.send(Event::Failed(error.to_string())),
        });
    }

    /// Files to be seen once that a crash or a player left behind.
    pub(super) fn clear_leftovers(&self) {
        let media = self.media_folder();
        std::thread::spawn(move || {
            for file in std::fs::read_dir(media).into_iter().flatten().flatten() {
                if file.file_name().to_str().is_some_and(|name| name.starts_with(ONCE_FILE)) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        });
    }

    /// Chooses an option of a poll, or takes the choice back.
    pub(super) fn press_option(&mut self, message_id: i64, index: usize) {
        let Some(poll) = self.conversation.message(message_id).and_then(|message| message.poll.as_ref()) else { return };
        let mut choices: Vec<usize> =
            poll.options.iter().enumerate().filter(|(_, option)| option.mine).map(|(at, _)| at).collect();
        if let Some(at) = choices.iter().position(|chosen| *chosen == index) {
            if self.conversation.message(message_id).is_some_and(|message| message.kind == Kind::Event) {
                // An answer to an event can be another one, but not none.
                return;
            }
            choices.remove(at);
        } else {
            if poll.most == 1 {
                choices.clear();
            }
            choices.push(index);
        }
        self.act(Command::Vote { message_id, choices });
    }

    /// The clock beside the message box.
    pub(super) fn open_later(&mut self) -> Result<()> {
        let Some(chat_id) = self.conversation.chat_id else { return Ok(()) };
        let chat = self.chats.iter().find(|chat| chat.id == chat_id).map(|chat| chat.name.clone());
        // Only words can wait; a mention becomes the plain name.
        let (text, _) = mentions::to_send(self.composer.text()?.trim(), &[]);
        self.emoji = None;
        self.later = Some(LaterPage::new(chat_id, chat.unwrap_or_default(), text, clock::now()));
        self.load_later();
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    pub(super) fn load_later(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(store.scheduled().map(Event::Scheduled)));
    }

    pub(super) fn close_later(&mut self) {
        self.later = None;
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn press_later(&mut self, press: later::Press) -> Result<()> {
        let Some(page) = &mut self.later else { return Ok(()) };
        match press {
            later::Press::Close => self.close_later(),
            later::Press::Turn(part, by) => page.turn(part, by),
            later::Press::Repeat(days) => page.repeat = days,
            later::Press::Schedule => {
                let (chat_id, send_at, repeat) = (page.chat_id, page.time(clock::now()), page.repeat);
                if send_at <= clock::now() {
                    return Ok(());
                }
                let text = std::mem::take(&mut page.text);
                self.clear_composer()?;
                self.change_later(move |store| store.schedule_again(chat_id, &text, send_at, repeat).map(drop));
            }
            later::Press::Remove(id) => {
                if self.backend.is_some() {
                    self.tell(Command::Unschedule { id });
                } else {
                    self.change_later(move |store| store.unschedule(id));
                }
            }
            // Due at once, and sent by RustyWhats within seconds.
            later::Press::SendNow(id) => self.change_later(move |store| {
                store.set_send_time(id, clock::now())?;
                store.set_plan(id, Plan::Here)
            }),
        }
        self.redraw();
        Ok(())
    }

    fn change_later(&self, change: impl FnOnce(&mut Store) -> crate::store::Result<()> + Send + 'static) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let changed = change(store).and_then(|()| store.scheduled());
            notifier.finish(changed.map(Event::Scheduled));
            notifier.send(Event::LaterChanged);
        });
    }
}

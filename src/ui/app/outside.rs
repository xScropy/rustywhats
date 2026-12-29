//! RustyWhats beyond its window: the icon beside the clock, notices, and changing
//! from one account to another.

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

use super::super::filters::Filter;
use super::super::images::Key;
use super::super::rail::{self, Place};
use super::super::settings::{self, Settings, SettingsPage, Switch};
use super::super::text::FONTS;
use super::super::theme::Theme;
use super::super::toast::Answer;
use super::super::voice::Recorded;
use super::actions::Modal;
use super::{ALERT_TIMER, App, Event};
use crate::link::{AccountChange, Command};
use crate::store::news::News;

/// Messages arriving this close together make one notice.
const GATHER: u32 = 700;
const NOTICE_CLICK: u32 = WM_USER + 5;

impl App {
    pub(super) fn shown_rail(&self) -> rail::Shown<'_> {
        rail::Shown {
            chats: &self.chats,
            folders: &self.folders,
            chosen: (self.place() == Place::Chats).then_some(self.filter),
            news: self.has_new_statuses() || self.transfers.running() > 0,
            scroll: self.rail_scroll,
        }
    }

    pub(super) fn has_new_statuses(&self) -> bool {
        self.statuses.iter().any(|author| author.has_new() && !author.muted)
    }

    pub(super) fn press_rail(&mut self, press: rail::Press, y: f32) -> Result<()> {
        match press {
            rail::Press::Menu => {
                let own = self.own.as_ref().map(|person| person.name());
                self.modal = Some(Modal::Places { own, new_statuses: self.has_new_statuses(), moving: self.transfers.running() });
            }
            rail::Press::Edit => {
                let folders = self.folders.iter().map(|one| (one.id, one.name.clone())).collect();
                self.modal = Some(Modal::EditFolders(folders));
            }
            rail::Press::Filter(filter) => {
                if let Filter::Folder(id) = filter {
                    // It may be moved from here on.
                    self.held_folder = Some((id, y));
                    unsafe { SetCapture(self.hwnd) };
                }
                self.go_to_place(Place::Chats);
                self.filter = filter;
                self.search.clear()?;
                self.query.clear();
                self.show_chats(false);
            }
        }
        Ok(())
    }

    pub(super) fn go_to_place(&mut self, place: Place) {
        self.close_pages();
        match place {
            Place::Chats => {}
            Place::Statuses => {
                if let Err(error) = self.open_statuses() {
                    self.notice = Some(error.message());
                }
            }
            Place::Calls => self.open_calls(),
            Place::Starred => self.open_starred(),
            Place::Transfers => self.open_transfers(),
            Place::Communities => self.open_communities(),
            Place::Settings => self.settings_page = Some(SettingsPage::default()),
            Place::Me => return self.show_own_profile(),
        }
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    /// Which place on the rail the window is showing.
    pub(super) fn place(&self) -> Place {
        if self.calls_page.is_some() {
            Place::Calls
        } else if self.gallery.as_ref().is_some_and(|page| page.chat_id == 0) {
            Place::Starred
        } else if self.statuses_page.is_some() {
            Place::Statuses
        } else if self.settings_page.is_some() {
            Place::Settings
        } else if self.community.is_some() {
            Place::Communities
        } else if self.transfers_page.is_some() {
            Place::Transfers
        } else if self.profile.as_ref().is_some_and(|page| page.own) {
            Place::Me
        } else {
            Place::Chats
        }
    }

    pub(super) fn close_pages(&mut self) {
        self.find = None;
        self.naming = None;
        self.group = None;
        self.about = None;
        self.editor = None;
        self.video_editor = None;
        self.poll = None;
        if self.event.take().is_some() {
            self.field.set_cue("", self.theme.muted);
        }
        self.community = None;
        self.viewer = None;
        self.profile = None;
        self.forward = None;
        self.info = None;
        self.gallery = None;
        self.settings_page = None;
        self.transfers_page = None;
        self.statuses_page = None;
        self.new_status = None;
        self.later = None;
        self.calls_page = None;
        // The call itself goes on; its line stays under the chats.
        self.call_page = false;
        self.video = None;
        self.end_once();
    }

    pub(super) fn settings_loaded(&mut self, settings: Settings) {
        let before = std::mem::replace(&mut self.settings, settings);
        self.choose_theme();
        if self.settings.size != before.size {
            self.use_size();
        }
        self.use_compact();
        if (self.settings.font.as_str(), self.settings.words) != (before.font.as_str(), before.words)
            && let Err(error) = self.use_font()
        {
            self.notice = Some(error.message());
        }
        self.check_words();
        self.place_boxes();
        self.load_details();
    }

    fn use_compact(&mut self) {
        let dense = self.settings.is_on(Switch::Compact);
        self.sidebar.dense = dense;
        self.conversation.set_dense(dense);
    }

    pub(super) fn load_settings(&self) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| notifier.finish(Settings::load(store).map(Event::Settings)));
    }

    pub(super) fn choose_theme(&mut self) {
        let theme = Theme::choose(self.settings.look, self.settings.colors);
        if theme != self.theme {
            self.theme = theme;
            self.apply_theme();
            self.place_boxes();
            self.redraw();
        }
    }

    pub(super) fn shown_settings(&self) -> settings::Shown<'_> {
        settings::Shown {
            settings: &self.settings,
            accounts: self.options.accounts.as_ref(),
            can_log_out: self.own.is_some() && self.link_panel.is_none() && self.backend.is_some(),
        }
    }

    pub(super) fn press_settings(&mut self, press: settings::Press) {
        let Some(page) = &mut self.settings_page else { return };
        let mut change = None;
        match press {
            settings::Press::Close => {
                self.settings_page = None;
                self.place_boxes();
            }
            settings::Press::Flip(switch) => {
                let kept = self.settings.flip(switch);
                let on = self.settings.is_on(switch);
                match switch {
                    // These hold on the phone as well, and are kept once it agrees.
                    Switch::Previews if self.backend.is_some() => self.tell(Command::Account(AccountChange::Previews(on))),
                    Switch::KeepArchived if self.backend.is_some() => self.tell(Command::Account(AccountChange::KeepArchived(on))),
                    _ => change = Some(kept),
                }
                if switch == Switch::Compact {
                    self.use_compact();
                }
                if switch == Switch::Spelling {
                    self.check_words();
                }
            }
            settings::Press::Words(size) => {
                self.settings.words = size;
                self.keep_text("words".into(), size.to_string());
                if let Err(error) = self.use_font() {
                    self.notice = Some(error.message());
                }
            }
            settings::Press::Font => {
                let fonts = FONTS.into_iter().filter(|font| self.engine.has_font(font)).map(str::to_owned).collect();
                self.modal = Some(Modal::Fonts(fonts));
            }
            settings::Press::SaveFolder => self.go_to_place(Place::Transfers),
            settings::Press::OwnColor => self.modal = Some(Modal::OwnColor(self.theme.accent)),
            settings::Press::Background => self.modal = Some(Modal::Background(0)),
            settings::Press::Lasts(seconds) => {
                self.settings.lasts = seconds;
                self.tell(Command::Account(AccountChange::Lasts(seconds)));
            }
            settings::Press::Look(look) => {
                change = Some(self.settings.set_look(look));
                self.choose_theme();
            }
            settings::Press::Colors(colors) => {
                change = Some(self.settings.set_colors(colors));
                self.choose_theme();
            }
            settings::Press::Size(size) => return self.choose_size(size),
            settings::Press::AskLogOut => {
                page.leaving = true;
                let area = super::main_area(self.areas());
                let mut page = self.settings_page.take().unwrap_or_default();
                page.scroll_by(f32::MAX, &self.shown_settings(), area);
                self.settings_page = Some(page);
            }
            settings::Press::StayLoggedIn => page.leaving = false,
            settings::Press::LogOut { delete_chats } => {
                self.settings_page = None;
                self.leaving = Some(delete_chats);
                self.notice = Some("Logging out…".into());
                self.tell(Command::Unlink);
                self.place_boxes();
            }
            settings::Press::Account(index) => {
                if let Some(mut accounts) = self.options.accounts.clone() {
                    accounts.switch_to(index);
                    self.change_account(accounts);
                }
            }
            settings::Press::AddAccount => {
                if let Some(mut accounts) = self.options.accounts.clone() {
                    let before = accounts.open_index();
                    accounts.add();
                    if accounts.open_index() != before {
                        self.change_account(accounts);
                    } else {
                        // This one is still waiting for its phone.
                        self.settings_page = None;
                    }
                }
            }
        }
        if let Some(change) = change {
            self.keep_setting(change);
        }
        self.redraw();
    }

    /// Stores what a change of the settings returned.
    pub(super) fn keep_setting(&self, (key, value): (&'static str, &'static str)) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Err(error) = store.set_setting(key, value) {
                notifier.send(Event::Failed(error.to_string()));
            }
        });
    }

    /// One size up or down, or back to the usual one.
    pub(super) fn step_size(&mut self, step: isize) -> Result<()> {
        self.choose_size(self.settings.size_after(step));
        Ok(())
    }

    fn choose_size(&mut self, size: u32) {
        if size == self.settings.size {
            return;
        }
        let change = self.settings.set_size(size);
        self.use_size();
        self.keep_setting(change);
    }

    fn use_size(&mut self) {
        self.change_dpi(unsafe { GetDpiForWindow(self.hwnd) });
        self.place_boxes();
        self.redraw();
    }

    /// Closes the window; the next one opens with the other account. Nothing
    /// of this one stays in memory, so the two can never mix.
    fn change_account(&mut self, accounts: crate::accounts::Accounts) {
        self.close_panes();
        self.keep_draft();
        let mut place = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut place);
            self.next = Some((accounts, place));
            let _ = DestroyWindow(self.hwnd);
        }
    }

    /// The name shown in the list of accounts follows the profile.
    pub(super) fn note_account(&mut self) {
        let (Some(own), Some(accounts)) = (&self.own, &mut self.options.accounts) else { return };
        if accounts.note_open(&own.jid, &own.name()) {
            let accounts = accounts.clone();
            self.worker.run(move |_| {
                if let Err(error) = accounts.save() {
                    eprintln!("the list of accounts was not saved: {error}");
                }
            });
        }
    }

    /// The account has been unlinked, as asked for on the settings page.
    pub(super) fn logged_out(&mut self, delete_chats: bool) {
        self.notice = None;
        self.own = None;
        if !delete_chats {
            return;
        }
        self.conversation.close();
        self.chats.clear();
        self.statuses.clear();
        self.audience = None;
        self.images.clear();
        self.show_chats(false);
        let (notifier, media) = (self.notifier.clone(), self.media_folder());
        self.worker.run(move |store| {
            let wiped = store.wipe();
            let removed = match std::fs::remove_dir_all(&media) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
            notifier.send(match (wiped, removed) {
                (Ok(()), Ok(())) => Event::Wiped,
                (Err(error), _) => Event::Failed(error.to_string()),
                (_, Err(error)) => Event::Failed(format!("some files could not be deleted: {error}")),
            });
        });
    }

    /// Everything of the account is gone: go on with another one, if any.
    pub(super) fn wiped(&mut self) {
        let Some(accounts) = &mut self.options.accounts else { return };
        accounts.note_open("", "");
        let mut next = accounts.clone();
        match next.list().iter().position(|account| !account.jid.is_empty()) {
            Some(index) => {
                next.switch_to(index);
                self.change_account(next);
            }
            None => {
                let _ = next.save();
            }
        }
    }

    /// Hides the window but keeps receiving. Returns false when the program
    /// should end instead.
    pub(super) fn hide(&mut self) -> bool {
        self.keep_draft();
        self.keep_place();
        if self.tray.is_none() || !self.settings.is_on(Switch::Tray) || self.next.is_some() {
            return false;
        }
        self.set_active(false);
        // Nor filmed: the call goes on with sound alone.
        if self.call.as_ref().is_some_and(|call| call.pictures.mine) {
            self.tell(Command::Camera(false));
        }
        if !matches!(self.recorded, Recorded::Idle | Recorded::Ready { .. }) {
            // Nobody should be recorded by a window they cannot see.
            self.cancel_recording();
        }
        self.close_pages();
        self.place_boxes();
        // Pictures are decoded again when the window comes back.
        self.canvas = None;
        self.images.clear();
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            if let Ok(None) = store.setting("told_tray") {
                let _ = store.set_setting("told_tray", "1");
                notifier.send(Event::FirstHidden);
            }
        });
        true
    }

    pub(super) fn show_window(&mut self) {
        unsafe {
            let how = if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindow(self.hwnd, how);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.redraw();
    }

    pub(super) fn first_hidden(&mut self) {
        if let Some(tray) = &mut self.tray {
            let text = "RustyWhats still receives messages here. Right-click this icon to quit.";
            tray.notify("Still running", text, None);
        }
    }

    pub(super) fn tray_event(&mut self, event: u32) {
        const SELECT: u32 = WM_USER;
        const KEY_SELECT: u32 = WM_USER + 1;
        match event {
            SELECT | KEY_SELECT => self.show_window(),
            NOTICE_CLICK => {
                self.show_window();
                if let Some(chat_id) = self.alert_chat.take() {
                    self.close_pages();
                    let at = self.alert_at.take();
                    // Statuses lie in a chat that is not in the list.
                    if !self.chats.iter().any(|chat| chat.id == chat_id) {
                        let _ = self.open_statuses();
                        self.place_boxes();
                        return self.redraw();
                    }
                    if at.is_some() || self.conversation.chat_id != Some(chat_id) {
                        self.open_chat(chat_id, at);
                    }
                    self.place_boxes();
                }
            }
            WM_CONTEXTMENU => self.modal = Some(Modal::Tray),
            _ => {}
        }
    }

    pub(super) fn count_unread(&mut self) {
        let unread = self.chats.iter().filter(|chat| chat.unread > 0 && !chat.archived).count();
        if let Some(tray) = &mut self.tray {
            tray.set_unread(unread);
        }
    }

    /// New messages; the user is told unless they are looking.
    pub(super) fn news_arrived(&mut self, mut news: Vec<News>) {
        if !self.settings.is_on(Switch::Reactions) {
            news.retain(|item| !item.reaction);
        }
        news.retain(|item| !self.is_watched(item.chat_id));
        if news.is_empty() || self.active || self.tray.is_none() || !self.settings.is_on(Switch::Alerts) {
            return;
        }
        if self.news.is_empty() {
            unsafe { SetTimer(Some(self.hwnd), ALERT_TIMER, GATHER, None) };
        }
        self.news.extend(news);
    }

    pub(super) fn tell_news(&mut self) {
        let news = std::mem::take(&mut self.news);
        let Some(last) = news.last().filter(|_| !self.active) else { return };
        let (title, text) = notice(&news, self.settings.is_on(Switch::AlertText));
        let one_chat = news.iter().all(|item| item.chat_id == last.chat_id);
        // One that shows what was written can be answered there.
        let can_reply = one_chat && self.settings.is_on(Switch::AlertText) && self.chats.iter().any(|chat| chat.id == last.chat_id);
        let (chat_id, notifier) = (one_chat.then_some(last.chat_id), self.notifier.clone());
        if let Some(toasts) = &mut self.toasts
            && toasts.show(&title, &text, can_reply, move |answer| notifier.send(Event::Answered { chat_id, answer })).is_ok()
        {
            return;
        }
        self.alert_chat = one_chat.then_some(last.chat_id);
        self.alert_at = None;
        let face = self.images.get(&Key::Profile(last.jid.clone())).filter(|_| one_chat);
        if let Some(tray) = &mut self.tray {
            tray.notify(&title, &text, face);
        }
    }

    /// Something was done with a notice.
    pub(super) fn notice_answered(&mut self, chat_id: Option<i64>, answer: Answer) {
        match (chat_id, answer) {
            (Some(chat_id), Answer::Reply(text)) => {
                self.take_unread(chat_id);
                self.send_text(chat_id, text);
            }
            (Some(chat_id), Answer::Read) => self.take_unread(chat_id),
            (chat_id, _) => {
                self.alert_chat = chat_id;
                self.alert_at = None;
                self.tray_event(NOTICE_CLICK);
            }
        }
    }

    /// Asked on the way out of the message loop.
    pub(super) fn quit(&mut self) -> Result<()> {
        self.close_panes();
        self.keep_draft();
        unsafe { DestroyWindow(self.hwnd) }
    }
}

/// The title and text of one notice for all of these messages.
fn notice(news: &[News], with_text: bool) -> (String, String) {
    let mut chats: Vec<i64> = news.iter().map(|item| item.chat_id).collect();
    chats.sort_unstable();
    chats.dedup();
    let Some(last) = news.last() else { return Default::default() };
    let reactions = news.iter().filter(|item| item.reaction).count();
    let counted = match (news.len(), news.len() - reactions) {
        (1, 0) => "New reaction".into(),
        (1, _) => "New message".into(),
        (count, 0) => format!("{count} new reactions"),
        (count, messages) if messages == count => format!("{count} new messages"),
        (count, _) => format!("{count} new messages and reactions"),
    };
    if chats.len() > 1 {
        return ("RustyWhats".into(), format!("{} in {} chats", counted, chats.len()));
    }
    let text = match (with_text, &last.sender) {
        (false, _) => counted,
        // On a line of its own, as a name may run the other way.
        (true, Some(sender)) => format!("{sender}\n{}", last.text),
        (true, None) => last.text.clone(),
    };
    (last.title.clone(), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(chat_id: i64, sender: Option<&str>) -> News {
        News { chat_id, jid: String::new(), title: "فريق".into(), sender: sender.map(Into::into), text: "سر".into(), reaction: false }
    }

    #[test]
    fn a_notice_shows_only_what_was_allowed() {
        assert_eq!(notice(&[news(1, Some("Omar"))], true), ("فريق".into(), "Omar\nسر".into()));
        assert_eq!(notice(&[news(1, None)], true).1, "سر");
        assert_eq!(notice(&[news(1, None)], false).1, "New message");
        assert_eq!(notice(&[news(1, None), news(1, None)], false).1, "2 new messages");
        let many = notice(&[news(1, None), news(2, None), news(1, None)], true);
        assert_eq!(many, ("RustyWhats".into(), "3 new messages in 2 chats".into()));
        let reaction = || News { reaction: true, ..news(1, None) };
        assert_eq!(notice(&[reaction()], false).1, "New reaction");
        assert_eq!(notice(&[reaction(), news(1, None)], false).1, "2 new messages and reactions");
    }
}

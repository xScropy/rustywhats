//! Acting on messages: replying, reacting, editing, deleting and photos.

use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

use super::super::emoji::{EmojiPanel, Pick, Purpose, Tab};
use super::super::conversation::Hit;
use super::super::images::{FACE, PHOTO, PHOTO_HD, Key, Prepared, ReadyVideo, prepare_video};
use super::super::player::{self, VideoPlayer};
use super::super::menu::Look;
use super::super::rail::Place;
use super::super::sidebar::Open;
use super::folders::Naming;
use super::menus::{self, ChatMenu, Menu};
use super::{App, Event};
use crate::store::chats::ChatChange;
use crate::store::folders::{Folder, Rules};
use crate::store::groups::Member;
use crate::store::search::Type;
use crate::store::labels::{Label, LabelChange, Labelled, QuickReply};
use super::super::forward::CallWith;
use crate::link::{CallInvite, CommunityChange, State, GroupChange, Invite, Reply, Command, Document, Photo, Sticker, Update, Video};
use crate::store::passing::ONCE;
use crate::text::{files, mentions, parts};
use crate::store::changes::DELETED;
use crate::store::{Kind, Media, Message, NewMessage, Store};

/// WhatsApp accepts edits for a quarter of an hour.
pub(super) const EDITABLE: i64 = 15 * 60;
/// Larger files are surely not photos, and would fill the memory.
const LARGEST_PHOTO: u64 = 60 * 1024 * 1024;
/// WhatsApp's own limit for one file.
const LARGEST_FILE: u64 = 2_000_000_000;
/// Sent with one press.
const MOST_FILES: usize = 30;
/// The attached photo's preview, which has no message yet.
pub(super) const ATTACHED: Key = Key::Preview(-1);

/// A photo ready to send, with the file it was made from: that is needed
/// again to send it larger, or changed.
pub(super) struct PhotoDraft {
    pub ready: Prepared,
    pub source: Arc<Vec<u8>>,
}

/// What goes along with the next message.
pub(super) enum Attachment {
    Photo(PhotoDraft),
    Video(ReadyVideo),
    Sticker { path: PathBuf, file: Vec<u8> },
    File { path: PathBuf, name: String, size: u64 },
}

/// What the next message will be.
#[derive(Default)]
pub(super) enum Draft {
    #[default]
    New,
    /// `part` is what was marked, when not all of it is answered.
    Reply { message_id: i64, name: String, text: String, part: Option<String> },
    Edit { message_id: i64 },
}

/// Questions that run their own message loop, so the app must be free.
pub(super) enum Modal {
    Menu(Menu),
    /// The menu of the icon beside the clock.
    Tray,
    Places { own: Option<String>, new_statuses: bool, moving: usize },
    /// Where downloads are saved.
    PickSaveFolder,
    EditFolders(Vec<(i64, String)>),
    /// Groups shared with someone.
    Groups(Vec<(i64, String)>),
    Chat(ChatMenu),
    /// For how long to mute a chat, or pin a message.
    Mute(i64),
    Pin(i64),
    /// What blocking means, before it is done.
    ConfirmBlock { chat_id: i64, name: String },
    /// People of one shared contact message.
    Contacts(Vec<parts::Card>),
    /// The menu of a sticker in the tray.
    StickerMenu { hash: String, favorite: bool },
    /// What the clip button offers, for this chat.
    Attach { chat_id: i64, has_answers: bool },
    /// Each label, and whether it is on this.
    Labels { what: Labelled, labels: Vec<(Label, bool)> },
    AllLabels(Vec<Label>),
    OneLabel(Label),
    Answers { replies: Vec<QuickReply>, delete: bool },
    ChatLook { chat_id: i64, online: bool },
    /// Groups of yours that may go into a community.
    GroupsToAdd { community: String, groups: Vec<(String, String)> },
    ConfirmRemovePart { community: String, group: String, name: String },
    /// The menu of the message box.
    TextBox(Option<(String, i32, i32)>),
    ConfirmPlace { chat_id: i64, latitude: f64, longitude: f64, metres: f64 },
    ConfirmLeave { chat_id: i64, name: String },
    /// `admin` is whether you may change the member.
    Member { chat_id: i64, member: Member, admin: bool },
    /// What to do with several messages; all may be yours.
    DeleteChosen { messages: Vec<i64>, all_mine: bool },
    Remind(i64),
    /// Each folder, and whether the chat is in it.
    Folders { chat_id: i64, folders: Vec<(i64, String, bool)> },
    Folder(i64),
    /// Which of several photos to change.
    WhichPhoto(Vec<usize>),
    PickFile,
    PickOwnPicture,
    Symbols(i64),
    Reasons(Folder),
    WantedType,
    WantedTime,
    /// People to choose from, by address and name.
    WantedWriter(Vec<(String, String)>),
    Fonts(Vec<String>),
    /// Starts from this colour.
    OwnColor(u32),
    /// Behind the messages of a chat; 0 for all.
    Background(i64),
    PickBackground(i64),
    PickGroupPicture(i64),
    /// How long new messages of a chat stay.
    Lasts(i64),
    ConfirmEmpty { chat_id: i64, name: String, whole: bool },
    ConfirmJoin(Invite),
    NewCall,
    ConfirmGroupCall { jid: String, name: String, video: bool },
    ConfirmJoinCall(CallInvite),
    PickStickerPhoto,
    PickStatusFile,
    ConfirmDeleteStatus { message_id: i64 },
    SaveAs { message_id: i64, name: String },
    ConfirmRemovePicture,
    ConfirmRevoke { message_id: i64 },
}

pub(super) enum Choice {
    Go(Place),
    EditFolder(i64),
    OpenChat(i64),
    Open,
    Quit,
    React(i64),
    Quick(i64, String),
    CopyText(String),
    /// Answers only a part of a message.
    Quote(i64, String),
    Star(i64, bool),
    AskPin(i64),
    /// For so many seconds; none unpins it.
    Pin(i64, u32),
    AskMute(i64),
    DeleteAll { messages: Vec<i64>, for_everyone: bool },
    Choose(i64),
    AskRemind(i64),
    /// At this moment; 0 takes a reminder back.
    Remind(i64, i64),
    AskFolders(i64),
    PutInFolder { folder: i64, chat_id: i64, on: bool },
    NameFolder(Naming),
    DeleteFolder(i64),
    PickFiles,
    CutScreen,
    ShareContacts,
    FindPlace,
    SendPlace { chat_id: i64, latitude: f64, longitude: f64 },
    SendToSeveral,
    Respell { from: i32, to: i32, text: String },
    EditText(u32),
    EditPhoto(usize),
    Poll,
    Event,
    AskLabels(Labelled),
    AllLabels,
    OneLabel(Label),
    Label(LabelChange),
    ShowLabel { key: i64, messages: bool },
    /// Keeps the words of a message as a quick reply.
    KeepAnswer(i64),
    Answers,
    ForgetAnswers,
    DeleteAnswer(String),
    /// Puts these words into the message box.
    Write(String),
    AskLook(i64),
    ChatColor(i64, Option<u32>),
    SharedLook(i64, Option<usize>),
    Community(CommunityChange),
    Group(i64, GroupChange),
    Reply(i64),
    Copy(i64),
    Forward(i64),
    Info(i64),
    Edit(i64),
    AskRevoke(i64),
    Revoke(i64),
    DeleteHere(i64),
    Attach(Vec<PathBuf>),
    AskSaveAs(i64, String),
    SaveAs(i64, PathBuf),
    OwnPicture(PathBuf),
    SaveFolder(PathBuf),
    Beside(i64),
    Window(i64),
    AskSymbol(i64),
    FolderIcon(i64, &'static str),
    AskReasons(i64),
    FolderRules(i64, Rules, String),
    WantType(Type),
    WantTime(i64),
    WantWriter(Option<String>),
    Font(String),
    Color(u32),
    AskBackground(i64),
    PickBackground(i64),
    Background(i64, Option<PathBuf>),
    GroupPicture(i64, PathBuf),
    NewGroup,
    CallSeveral { video: bool },
    NewCallLink { video: bool },
    CallGroup { jid: String, video: bool },
    JoinCall(CallInvite),
    Join(String),
    Report(i64),
    AskLasts(i64),
    AskEmpty { chat_id: i64, name: String, whole: bool },
    StickerFrom(PathBuf),
    StatusFile(PathBuf),
    DeleteStatus(i64),
    FavoriteSticker(i64),
    /// Opens the chat with someone.
    Person(String),
    Chat(i64, ChatChange),
    ReadChat(i64),
    AskBlock(i64, String),
    /// The profile of a chat's person or group.
    Details(i64),
    /// To the front, or by a number of places.
    MoveSticker(String, Option<i32>),
    ToggleSticker(String),
    RemovePicture,
}

impl Modal {
    pub(super) fn run(self, hwnd: HWND, look: &Look) -> Option<Choice> {
        match self {
            Self::Menu(menu) => menu.run(hwnd, look),
            Self::Chat(menu) => menu.run(hwnd, look),
            Self::ConfirmBlock { chat_id, name } => {
                let title: Vec<u16> = format!("Block {name}?").encode_utf16().chain([0]).collect();
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("They will not be able to message or call you. You can unblock them at any time."),
                        PCWSTR(title.as_ptr()),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                (answer == IDOK).then_some(Choice::Chat(chat_id, ChatChange::Blocked(true)))
            }
            Self::Tray => {
                // Without this the menu would stay open after a click elsewhere.
                let _ = unsafe { SetForegroundWindow(hwnd) };
                menus::tray(hwnd, look)
            }
            Self::Contacts(cards) => menus::contacts(hwnd, look, cards),
            Self::StickerMenu { hash, favorite } => menus::sticker(hwnd, look, hash, favorite),
            Self::Mute(chat_id) => menus::mute(hwnd, look, chat_id),
            Self::Pin(message_id) => menus::pin(hwnd, look, message_id),
            Self::Attach { chat_id, has_answers } => menus::attach(hwnd, look, chat_id, has_answers),
            Self::Labels { what, labels } => menus::labels(hwnd, look, what, labels),
            Self::AllLabels(labels) => menus::all_labels(hwnd, look, labels),
            Self::OneLabel(label) => menus::label(hwnd, look, label),
            Self::Answers { replies, delete } => menus::answers(hwnd, look, replies, delete),
            Self::ChatLook { chat_id, online } => menus::chat_look(hwnd, look, chat_id, online),
            Self::GroupsToAdd { community, groups } => menus::groups_to_add(hwnd, look, &community, groups),
            Self::ConfirmRemovePart { community, group, name } => {
                let text = "The group and its messages stay. It only no longer belongs to the community.";
                confirm(hwnd, &format!("Take {name} out of the community?"), text)
                    .then_some(Choice::Community(CommunityChange::Remove { community, group }))
            }
            Self::TextBox(word) => menus::text_box(hwnd, look, word),
            Self::ConfirmPlace { chat_id, latitude, longitude, metres } => {
                let text = format!("{latitude:.5}, {longitude:.5}\n\nWindows is sure to about {metres:.0} metres. Everyone in this chat will see it.");
                confirm(hwnd, "Send where you are?", &text).then_some(Choice::SendPlace { chat_id, latitude, longitude })
            }
            Self::DeleteChosen { messages, all_mine } => menus::delete(hwnd, look, messages, all_mine),
            Self::Remind(message_id) => menus::remind(hwnd, look, message_id),
            Self::Folders { chat_id, folders } => menus::folders(hwnd, look, chat_id, folders),
            Self::Folder(id) => menus::folder(hwnd, look, id),
            Self::Places { own, new_statuses, moving } => menus::places(hwnd, look, own, new_statuses, moving),
            Self::PickSaveFolder => pick_folder(hwnd).ok().map(Choice::SaveFolder),
            Self::EditFolders(folders) => menus::edit_folders(hwnd, look, folders),
            Self::Groups(groups) => menus::groups(hwnd, look, groups),
            Self::WhichPhoto(photos) => menus::photos(hwnd, look, &photos),
            Self::Member { chat_id, member, admin } => menus::member(hwnd, look, chat_id, member, admin),
            Self::ConfirmLeave { chat_id, name } => {
                let title: Vec<u16> = format!("Leave {name}?").encode_utf16().chain([0]).collect();
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("You will get no more messages from this group. To come back, someone must add you."),
                        PCWSTR(title.as_ptr()),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                (answer == IDOK).then_some(Choice::Group(chat_id, GroupChange::Leave))
            }
            Self::PickFile => pick_files(hwnd, false, true).ok().map(Choice::Attach),
            Self::PickStickerPhoto => pick_file(hwnd, true).ok().map(Choice::StickerFrom),
            Self::PickStatusFile => pick_file(hwnd, false).ok().map(Choice::StatusFile),
            Self::ConfirmDeleteStatus { message_id } => {
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("Nobody will be able to see it any more. This cannot be undone."),
                        w!("Delete this status?"),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                (answer == IDOK).then_some(Choice::DeleteStatus(message_id))
            }
            Self::PickGroupPicture(chat_id) => pick_file(hwnd, true).ok().map(|path| Choice::GroupPicture(chat_id, path)),
            Self::Lasts(chat_id) => menus::lasts(hwnd, look, chat_id),
            Self::ConfirmEmpty { chat_id, name, whole } => {
                let title = if whole { format!("Delete the chat {name}?") } else { format!("Clear the chat {name}?") };
                let text = match whole {
                    true => "The chat and all its messages go, here and on your phone. This cannot be undone. In a group you stay a member.",
                    false => "All its messages go, here and on your phone, except those with a star. This cannot be undone.",
                };
                let change = if whole { ChatChange::Delete } else { ChatChange::Clear };
                confirm(hwnd, &title, text).then_some(Choice::Chat(chat_id, change))
            }
            Self::ConfirmJoin(Invite { code, name, description, members, asks }) => {
                let mut text = format!("{members} members");
                if !description.is_empty() {
                    text += &format!("\n\n{description}");
                }
                if asks {
                    text += "\n\nAn admin must let you in.";
                }
                confirm(hwnd, &format!("Join {name}?"), &text).then_some(Choice::Join(code))
            }
            Self::NewCall => menus::new_call(hwnd, look),
            Self::ConfirmGroupCall { jid, name, video } => {
                let text = "Everyone in the group will be rung now. A call takes up to 32 people.";
                confirm(hwnd, &format!("Call {name}?"), text).then_some(Choice::CallGroup { jid, video })
            }
            Self::ConfirmJoinCall(invite) => {
                let opens = if invite.video { "Your microphone and camera turn on." } else { "Your microphone turns on." };
                let waits = if invite.waits { "\n\nSomeone in the call must let you in." } else { "" };
                confirm(hwnd, &format!("Join the call of {}?", invite.name), &format!("{opens}{waits}")).then_some(Choice::JoinCall(invite))
            }
            Self::Fonts(fonts) => menus::fonts(hwnd, look, fonts),
            Self::OwnColor(before) => super::looks::ask_color(hwnd, before).map(Choice::Color),
            Self::Background(chat_id) => menus::background(hwnd, look, chat_id),
            Self::PickBackground(chat_id) => pick_file(hwnd, true).ok().map(|path| Choice::Background(chat_id, Some(path))),
            Self::Symbols(id) => menus::symbols(hwnd, look, id),
            Self::Reasons(folder) => menus::reasons(hwnd, look, &folder),
            Self::WantedType => menus::wanted_type(hwnd, look),
            Self::WantedTime => menus::wanted_time(hwnd, look),
            Self::WantedWriter(people) => menus::wanted_writer(hwnd, look, people),
            Self::PickOwnPicture => pick_file(hwnd, true).ok().map(Choice::OwnPicture),
            Self::SaveAs { message_id, name } => {
                pick_target(hwnd, &name).ok().map(|path| Choice::SaveAs(message_id, path))
            }
            Self::ConfirmRemovePicture => {
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("Everyone will see your initial instead."),
                        w!("Remove your profile photo?"),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                (answer == IDOK).then_some(Choice::RemovePicture)
            }
            Self::ConfirmRevoke { message_id } => {
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("Nobody in this chat will be able to read it any more. This cannot be undone."),
                        w!("Delete this message for everyone?"),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                (answer == IDOK).then_some(Choice::Revoke(message_id))
            }
        }
    }
}

/// A name for saving a message's file, if it has one.
pub(super) fn offered_name(message: &Message) -> Option<String> {
    let ending = match message.kind {
        Kind::File => return Some(files::safe_name(&message.media.name)),
        Kind::Photo => "jpg",
        Kind::Video => "mp4",
        Kind::Voice | Kind::Audio => "ogg",
        Kind::Sticker => "webp",
        _ => return None,
    };
    Some(format!("rustywhats-{}.{ending}", message.id))
}

fn pick_target(hwnd: HWND, name: &str) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetFileName(&windows::core::HSTRING::from(name))?;
        dialog.Show(Some(hwnd))?;
        chosen_path(dialog.GetResult()?)
    }
}

unsafe fn chosen_path(item: IShellItem) -> Result<PathBuf> {
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(name.to_string().unwrap_or_default());
        CoTaskMemFree(Some(name.0.cast_const().cast()));
        Ok(path)
    }
}

fn pick_file(hwnd: HWND, only_photos: bool) -> Result<PathBuf> {
    pick_files(hwnd, only_photos, false)?.pop().ok_or_else(windows::core::Error::empty)
}

fn pick_files(hwnd: HWND, only_photos: bool, several: bool) -> Result<Vec<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(if only_photos { w!("Choose a photo") } else { w!("Choose what to send") })?;
        let many = if several { FOS_ALLOWMULTISELECT } else { Default::default() };
        dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | many)?;
        let photos = COMDLG_FILTERSPEC {
            pszName: w!("Photos"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif;*.heic;*.tif;*.tiff"),
        };
        let everything = COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") };
        let kinds = [if only_photos { photos } else { everything }];
        dialog.SetFileTypes(&kinds)?;
        dialog.Show(Some(hwnd))?;
        let chosen = dialog.GetResults()?;
        (0..chosen.GetCount()?).map(|index| chosen_path(chosen.GetItemAt(index)?)).collect()
    }
}

impl App {
    pub(super) fn choose(&mut self, choice: Choice) -> Result<()> {
        match choice {
            Choice::Open => self.show_window(),
            Choice::Go(place) => self.go_to_place(place),
            Choice::EditFolder(id) => self.modal = Some(Modal::Folder(id)),
            Choice::OpenChat(id) => self.open_row(Open::Chat { chat_id: id, at: None }),
            Choice::Quit => return self.quit(),
            Choice::React(message_id) => self.emoji = Some(EmojiPanel::new(Purpose::React { message_id }, self.often.clone())),
            Choice::Quick(message_id, emoji) => self.react(message_id, &emoji),
            Choice::CopyText(text) => copy_text(self.hwnd, &text)?,
            Choice::Quote(message_id, part) => {
                self.start_reply(message_id);
                self.quote_part(part);
            }
            Choice::Star(message_id, on) => self.act(Command::Star { message_id, on }),
            Choice::AskPin(message_id) => self.modal = Some(Modal::Pin(message_id)),
            Choice::Pin(message_id, seconds) => self.act(Command::Pin { message_id, seconds }),
            Choice::PickFiles => self.modal = Some(Modal::PickFile),
            Choice::CutScreen => self.cut_screen(),
            Choice::ShareContacts => self.pick_contacts(),
            Choice::FindPlace => self.find_place(),
            Choice::SendPlace { chat_id, latitude, longitude } => self.send_place(chat_id, latitude, longitude),
            Choice::SendToSeveral => return self.send_to_several(),
            Choice::Respell { from, to, text } => self.composer.replace(from, to, &text),
            Choice::EditText(message) => self.composer.edit(message),
            Choice::DeleteAll { messages, for_everyone } => {
                self.stop_choosing();
                for message_id in messages {
                    if for_everyone {
                        self.act(Command::Revoke { message_id });
                    } else {
                        self.choose(Choice::DeleteHere(message_id))?;
                    }
                }
            }
            Choice::Choose(message_id) => self.choose_message(message_id),
            Choice::AskRemind(message_id) => self.modal = Some(Modal::Remind(message_id)),
            Choice::Remind(message_id, time) => self.remind(message_id, time),
            Choice::AskFolders(chat_id) => {
                let folders = self.folders.iter().map(|one| (one.id, one.name.clone(), one.chats.contains(&chat_id))).collect();
                self.modal = Some(Modal::Folders { chat_id, folders });
            }
            Choice::PutInFolder { folder, chat_id, on } => self.change_folders(move |store| store.put_in_folder(folder, chat_id, on)),
            Choice::NameFolder(naming) => return self.name_folder(naming),
            Choice::DeleteFolder(id) => self.change_folders(move |store| store.delete_folder(id)),
            Choice::EditPhoto(index) => self.edit_photo(index),
            Choice::Poll => return self.open_poll(),
            Choice::Event => return self.open_event(),
            Choice::AskLabels(what) => self.ask_labels(what),
            Choice::AllLabels => self.modal = Some(Modal::AllLabels(self.labels.clone())),
            Choice::OneLabel(label) => self.modal = Some(Modal::OneLabel(label)),
            Choice::Label(change) => self.change_label(change),
            Choice::ShowLabel { key, messages } => self.show_label(key, messages),
            Choice::KeepAnswer(message_id) => {
                if let Some(message) = self.conversation.message(message_id) {
                    return self.name_folder(Naming::Shortcut(mentions::plain(&message.text, &message.mentions)));
                }
            }
            Choice::Answers => self.modal = Some(Modal::Answers { replies: self.replies.clone(), delete: false }),
            Choice::ForgetAnswers => self.modal = Some(Modal::Answers { replies: self.replies.clone(), delete: true }),
            Choice::DeleteAnswer(id) => self.change_answers(move |store| store.delete_quick_reply(&id)),
            Choice::Write(text) => self.composer.insert(&text),
            Choice::AskLook(chat_id) => self.modal = Some(Modal::ChatLook { chat_id, online: self.state == Some(State::Online) }),
            Choice::ChatColor(chat_id, color) => self.choose_look(chat_id, color),
            Choice::SharedLook(chat_id, look) => self.tell(Command::Look { chat_id, look }),
            Choice::Community(change) => self.change_community(change),
            Choice::Group(chat_id, change) => self.change_group(chat_id, change),
            Choice::AskMute(chat_id) => self.modal = Some(Modal::Mute(chat_id)),
            Choice::Reply(message_id) => self.start_reply(message_id),
            Choice::Copy(message_id) => {
                if let Some(message) = self.conversation.message(message_id) {
                    copy_text(self.hwnd, &mentions::plain(&message.text, &message.mentions))?;
                }
            }
            Choice::Edit(message_id) => {
                if let Some(text) = self.conversation.message(message_id).map(|message| message.text.clone()) {
                    self.attachment = None;
                    self.more.clear();
                    self.draft = Draft::Edit { message_id };
                    self.clear_composer()?;
                    self.composer.insert(&text);
                }
            }
            Choice::Forward(message_id) => return self.start_forward(message_id),
            Choice::Info(message_id) => {
                self.show_info(message_id);
                return Ok(());
            }
            Choice::AskRevoke(message_id) => self.modal = Some(Modal::ConfirmRevoke { message_id }),
            Choice::Revoke(message_id) => self.act(Command::Revoke { message_id }),
            Choice::DeleteHere(message_id) => {
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    let deleted = store.delete_message(message_id);
                    notifier.finish(deleted.map(|()| Event::Update(Update::Changed)));
                });
            }
            Choice::Attach(paths) => self.attach_files(paths),
            Choice::StatusFile(path) => {
                self.attach_file(path);
                self.redraw();
                return Ok(());
            }
            Choice::DeleteStatus(message_id) => {
                self.delete_status(message_id);
                return Ok(());
            }
            Choice::StickerFrom(path) => self.make_sticker(path),
            Choice::Chat(chat_id, change) => self.act(Command::Chat { chat_id, change }),
            Choice::ReadChat(chat_id) => self.read_chat(chat_id),
            Choice::AskBlock(chat_id, name) => self.modal = Some(Modal::ConfirmBlock { chat_id, name }),
            Choice::Details(chat_id) => {
                let chat = self.chats.iter().find(|chat| chat.id == chat_id);
                if let Some((jid, name)) = chat.map(|chat| (chat.jid.clone(), chat.name.clone())) {
                    self.show_profile(jid, Some(name));
                }
                return Ok(());
            }
            Choice::Person(jid) => {
                self.open_person(jid);
                return Ok(());
            }
            Choice::MoveSticker(hash, by) => {
                self.move_favorite(hash, by);
                return Ok(());
            }
            Choice::ToggleSticker(hash) => {
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    let changed = store.toggle_favorite(&hash, crate::ui::clock::now());
                    notifier.finish(changed.and_then(|_| store.stickers(300)).map(Event::Stickers));
                });
                return Ok(());
            }
            Choice::FavoriteSticker(message_id) => {
                let Some(message) = self.conversation.message(message_id) else { return Ok(()) };
                let (hash, notifier) = (message.media.hash.clone(), self.notifier.clone());
                self.worker.run(move |store| {
                    let changed = store.toggle_favorite(&hash, crate::ui::clock::now());
                    notifier.finish(changed.map(|added| {
                        let text = if added { "Added to your favourite stickers." } else { "Removed from your favourite stickers." };
                        Event::Update(Update::Notice(text.into()))
                    }));
                });
                return Ok(());
            }
            Choice::AskSaveAs(message_id, name) => {
                self.modal = Some(Modal::SaveAs { message_id, name });
                return Ok(());
            }
            Choice::SaveAs(message_id, target) => {
                self.when_here(message_id, Next::Save(target));
                return Ok(());
            }
            Choice::GroupPicture(chat_id, path) => self.group_picture_picked(chat_id, path),
            Choice::NewGroup => self.new_group(),
            Choice::CallSeveral { video } => self.choose_for_call(CallWith::New { video }),
            Choice::NewCallLink { video } => {
                self.notice = Some("Making the link…".into());
                self.tell(Command::NewCallLink { video });
            }
            Choice::CallGroup { jid, video } => self.tell(Command::Call { jid, video }),
            Choice::JoinCall(invite) => self.tell(Command::JoinCall(invite)),
            Choice::Join(code) => {
                self.notice = Some("Joining…".into());
                self.tell(Command::Join { code });
            }
            Choice::Report(message_id) => self.tell(Command::Report { message_id }),
            Choice::AskLasts(chat_id) => self.modal = Some(Modal::Lasts(chat_id)),
            Choice::AskEmpty { chat_id, name, whole } => self.modal = Some(Modal::ConfirmEmpty { chat_id, name, whole }),
            Choice::Font(font) => return self.choose_font(font),
            Choice::Color(color) => self.choose_own_color(color),
            Choice::AskBackground(chat_id) => self.modal = Some(Modal::Background(chat_id)),
            Choice::PickBackground(chat_id) => self.modal = Some(Modal::PickBackground(chat_id)),
            Choice::Background(chat_id, file) => self.choose_background(chat_id, file),
            Choice::AskSymbol(id) => self.modal = Some(Modal::Symbols(id)),
            Choice::FolderIcon(id, symbol) => self.change_folders(move |store| store.set_folder_icon(id, symbol)),
            Choice::AskReasons(id) => self.modal = self.folders.iter().find(|folder| folder.id == id).cloned().map(Modal::Reasons),
            Choice::FolderRules(id, rules, word) => self.change_folders(move |store| store.set_folder_rules(id, rules, &word)),
            Choice::WantType(kind) => return self.want_type(kind),
            Choice::WantTime(days) => return self.want_time(days),
            Choice::WantWriter(jid) => return self.want_writer(jid),
            Choice::Beside(chat_id) => return self.open_beside(chat_id),
            Choice::Window(chat_id) => return self.open_window(chat_id),
            Choice::SaveFolder(folder) => self.choose_save_folder(Some(folder)),
            Choice::OwnPicture(path) => {
                self.prepare_file(path, true);
                return Ok(());
            }
            Choice::RemovePicture => {
                self.tell(Command::RemovePicture);
                return Ok(());
            }
        }
        self.place_boxes();
        self.focus_composer();
        self.redraw();
        Ok(())
    }

    pub(super) fn start_reply(&mut self, message_id: i64) {
        let Some(message) = self.conversation.message(message_id) else { return };
        let text = match (message.text.as_str(), message.kind) {
            ("", kind) => kind.label().to_owned(),
            (text, _) => mentions::plain(text, &message.mentions).replace('\n', " "),
        };
        let name = if message.outgoing { "You".into() } else { message.sender_name.clone() };
        self.draft = Draft::Reply { message_id, name, text, part: None };
    }

    /// Answers only these words of the message being replied to.
    fn quote_part(&mut self, words: String) {
        if let Draft::Reply { text, part, .. } = &mut self.draft {
            *text = words.replace('\n', " ");
            *part = Some(words);
        }
    }

    /// Opens your last message for a change, if it still can be.
    pub(super) fn edit_last(&mut self) -> Result<()> {
        let now = crate::ui::clock::now();
        let last = self.conversation.last_where(|message| message.outgoing && !message.deleted);
        match last.filter(|message| Menu::of(message, now).is_editable()).map(|message| message.id) {
            Some(message_id) => self.choose(Choice::Edit(message_id)),
            None => Ok(()),
        }
    }

    /// The message being answered, which then no longer is.
    pub(super) fn take_reply(&mut self) -> Option<Reply> {
        match std::mem::take(&mut self.draft) {
            Draft::Reply { message_id, part, .. } => Some(Reply { message_id, part }),
            other => {
                self.draft = other;
                None
            }
        }
    }

    /// Copies what is marked in the chat.
    pub(super) fn copy_marked(&mut self) -> Result<()> {
        match self.conversation.marked() {
            Some((_, text)) => copy_text(self.hwnd, &text),
            None => Ok(()),
        }
    }

    /// Reacts, or takes the reaction back when it is already yours.
    pub(super) fn react(&mut self, message_id: i64, emoji: &str) {
        let taken = self.conversation.message(message_id).is_some_and(|message| {
            message.reactions.iter().any(|reaction| reaction.mine && reaction.emoji == emoji)
        });
        let emoji = if taken { String::new() } else { emoji.to_owned() };
        self.act(Command::React { message_id, emoji });
        self.load_favorite_emoji();
    }

    pub(super) fn pick(&mut self, pick: Pick) {
        match pick {
            Pick::Emoji(emoji) => self.pick_emoji(emoji),
            Pick::Often(index) => {
                let emoji = self.emoji.as_ref().and_then(|panel| panel.often.get(index)).cloned();
                if let Some(emoji) = emoji {
                    self.pick_emoji(&emoji);
                }
            }
            Pick::MakeSticker => self.modal = Some(Modal::PickStickerPhoto),
            Pick::Tab(tab) => {
                if let Some(panel) = &mut self.emoji {
                    panel.show(tab);
                }
                if tab == Tab::Stickers {
                    let notifier = self.notifier.clone();
                    self.worker.run(move |store| notifier.finish(store.stickers(300).map(Event::Stickers)));
                }
            }
            Pick::Sticker(index) => {
                let chosen = self.emoji.as_ref().and_then(|panel| panel.stickers.get(index));
                if let Some(message_id) = chosen.map(|sticker| sticker.message_id) {
                    self.emoji = None;
                    self.send_sticker(Sticker::Again { message_id });
                }
            }
        }
        self.redraw();
    }

    fn make_sticker(&mut self, path: PathBuf) {
        let (folder, notifier, decoder) = (self.media_folder(), self.notifier.clone(), self.decoder.clone());
        std::thread::spawn(move || {
            let small = std::fs::metadata(&path).is_ok_and(|file| file.len() <= LARGEST_PHOTO);
            let data = if small { std::fs::read(&path).unwrap_or_default() } else { Vec::new() };
            decoder.sticker(data, move |made| {
                let name = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_millis());
                let path = folder.join(format!("sticker-{name}.webp"));
                let saved = made.filter(|file| {
                    std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, file)).is_ok()
                });
                notifier.send(match saved {
                    Some(file) => Event::Attached(Attachment::Sticker { path, file }),
                    None => Event::Update(Update::Notice("This photo could not be made into a sticker.".into())),
                });
            });
        });
    }

    fn send_sticker(&mut self, sticker: Sticker) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        let reply_to = self.take_reply();
        self.place_boxes();
        if self.backend.is_some() {
            return self.tell(Command::Sticker { chat_id, sticker, reply_to });
        }
        // Demo mode has nobody to send to, so the copy counts as sent.
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let mut message = NewMessage { chat_id, kind: Kind::Sticker, ..Default::default() };
            if let Sticker::Again { message_id } = &sticker {
                let Ok(target) = store.target(*message_id) else { return };
                message.file = target.file;
                message.media = store.media(*message_id).unwrap_or_default();
                message.thumb = store.thumb(*message_id).unwrap_or_default();
            } else if let Sticker::New { path } = &sticker {
                message.file = Some(path.to_string_lossy().into_owned());
                message.media.hash = path.to_string_lossy().into_owned();
                (message.media.width, message.media.height) = (512, 512);
            }
            notifier.send(Event::StoreLocally(Box::new(message), reply_to));
        });
    }

    fn pick_emoji(&mut self, emoji: &str) {
        match self.emoji.as_ref().map(|panel| panel.purpose) {
            // Stays open, since people often add several.
            Some(Purpose::Write) => self.composer.insert(emoji),
            Some(Purpose::React { message_id }) => {
                self.emoji = None;
                self.react(message_id, emoji);
            }
            None => {}
        }
        self.redraw();
    }

    /// Sends a change to WhatsApp. Demo mode only changes what is stored.
    pub(super) fn act(&self, command: Command) {
        if self.backend.is_some() {
            return self.tell(command);
        }
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let changed = change_locally(store, command);
            notifier.finish(changed.map(|()| Event::Update(Update::Changed)));
        });
    }

    pub(super) fn attach_files(&mut self, paths: Vec<PathBuf>) {
        if paths.len() > MOST_FILES {
            self.notice = Some(format!("Only the first {MOST_FILES} files were taken."));
        }
        for path in paths.into_iter().take(MOST_FILES) {
            self.attach_file(path);
        }
    }

    /// Attaches a photo as a photo, and anything else as a file.
    pub(super) fn attach_file(&mut self, path: PathBuf) {
        if files::extension(&path.to_string_lossy()) == "gif" && self.statuses_page.is_none() {
            self.attach_gif(path);
        } else if files::is_photo(&path.to_string_lossy()) {
            self.prepare_file(path, false);
        } else if files::is_video(&path.to_string_lossy()) {
            self.notice = Some("Getting the video ready…".into());
            self.redraw();
            let (folder, notifier) = (self.media_folder(), self.notifier.clone());
            std::thread::spawn(move || {
                notifier.send(match prepare_video(&path, &folder) {
                    Ok(video) => Event::Attached(Attachment::Video(video)),
                    // Windows cannot read it, but it can still be sent.
                    Err(_) => attached_as_file(path),
                });
            });
        } else {
            self.notifier.send(attached_as_file(path));
        }
    }

    /// Reads a photo to send, or cropped square as your profile picture.
    pub(super) fn prepare_file(&mut self, path: PathBuf, own: bool) {
        let (notifier, decoder) = (self.notifier.clone(), self.decoder.clone());
        std::thread::spawn(move || {
            let small = std::fs::metadata(&path).is_ok_and(|file| file.len() <= LARGEST_PHOTO);
            let data = if small { std::fs::read(&path).unwrap_or_default() } else { Vec::new() };
            let source = Arc::new(data);
            decoder.prepare(source.clone(), if own { FACE } else { PHOTO }, own, move |photo| {
                notifier.send(match (own, photo) {
                    (true, photo) => Event::OwnPicture(photo),
                    (false, Some(ready)) => Event::Attached(Attachment::Photo(PhotoDraft { ready, source })),
                    // Not readable as a picture, but it can still be sent.
                    (false, None) => attached_as_file(path),
                });
            });
        });
    }

    pub(super) fn attach_clipboard(&mut self) {
        if let Some(data) = clipboard_picture(self.hwnd) {
            let notifier = self.notifier.clone();
            let source = Arc::new(data);
            self.decoder.prepare(source.clone(), PHOTO, false, move |photo| {
                if let Some(ready) = photo {
                    notifier.send(Event::Attached(Attachment::Photo(PhotoDraft { ready, source })));
                }
            });
        }
    }

    pub(super) fn attached(&mut self, attachment: Attachment) {
        if self.statuses_page.is_some() {
            return self.status_attached(attachment);
        }
        if matches!(self.draft, Draft::Edit { .. }) {
            self.draft = Draft::New;
        }
        self.notice = None;
        if self.attachment.is_some() && !matches!(attachment, Attachment::Sticker { .. }) {
            // Goes along with those chosen before it.
            self.more.push(attachment);
            return self.place_boxes();
        }
        let preview = match &attachment {
            Attachment::Photo(photo) => Some(&photo.ready.preview),
            Attachment::Video(video) => Some(&video.preview),
            Attachment::Sticker { file, .. } => Some(file),
            Attachment::File { .. } => None,
        };
        self.images.forget(&ATTACHED);
        if let Some(preview) = preview {
            self.show_attached(preview);
        }
        self.attachment = Some(attachment);
        self.place_boxes();
        self.focus_composer();
    }

    pub(super) fn show_attached(&self, preview: &[u8]) {
        let notifier = self.notifier.clone();
        self.decoder.decode(ATTACHED, preview.to_vec(), move |key, pixels| {
            notifier.send(Event::Image { key, pixels });
        });
    }

    pub(super) fn cancel_draft(&mut self) -> Result<()> {
        if matches!((&self.attachment, &self.draft), (None, Draft::New)) {
            self.dismiss_card();
        } else if !self.more.is_empty() {
            self.more.clear();
            self.attachment = None;
        } else if self.attachment.take().is_none() && matches!(std::mem::take(&mut self.draft), Draft::Edit { .. }) {
            self.clear_composer()?;
        }
        self.place_boxes();
        self.redraw();
        Ok(())
    }

    /// Whether the bar above the message box is needed.
    pub(super) fn has_bar(&self) -> bool {
        self.attachment.is_some() || self.card.is_some() || !matches!(self.draft, Draft::New)
    }

    pub(super) fn send_message(&mut self) -> Result<()> {
        let Some(chat_id) = self.conversation.chat_id else { return Ok(()) };
        let text = self.composer.text()?.trim().to_owned();
        if text.is_empty() && self.attachment.is_none() {
            return Ok(());
        }
        if self.changing > 0 && !self.changeable().is_empty() {
            // Goes by itself once the photo is ready.
            self.send_changed = true;
            return Ok(());
        }
        if let Some(Attachment::Sticker { path, .. }) = &self.attachment {
            // Stickers carry no caption; whatever is typed stays in the box.
            let path = path.clone();
            self.attachment = None;
            self.emoji = None;
            self.send_sticker(Sticker::New { path });
            return self.show_newest(chat_id);
        }
        let reply_to = self.take_reply();
        let draft = std::mem::take(&mut self.draft);
        if let Some(attachment) = self.attachment.take() {
            self.send_attachment(chat_id, attachment, text, reply_to);
            // The words went with the first one.
            for attachment in std::mem::take(&mut self.more) {
                if let Attachment::Sticker { path, .. } = attachment {
                    self.send_sticker(Sticker::New { path });
                    continue;
                }
                self.send_attachment(chat_id, attachment, String::new(), None);
            }
            self.hd = false;
        } else if let Draft::Edit { message_id } = draft {
            self.act(Command::Edit { message_id, text });
        } else if self.backend.is_some() {
            let (text, mentions) = self.with_mentions(&text);
            let card = self.card_for(&text);
            self.tell(Command::Send { chat_id, text, reply_to, mentions, card });
        } else {
            let (text, mentions) = self.with_mentions(&text);
            let mut message = NewMessage { chat_id, mentions, ..Default::default() };
            if let Some(card) = self.card_for(&text) {
                (message.media.title, message.media.detail, message.thumb) = (card.title, card.detail, card.picture);
            }
            message.text = text;
            self.store_locally(message, reply_to);
        }
        self.emoji = None;
        self.clear_composer()?;
        self.forget_draft(chat_id);
        self.place_boxes();
        self.show_newest(chat_id)
    }

    /// The words as they are sent, and who is named in them.
    fn with_mentions(&self, text: &str) -> (String, Vec<String>) {
        let (text, mut mentions) = mentions::to_send(text, &self.picked);
        if mentions.iter().any(|jid| jid == mentions::EVERYONE) {
            mentions = self.members.iter().map(|person| person.jid.clone()).collect();
        }
        (text, mentions)
    }

    fn send_attachment(&self, chat_id: i64, attachment: Attachment, text: String, reply_to: Option<Reply>) {
        match attachment {
            Attachment::Photo(photo) => {
                self.save_photo(photo, self.hd, text, move |photo| Event::PhotoReady { chat_id, photo, reply_to });
            }
            Attachment::Video(video) => self.send_video(chat_id, video, text, reply_to),
            // Sent by itself.
            Attachment::Sticker { .. } => {}
            Attachment::File { path, name, size } => {
                self.send_document(chat_id, Document { path, name, size, caption: text }, reply_to);
            }
        }
    }

    /// Writes a photo to the media folder, then hands it on. Several are done
    /// one after the other, so they arrive in the order they were chosen.
    pub(super) fn save_photo(
        &self,
        photo: PhotoDraft,
        hd: bool,
        caption: String,
        ready: impl FnOnce(Photo) -> Event + Send + 'static,
    ) {
        let (folder, notifier) = (self.media_folder(), self.notifier.clone());
        let PhotoDraft { ready: usual, source } = photo;
        let longest = if hd { PHOTO_HD } else { PHOTO };
        // Made again only when a larger one is wanted.
        let again = if hd { source } else { Arc::default() };
        self.decoder.prepare(again, longest, false, move |larger| {
            let photo = larger.unwrap_or(usual);
            let name = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());
            let path = folder.join(format!("photo-{name}.jpg"));
            let saved = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, &photo.jpeg));
            let Prepared { width, height, preview, .. } = photo;
            notifier.send(match saved {
                Ok(()) => ready(Photo { path, caption, preview, width, height }),
                Err(error) => Event::Failed(format!("the photo could not be saved: {error}")),
            });
        });
    }

    fn send_video(&self, chat_id: i64, ready: ReadyVideo, caption: String, reply_to: Option<Reply>) {
        let ReadyVideo { look, path, preview, seconds, width, height, size, .. } = ready;
        if self.backend.is_some() {
            let video = Video { look, path, caption, preview, seconds, width, height, size };
            return self.tell(Command::Video { chat_id, video, reply_to });
        }
        let message = NewMessage {
            chat_id,
            kind: Kind::Video,
            text: caption,
            file: Some(path.to_string_lossy().into_owned()),
            thumb: Some(preview),
            media: Media { seconds, width, height, size, ..Default::default() },
            ..Default::default()
        };
        self.store_locally(message, reply_to);
    }

    fn watch(&mut self, path: PathBuf) {
        // Two sounds at once help nobody.
        self.playback = None;
        self.emoji = None;
        match VideoPlayer::open(self.hwnd, &path, super::WM_VIDEO) {
            Ok(player) => {
                self.video = Some(player);
                self.place_boxes();
                self.animate_video();
            }
            // Windows lacks the codec; another player may have it.
            Err(_) => open_file(path),
        }
        self.redraw();
    }

    /// Shows a message that may be seen once. Its file goes when it is closed.
    pub(super) fn show_once(&mut self, message_id: i64, path: PathBuf) {
        self.conversation.set_busy(message_id, false);
        self.once = Some(path.clone());
        match path.extension().and_then(|ending| ending.to_str()) {
            Some("jpg") => {
                self.viewer = Some(path.to_string_lossy().into_owned());
                self.place_boxes();
            }
            Some("ogg") => self.play(message_id, path),
            _ => self.watch(path),
        }
    }

    /// Deletes what was opened to be seen once.
    pub(super) fn end_once(&mut self) {
        if let Some(path) = self.once.take() {
            // A player may need a moment to let go of it; what is left goes
            // when RustyWhats next starts.
            std::thread::spawn(move || {
                for _ in 0..20 {
                    if std::fs::remove_file(&path).is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
        }
    }

    pub(super) fn close_video(&mut self) {
        self.video = None;
        self.end_once();
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    pub(super) fn press_video(&mut self, press: player::Press) -> Result<()> {
        let Some(video) = &self.video else { return Ok(()) };
        match press {
            player::Press::Close => self.close_video(),
            player::Press::Toggle => video.toggle()?,
            player::Press::Seek(to) => video.seek(to)?,
            player::Press::Float => {
                self.float_video();
                return Ok(());
            }
        }
        self.animate_video();
        self.redraw();
        Ok(())
    }

    /// Moves the time along while a video is open.
    pub(super) fn animate_video(&self) {
        if self.video.is_some() {
            unsafe { SetTimer(Some(self.hwnd), super::VIDEO_TIMER, 250, None) };
        }
    }

    fn send_document(&self, chat_id: i64, document: Document, reply_to: Option<Reply>) {
        if self.backend.is_some() {
            return self.tell(Command::Document { chat_id, document, reply_to });
        }
        let message = NewMessage {
            chat_id,
            kind: Kind::File,
            text: document.caption,
            file: Some(document.path.to_string_lossy().into_owned()),
            media: Media { name: document.name, size: document.size, ..Default::default() },
            ..Default::default()
        };
        self.store_locally(message, reply_to);
    }

    /// Does something with a message's file now, or once it has arrived.
    pub(super) fn when_here(&mut self, message_id: i64, next: Next) {
        let file = self.conversation.message(message_id).and_then(|message| message.file.clone());
        match file.map(PathBuf::from).filter(|file| file.exists()) {
            Some(file) => self.use_file(file, next),
            None => {
                self.waiting_files.retain(|(waiting, _)| *waiting != message_id);
                self.waiting_files.push((message_id, next));
                self.conversation.set_busy(message_id, true);
                self.tell(Command::Fetch { message_id, asked: true });
                self.redraw();
            }
        }
    }

    pub(super) fn file_arrived(&mut self, message_id: i64, path: PathBuf) {
        self.conversation.set_busy(message_id, false);
        if let Some(at) = self.waiting_files.iter().position(|(waiting, _)| *waiting == message_id) {
            let (_, next) = self.waiting_files.remove(at);
            self.use_file(path, next);
        }
    }

    pub(super) fn file_missing(&mut self, message_id: i64, reason: String) {
        self.conversation.set_busy(message_id, false);
        let asked = self.waiting_files.iter().any(|(waiting, _)| *waiting == message_id)
            || self.play_next == Some(message_id)
            || self.photo_pressed == Some(message_id);
        self.waiting_files.retain(|(waiting, _)| *waiting != message_id);
        self.play_next = self.play_next.filter(|waiting| *waiting != message_id);
        // Files fetched on RustyWhats's own account fail quietly.
        if asked {
            self.notice = Some(reason);
        }
    }

    pub(super) fn use_file(&mut self, path: PathBuf, next: Next) {
        match next {
            Next::Open => open_file(path),
            Next::Watch => self.watch(path),
            Next::Save(target) => {
                let notifier = self.notifier.clone();
                std::thread::spawn(move || {
                    let text = match std::fs::copy(path, &target) {
                        Ok(_) => format!("Saved to {}", target.display()),
                        Err(error) => format!("The file could not be saved: {error}"),
                    };
                    notifier.send(Event::Update(Update::Notice(text)));
                });
            }
        }
    }

    pub(super) fn press_file(&mut self, message_id: i64) {
        if self.is_coming(message_id) {
            return;
        }
        let Some(message) = self.conversation.message(message_id) else { return };
        if message.media.once > 0 {
            if message.media.once == ONCE && !message.outgoing {
                self.conversation.set_busy(message_id, true);
                self.tell(Command::Once { message_id });
            }
            return;
        }
        if message.kind == Kind::Contact {
            let cards = parts::cards(&message.media.extra);
            let known: Vec<_> = cards.into_iter().filter(|card| !card.jid.is_empty()).collect();
            match &known[..] {
                [] => {}
                [card] => self.open_person(card.jid.clone()),
                _ => self.modal = Some(Modal::Contacts(known)),
            }
            return;
        }
        let name = message.media.name.clone();
        if files::is_program(&name) {
            self.notice = Some("This is a program. Right-click it to save it if you trust who sent it.".into());
            self.redraw();
        } else {
            self.when_here(message_id, Next::Open);
        }
    }

    pub(super) fn photo_ready(&mut self, chat_id: i64, photo: Photo, reply_to: Option<Reply>) {
        if self.backend.is_some() {
            return self.tell(Command::Photo { chat_id, photo, reply_to });
        }
        let message = NewMessage {
            chat_id,
            kind: Kind::Photo,
            text: photo.caption,
            file: Some(photo.path.to_string_lossy().into_owned()),
            thumb: Some(photo.preview),
            media: Media { width: photo.width, height: photo.height, ..Default::default() },
            ..Default::default()
        };
        self.store_locally(message, reply_to);
    }

    /// Opens a photo, downloading it first if needed.
    /// A double click on a message answers it.
    pub(super) fn double_click(&mut self, x: f32, y: f32) -> Result<()> {
        // The first click of the pair may have opened a photo.
        let opened = self.photo_pressed.take().filter(|_| self.viewer.is_some() || self.video.is_some());
        if opened.is_some() {
            self.video = None;
            self.close_viewer();
        }
        let covered = self.viewer.is_some() || self.link_panel.is_some() || self.has_page() || self.emoji.is_some();
        let hit = self.conversation.hit(x, y).filter(|_| !covered && self.areas().messages.contains(x, y));
        let message_id = match (opened, hit) {
            (Some(message_id), _) => message_id,
            (_, Some(Hit::Message { message_id } | Hit::Photo { message_id })) => message_id,
            // Elsewhere two quick clicks are simply two clicks.
            _ => return self.click(x, y),
        };
        if self.conversation.message(message_id).is_some_and(|message| !message.deleted) {
            self.start_reply(message_id);
            self.place_boxes();
            self.focus_composer();
            self.redraw();
        }
        Ok(())
    }

    pub(super) fn press_photo(&mut self, message_id: i64) {
        if self.is_coming(message_id) {
            return;
        }
        self.photo_pressed = Some(message_id);
        if let Some(sticker) = self.conversation.message(message_id).filter(|message| message.kind == Kind::Sticker) {
            if sticker.media.seconds > 0 {
                return self.play_sticker(message_id);
            }
            return self.tell(Command::Fetch { message_id, asked: true });
        }
        if self.conversation.message(message_id).is_some_and(|message| message.kind == Kind::Video) {
            return self.when_here(message_id, Next::Watch);
        }
        let file = self.conversation.message(message_id).and_then(|message| message.file.clone());
        match file.filter(|file| std::path::Path::new(file).exists()) {
            Some(file) => {
                self.look_at(file, message_id);
            }
            None => self.tell(Command::Fetch { message_id, asked: true }),
        }
    }
}

fn change_locally(store: &mut Store, command: Command) -> crate::store::Result<()> {
    if let Command::Chat { chat_id, change } = command {
        return store.change_chat(chat_id, change);
    }
    let (Command::React { message_id, .. }
    | Command::Edit { message_id, .. }
    | Command::Star { message_id, .. }
    | Command::Pin { message_id, .. }
    | Command::Revoke { message_id }) =
        &command
    else {
        return Ok(());
    };
    let target = store.target(*message_id)?;
    let (chat, id) = (target.chat.as_str(), target.remote_id.as_str());
    match &command {
        Command::React { emoji, .. } => store.react(chat, id, "me", emoji, crate::ui::clock::now()),
        Command::Edit { text, .. } => store.edit(chat, id, "me", text).map(drop),
        Command::Star { on, .. } => store.star(chat, id, *on),
        Command::Pin { seconds, .. } => {
            store.pin_message(chat, id, *seconds > 0, crate::ui::clock::now() + i64::from(*seconds))
        }
        _ => store.revoke(chat, id, "me").map(drop),
    }
}

/// What a message shows as its text.
pub(crate) fn shown_text(message: &Message) -> &str {
    if message.deleted { DELETED } else { &message.text }
}

/// What to do with a file once it is on this computer.
pub(super) enum Next {
    Open,
    Watch,
    Save(PathBuf),
}

fn attached_as_file(path: PathBuf) -> Event {
    let name = files::safe_name(&path.to_string_lossy());
    match std::fs::metadata(&path) {
        Ok(file) if file.is_file() && (1..=LARGEST_FILE).contains(&file.len()) => {
            Event::Attached(Attachment::File { path, name, size: file.len() })
        }
        Ok(file) if file.is_file() && file.len() > 0 => {
            Event::Update(Update::Notice("WhatsApp accepts files up to 2 GB.".into()))
        }
        _ => Event::Update(Update::Notice("This file is empty or cannot be read.".into())),
    }
}

/// Shows a file in the program the user chose for its kind. Programs are
/// refused here too, whatever the caller checked.
fn pick_folder(owner: HWND) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path?.into())
    }
}

pub(super) fn open_folder(folder: &std::path::Path) {
    explore(format!("\"{}\"", folder.display()));
}

pub(super) fn show_in_folder(file: &std::path::Path) {
    explore(format!("/select,\"{}\"", file.display()));
}

fn explore(what: String) {
    std::thread::spawn(move || unsafe {
        ShellExecuteW(None, w!("open"), w!("explorer.exe"), &windows::core::HSTRING::from(what), None, SW_SHOWNORMAL);
    });
}

pub(super) fn open_file(path: PathBuf) {
    if files::is_program(&path.to_string_lossy()) {
        return;
    }
    let path = windows::core::HSTRING::from(path.as_os_str());
    std::thread::spawn(move || unsafe {
        ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL);
    });
}

/// Opens a web or mail address in the user's own program, and nothing else.
/// A question where the safe answer is chosen beforehand.
fn confirm(hwnd: HWND, title: &str, text: &str) -> bool {
    let (title, text) = (windows::core::HSTRING::from(title), windows::core::HSTRING::from(text));
    unsafe { MessageBoxW(Some(hwnd), &text, &title, MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2) == IDOK }
}

pub(super) fn open_address(address: &str) {
    let lower = address.to_ascii_lowercase();
    if !["https://", "http://", "mailto:"].iter().any(|start| lower.starts_with(start)) {
        return;
    }
    let address = windows::core::HSTRING::from(address);
    // Starting a browser can take a moment.
    std::thread::spawn(move || unsafe {
        ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL);
    });
}

pub(super) fn copy_text(hwnd: HWND, text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&*units))?;
        let place = GlobalLock(memory).cast::<u16>();
        if place.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        place.copy_from_nonoverlapping(units.as_ptr(), units.len());
        let _ = GlobalUnlock(memory);
        OpenClipboard(Some(hwnd))?;
        // Windows owns the memory once this succeeds.
        let result = EmptyClipboard()
            .and_then(|()| SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(memory.0))));
        CloseClipboard()?;
        result.map(drop)
    }
}

/// A copied picture as a complete BMP file; the clipboard omits the header.
fn clipboard_picture(hwnd: HWND) -> Option<Vec<u8>> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let read = || {
            let handle = GetClipboardData(CF_DIB.0.into()).ok()?;
            let memory = windows::Win32::Foundation::HGLOBAL(handle.0);
            let size = GlobalSize(memory);
            let place = GlobalLock(memory).cast::<u8>();
            if place.is_null() || size < 40 {
                return None;
            }
            let picture = std::slice::from_raw_parts(place, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(picture)
        };
        let picture = read();
        let _ = CloseClipboard();
        add_header(&picture?)
    }
}

fn add_header(picture: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize| Some(u32::from_le_bytes(picture.get(at..at + 4)?.try_into().ok()?));
    let (info, bits, compression) = (number(0)?, number(12)? >> 16, number(16)?);
    let masks = if info == 40 && compression == 3 { 12 } else { 0 };
    let colors = match (number(32)?, bits) {
        (0, 1..=8) => 1 << bits,
        (used, _) => used,
    };
    let start = 14 + info + masks + colors.checked_mul(4)?;
    let mut file = b"BM".to_vec();
    file.extend((picture.len() as u32 + 14).to_le_bytes());
    file.extend([0; 4]);
    file.extend(start.to_le_bytes());
    file.extend(picture);
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Status;

    #[test]
    fn a_copied_picture_gets_the_right_header() {
        let mut picture = vec![0u8; 40];
        picture[0] = 40;
        picture[14] = 24;
        let file = add_header(&picture).unwrap();
        assert_eq!((&file[..2], file[10], file.len()), (&b"BM"[..], 54, 54));
        (picture[14], picture[16]) = (32, 3);
        assert_eq!(add_header(&picture).unwrap()[10], 66, "colour masks come first");
        assert!(add_header(&[1, 2, 3]).is_none());
    }

    #[test]
    fn only_recent_sent_text_of_yours_can_be_edited() {
        let message = |outgoing, status, time, kind| Message {
            id: 1,
            chat_id: 1,
            sender: "me".into(),
            remote_id: "1".into(),
            time,
            outgoing,
            status,
            text: "a".into(),
            kind,
            sender_name: String::new(),
            edited: false,
            deleted: false,
            forwarded: false,
            mentions: Vec::new(),
            quote: None,
            file: None,
            has_thumb: false,
            media: Media::default(),
            expires: 0,
            starred: false,
            remind_at: 0,
            poll: None,
            labels: Vec::new(),
            reactions: Vec::new(),
        };
        let editable = |message| Menu::of(&message, 1_000).is_editable();
        assert!(editable(message(true, Status::Read, 900, Kind::Text)));
        assert!(!editable(message(false, Status::Read, 900, Kind::Text)));
        assert!(!editable(message(true, Status::Waiting, 900, Kind::Text)));
        assert!(!editable(message(true, Status::Read, 50, Kind::Text)));
        assert!(!editable(message(true, Status::Read, 900, Kind::Photo)));
    }
}

//! What the window and the connection say to each other. Neither knows how the
//! other works, so the window can be tested with a pretend connection.

use std::path::PathBuf;
use std::sync::Arc;

use crate::store::chats::ChatChange;
use crate::store::groups::Rule;
use crate::store::labels::LabelChange;
use crate::store::news::News;
use crate::store::statuses::Audience;
use crate::store::sync::Unread;
use crate::store::worker::Worker;
use crate::text::parts;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Connecting,
    /// Waiting for the phone to scan this code.
    Link { code: String },
    /// The codes ran out; [`Command::NewCode`] asks for more.
    LinkExpired,
    Online,
    Offline,
    /// WhatsApp no longer accepts this version of the library.
    Outdated,
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum Update {
    Communities(Vec<Community>),
    Invite(Invite),
    /// You are in this group now.
    Joined { jid: String },
    Requests { chat_id: i64, people: Vec<String> },
    /// A choice for the whole account was made elsewhere.
    Settings,
    State(State),
    /// Percentage of history received, when known.
    History(Option<u32>),
    /// New messages the user may want to be told about.
    News(Vec<News>),
    /// Chats or messages were added or changed.
    Changed,
    /// A message's file is on this computer and can be opened.
    File { message_id: i64, path: PathBuf },
    /// The address that lets people join a group.
    InviteLink(String),
    Presence { jid: String, online: bool, last_seen: i64 },
    /// Someone types or records a voice message, or stopped.
    Typing { chat: String, name: String, recording: Option<bool> },
    /// A message to be seen once, ready to be shown.
    Once { message_id: i64, path: PathBuf },
    /// A sticker's sound is here.
    Sound { message_id: i64, path: PathBuf },
    /// So many bytes of a file have been downloaded, or uploaded.
    Moved { message_id: i64, up: bool, done: u64, total: u64 },
    /// Over, with the reason if it did not work.
    MoveEnded { message_id: i64, problem: Option<String> },
    /// It could not be downloaded.
    NoFile { message_id: i64, reason: String },
    /// A profile picture was received or changed.
    Face { jid: String },
    /// Details of a person or group, with the picture's file if there is one.
    Profile { jid: String, picture: Option<String>, own: bool },
    /// [`Command::Find`] found this person.
    Found { jid: String },
    /// Answers [`Command::Preview`].
    Preview { address: String, card: Option<Card> },
    /// A call began, moved on or ended.
    Call(Call),
    /// Which pictures a call has changed.
    Pictures(Pictures),
    /// A new picture from your camera or theirs. In a call of several `from`
    /// is the address of whoever it shows.
    Picture { mine: bool, from: Option<String>, picture: crate::live_video::Picture },
    /// Who is in the call of several people now.
    Crowd(Crowd),
    /// The address of a new call that others can join.
    CallLink(String),
    /// Answers [`Command::LookAtCall`].
    CallInvite(CallInvite),
    /// The microphone is not as the screen shows it.
    Muted(bool),
    /// Answers [`Command::Audience`]; nothing when the phone has not said.
    Audience(Option<(Audience, Vec<String>)>),
    /// Something the user should know.
    Notice(String),
}

/// What the others in a chat see you doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    None,
    Typing,
    Recording,
}

/// The message being answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub message_id: i64,
    /// The words of it that are meant, when not all are.
    pub part: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupChange {
    Rename(String),
    Add(Vec<String>),
    Remove(String),
    /// Makes someone an admin, or no longer.
    Admin(String, bool),
    /// Asks for the invite link.
    Link,
    /// Makes a new one, which ends the old.
    ResetLink,
    Describe(String),
    /// A square JPEG, or nothing to remove it.
    Picture(Option<Vec<u8>>),
    Rule(Rule, bool),
    /// What the others see beside your name.
    Label(String),
    /// Lets someone in who asked to join, or not.
    Answer(String, bool),
    Leave,
}

/// A group someone invites you to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub code: String,
    pub name: String,
    pub description: String,
    pub members: usize,
    /// An admin must let you in.
    pub asks: bool,
}

/// What holds for the whole account, on your phone too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountChange {
    /// Whether links you send show a preview.
    Previews(bool),
    KeepArchived(bool),
    /// Seconds after which messages of new chats disappear.
    Lasts(u32),
    /// A short word on your profile, for a day; an empty one goes.
    Note(String),
}

/// A community and the groups in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Community {
    pub jid: String,
    pub name: String,
    /// You are one of its admins.
    pub admin: bool,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub jid: String,
    pub name: String,
    /// 0 where that is not told.
    pub people: u32,
    /// Where the admins write to everybody.
    pub announcements: bool,
    pub joined: bool,
}

/// `community` and `group` are addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommunityChange {
    New(String),
    Add { community: String, group: String },
    Remove { community: String, group: String },
    Join { community: String, group: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEvent {
    pub name: String,
    pub place: String,
    pub about: String,
    pub start: i64,
    /// 0 when that is not said.
    pub end: i64,
}

/// Looks that WhatsApp's own apps know, with a colour like theirs.
pub const LOOKS: [(&str, &str, u32); 3] =
    [("Default-Blue@Minimal", "Blue", 0x2878C8), ("Royal-Blue@Tonal", "Royal blue", 0x3050C8), ("Emerald", "Emerald", 0x109868)];

pub enum Command {
    Label(LabelChange),
    /// Asks which communities you are in.
    Communities,
    Community(CommunityChange),
    Event { chat_id: i64, event: NewEvent },
    Comment { message_id: i64, text: String },
    /// Gives everyone in the chat one of [`LOOKS`]; none takes it away.
    Look { chat_id: i64, look: Option<usize> },
    NewGroup { name: String, people: Vec<String> },
    /// Asks which group this code invites to.
    Invite { code: String },
    Join { code: String },
    /// Asks who wants to join a group of yours.
    Requests { chat_id: i64 },
    Account(AccountChange),
    /// Shows a message to the group's admins.
    Report { message_id: i64 },
    /// `reply_to` is the message being answered, if any.
    Send { chat_id: i64, text: String, reply_to: Option<Reply>, mentions: Vec<String>, card: Option<Card> },
    /// Opens a page to make a card for its link.
    Preview { address: String },
    Voice { chat_id: i64, voice: Voice, reply_to: Option<Reply> },
    Photo { chat_id: i64, photo: Photo, reply_to: Option<Reply> },
    /// Shares people of your contacts.
    Cards { chat_id: i64, cards: Vec<parts::Card> },
    Place { chat_id: i64, latitude: f64, longitude: f64 },
    Document { chat_id: i64, document: Document, reply_to: Option<Reply> },
    Video { chat_id: i64, video: Video, reply_to: Option<Reply> },
    Sticker { chat_id: i64, sticker: Sticker, reply_to: Option<Reply> },
    /// An empty `emoji` takes your reaction back.
    React { message_id: i64, emoji: String },
    Edit { message_id: i64, text: String },
    Star { message_id: i64, on: bool },
    /// Pins a message for everyone, for so many seconds; none unpins it.
    Pin { message_id: i64, seconds: u32 },
    /// Sends copies of a message to other chats.
    /// `plain` sends them as if written anew, without saying "forwarded".
    Forward { messages: Vec<i64>, chats: Vec<i64>, plain: bool },
    /// Asks who is in a group, unless that was done lately.
    Members { chat_id: i64 },
    /// Deletes one of your messages for everyone.
    Revoke { message_id: i64 },
    /// Asks for someone's details and full-size picture.
    Profile { jid: String },
    SetName(String),
    SetAbout(String),
    /// Your new profile picture, a square JPEG.
    SetPicture(Vec<u8>),
    RemovePicture,
    /// Looks up "@username", "@username key" or a phone number.
    Find { query: String },
    /// Looks for a newer profile picture.
    Picture { jid: String },
    /// Pins, mutes, archives or blocks a chat, on your phone too.
    Chat { chat_id: i64, change: ChatChange },
    Group { chat_id: i64, change: GroupChange },
    SaveContact { jid: String, name: String },
    /// `most` is how many answers one may choose; 0 for any number. `right`
    /// is the place of the right one, which makes it a quiz.
    Poll { chat_id: i64, question: String, answers: Vec<String>, most: u32, right: Option<usize> },
    /// Asks to hear when this person comes and goes.
    Watch { jid: String },
    Activity { chat_id: i64, activity: Activity },
    /// Opens a message that may be seen once.
    Once { message_id: i64 },
    /// Chooses options of a poll, by their places; none takes a vote back.
    Vote { message_id: i64, choices: Vec<usize> },
    /// Stops a download or an upload.
    StopMoving { message_id: i64 },
    /// Downloads the sound of a sticker.
    Sound { message_id: i64 },
    /// Downloads a message's file. When `asked` for by the user, the phone is
    /// asked to upload one again that WhatsApp no longer has.
    Fetch { message_id: i64, asked: bool },
    /// Tells the senders that you have read these messages.
    Read { chat_id: i64, messages: Vec<Unread> },
    /// Whether the window is in use. You appear online only while it is.
    Active(bool),
    /// Calls one person.
    Call { jid: String, video: bool },
    /// `video` turns the camera on for a video call.
    Answer { id: String, video: bool },
    Camera(bool),
    /// Calls these people together.
    CallMany { people: Vec<String>, video: bool },
    /// Rings more people into the call of several.
    CallMore { people: Vec<String> },
    /// Makes a link that others can join a call by.
    NewCallLink { video: bool },
    LookAtCall { address: String, video: bool },
    JoinCall(CallInvite),
    /// Shows your screen in the call, or stops that.
    Screen(bool),
    Hand(bool),
    /// Lets someone into the call who waits, or not.
    Admit { address: String, let_in: bool },
    /// Turns the other side's picture a quarter to the right.
    TurnPicture,
    /// Ends a call, or declines one that rings.
    HangUp { id: String },
    Mute(bool),
    /// Posts a status for these people.
    Post { post: Post, audience: Audience, people: Vec<String> },
    /// Asks who the phone lets see statuses.
    Audience,
    /// Stops a scheduled message.
    Unschedule { id: i64 },
    /// Looks at the scheduled messages now rather than in a few seconds.
    Scheduled,
    NewCode,
    Unlink,
    Stop,
}

/// How a video is shown by whoever gets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoLook {
    #[default]
    Usual,
    /// Without sound, over and over.
    Gif,
    Round,
}

#[derive(Clone, Debug)]
pub struct Video {
    pub look: VideoLook,
    pub path: PathBuf,
    pub caption: String,
    pub preview: Vec<u8>,
    pub seconds: u32,
    pub width: u32,
    pub height: u32,
    pub size: u64,
}

/// What is shown under a link.
#[derive(Clone, Debug)]
pub struct Card {
    pub title: String,
    pub detail: String,
    /// From the page, any size and kind; a small JPEG once made ready.
    pub picture: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub jid: String,
    pub incoming: bool,
    pub video: bool,
    pub phase: Phase,
}

/// Those in a call of several people, without you.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Crowd {
    pub people: Vec<InCall>,
    /// Address and name of those you may let in.
    pub waiting: Vec<(String, String)>,
    /// Your own hand is raised.
    pub hand: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InCall {
    /// As the call knows them.
    pub address: String,
    /// As the chats know them.
    pub jid: String,
    pub name: String,
    /// Connected, not only rung.
    pub here: bool,
    pub hand: bool,
    /// Shows their screen.
    pub screen: bool,
}

/// A call that a link leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallInvite {
    pub address: String,
    pub video: bool,
    /// Whose link it is.
    pub jid: String,
    pub name: String,
    /// Someone must let you in.
    pub waits: bool,
}

/// The pictures in a call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    pub mine: bool,
    pub theirs: bool,
    /// They would like to see each other.
    pub asked: bool,
    /// What you send is your screen, not the camera.
    pub screen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Calling,
    Ringing,
    Connecting,
    /// Both sides are connected, since this moment.
    Active { since: i64 },
    /// Over, with a word on why.
    Ended(String),
}

#[derive(Clone, Debug)]
pub enum Post {
    /// `tint` is the ground colour, 0xAARRGGBB.
    Text { text: String, tint: u32 },
    Photo(Photo),
    Video(Video),
}

#[derive(Clone, Debug)]
pub enum Sticker {
    /// One that came with an earlier message.
    Again { message_id: i64 },
    /// One just made here.
    New { path: PathBuf },
}

/// Any file, sent as it is.
#[derive(Clone, Debug)]
pub struct Document {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub caption: String,
}

#[derive(Clone, Debug)]
pub struct Photo {
    pub path: PathBuf,
    pub caption: String,
    pub preview: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub path: PathBuf,
    pub seconds: u32,
    pub waveform: Vec<u8>,
}

/// The setting that names the folder of your choice for downloads.
pub const SAVE_FOLDER: &str = "save.folder";

/// How files begin that may be seen once. They go when they are closed, or
/// when RustyWhats next starts.
pub const ONCE_FILE: &str = "once-";

pub type Notify = Arc<dyn Fn(Update) + Send + Sync>;

pub trait Backend {
    fn send(&self, command: Command);
}

/// Starts a connection once the window exists.
pub type Connect = Box<dyn FnOnce(Arc<Worker>, Notify) -> std::io::Result<Box<dyn Backend>>>;

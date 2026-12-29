//! The main window. This thread only draws and handles input; the database
//! runs elsewhere and answers with [`Event`]s.

mod about;
mod actions;
mod beside;
mod calling;
mod cards;
mod moments;
mod drafts;
mod editing;
mod finding;
mod folders;
mod groups;
mod looks;
mod menus;
mod gathering;
mod labelling;
mod naming;
mod outside;
mod panes;
mod pictures;
mod present;
mod profiles;
mod recording;
mod searching;
mod selecting;
mod sending;
mod sharing;
mod shelves;
mod stickers;
mod video_editing;
mod transferring;
mod viewing;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetDC, HDC, ReleaseDC, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_EVENT_ERROR;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub(crate) use self::actions::shown_text;
use self::stickers::Motion;
use self::actions::{ATTACHED, Attachment, Draft, Modal, Next, PhotoDraft};
use self::menus::{ChatMenu, Menu};
use super::calls::{self, CallsPage, LiveCall};
use super::canvas::{Canvas, Rect, client_size};
use super::clock;
use super::composer::{BOX_MENU, CHAT_ABOVE, CHAT_BELOW, Composer, is_size_key};
use super::conversation::{Conversation, Hit};
use super::editor::Editor;
use super::emoji::{self, EmojiPanel, Purpose};
use super::details;
use super::emoji_art::{self, Drawn};
use super::filters::Filter;
use super::find::Find;
use super::forward::{self, ForwardPage};
use super::gallery::GalleryPage;
use super::group::GroupPage;
use super::group_about::AboutPage;
use super::info::InfoPage;
use super::images::{Decoder, Images, Key, Pixels, Prepared};
use super::later::LaterPage;
use super::link_panel::LinkPanel;
use super::mention_list::MentionList;
use super::menu::Look;
use super::measure::{Report, private_memory};
use super::player::VideoPlayer;
use super::community::CommunityPage;
use super::event::EventPage;
use super::poll::PollPage;
use crate::store::labels::{Label, QuickReply};
use super::profile::ProfilePage;
use super::rail;
use super::settings::{self, Settings, SettingsPage};
use super::sidebar::{Open, Row, Sidebar};
use super::statuses::StatusPage;
use super::text::{Style, TextEngine, icon};
use super::toast::{Answer, Toasts};
use super::theme::{Theme, color};
use super::transfers::{Transfers, TransfersPage};
use super::tray::{Icon, Tray, WM_TRAY};
use super::video_editor::VideoEditor;
use super::voice::{Playback, Recorded};
use crate::audio::recorder::{Recorder, Recording};
use crate::link::{Reply, Backend, Call, Card, Command, Connect, Photo, State, Update, VideoLook};
use crate::accounts::Accounts;
use crate::store::chats::ChatChange;
use crate::store::details::Details;
use crate::store::news::News;
use crate::store::people::Person;
use crate::sticker;
use crate::store::folders::{Folder, Reminder};
use crate::store::groups::Group;
use crate::store::receipts::Info;
use crate::store::search::Wanted;
use crate::store::shelves::Shelf;
use crate::store::later::Later;
use crate::store::statuses::{Audience, Author};
use crate::store::stickers::Sticker;
use crate::store::sync::Unread;
use crate::store::worker::Worker;
use crate::store::{self, Chat, Cursor, Kind, Message, NewMessage, Status, Store, demo};
use crate::text::direction::normalize_for_search;
use crate::text::files;
use crate::text::links::first_web;
use crate::text::parts::map_address;

const FONT: f32 = 15.0;
const HEADER: f32 = 64.0;
const COMPOSER: f32 = 74.0;
/// Above the message box while replying, editing or adding a caption.
const BAR: f32 = 50.0;
const PAGE: u32 = 60;
const MATCHES: u32 = 200;
const DEMO_CHATS: usize = 200;
const DEMO_MESSAGES: usize = 100_000;

const WM_EVENTS: u32 = WM_APP + 1;
const WM_BOX_KEY: u32 = WM_APP + 2;
const WM_VIDEO: u32 = WM_APP + 3;
const SEARCH_TIMER: usize = 1;
const MEASURE_TIMER: usize = 2;
const RELOAD_TIMER: usize = 3;
const ANIMATION_TIMER: usize = 4;
const BUSY_TIMER: usize = 5;
const REST_TIMER: usize = 6;
const VIDEO_TIMER: usize = 7;
const MOVING_TIMER: usize = 8;
const LINK_TIMER: usize = 9;
const ALERT_TIMER: usize = 10;
const CALL_TIMER: usize = 11;
const PASSING_TIMER: usize = 12;
const TYPING_TIMER: usize = 13;
const CLIP_TIMER: usize = 14;
const WORDS_TIMER: usize = 15;
/// How long the mouse rests on a message before reactions are offered.
const REST: u32 = 260;
const STRIP: f32 = 30.0;

pub struct Options {
    /// Starts the connection; without it the app only shows what is stored.
    pub connect: Option<Connect>,
    /// Where recorded and received files are kept.
    pub folder: PathBuf,
    /// Record a generated tone instead of the microphone, for tests.
    pub tone: bool,
    pub demo: bool,
    pub measure: bool,
    /// Show an icon beside the clock, and stay there when closed.
    pub tray: bool,
    /// The accounts to choose from.
    pub accounts: Option<Accounts>,
    /// Where the window was before the account changed.
    pub place: Option<RECT>,
    pub started: Instant,
}

/// Why the window closed.
pub enum End {
    Quit,
    /// Open the window again with this list's open account.
    Change { accounts: Accounts, place: RECT },
}

enum Event {
    Chats(Vec<Chat>),
    Opened { chat_id: i64, messages: Vec<Message>, has_older: bool, has_newer: bool, at: Option<Cursor> },
    Older { chat_id: i64, messages: Vec<Message>, has_older: bool },
    Newer { chat_id: i64, messages: Vec<Message>, has_newer: bool },
    Matches { serial: u64, messages: Vec<Message>, people: Vec<Person> },
    Own(Person),
    Profile { person: Person, title: String, is_group: bool, own: bool },
    ProfileReceived { person: Person, picture: Option<String>, own: bool },
    OpenChat { chat_id: i64 },
    Members { chat_id: i64, people: Vec<Person> },
    Stickers(Vec<Sticker>),
    Calls(Vec<crate::store::calls::Call>),
    Call { news: Call, person: Person },
    Statuses(Vec<Author>),
    PeoplePicked(Vec<String>),
    Contacts(Vec<Person>),
    StatusReply { chat_id: i64, text: String, reply_to: i64 },
    PostPhoto(Box<Photo>),
    Scheduled(Vec<Later>),
    LaterChanged,
    /// The account's chats have been deleted from this computer.
    Wiped,
    /// The window was closed to the tray for the first time.
    FirstHidden,
    Settings(Settings),
    Shelf { chat_id: i64, shelf: Shelf, before: Option<Cursor>, messages: Vec<Message> },
    /// A shown sticker has no file yet.
    StickerWanted { message_id: i64 },
    CardReady { address: String, card: Card },
    Frames { file: String, frames: Vec<sticker::Frame>, in_tray: bool },
    FavoriteEmoji(Vec<String>),
    EmojiArt(Drawn),
    StoreLocally(Box<NewMessage>, Option<Reply>),
    Info { message_id: i64, info: Info, open: bool },
    OwnPicture(Option<Prepared>),
    Refreshed { chat_id: i64, messages: Vec<Message>, more: bool },
    Unread { chat_id: i64, messages: Vec<Unread> },
    Update(Update),
    Image { key: Key, pixels: Option<Pixels> },
    OldPicture { jid: String },
    Attached(Attachment),
    /// A GIF that does not move goes as a photo.
    StillGif(PathBuf),
    VideoPicture { path: PathBuf, picture: Option<crate::video::Frame> },
    VideoMade { path: PathBuf, made: Option<video_editing::Made> },
    ToListen { chat_id: i64, result: std::result::Result<Recording, String> },
    PeopleToShare { chat_id: i64, people: Vec<Person> },
    Share { chat_id: i64, people: Vec<Person> },
    Misspelt { text: String, ranges: Vec<(i32, i32)> },
    Located { chat_id: i64, latitude: f64, longitude: f64, metres: f64 },
    PhotoReady { chat_id: i64, photo: Photo, reply_to: Option<Reply> },
    RecorderReady(std::result::Result<Recorder, String>),
    Group { chat_id: i64, group: Group },
    /// Contacts who may be added to a group.
    NewMembers { chat_id: i64, people: Vec<Person> },
    Folders(Vec<Folder>),
    Backgrounds(HashMap<i64, String>),
    Extras(Box<labelling::Extras>),
    PeopleForCall { people: Vec<Person>, with: forward::CallWith },
    SaveFolder(String),
    TransferNamed { message_id: i64, name: String, jid: String, chat: String, kind: Kind },
    FileFound { file: PathBuf, select: bool },
    PhotoBeside(Option<Box<Message>>),
    PaneNewest { chat_id: i64, messages: Vec<Message>, more: bool },
    PaneOlder { chat_id: i64, messages: Vec<Message>, has_older: bool },
    Answered { chat_id: Option<i64>, answer: Answer },
    PeopleForGroup(Vec<Person>),
    GroupPicture { chat_id: i64, picture: Option<Prepared> },
    Requests { chat_id: i64, people: Vec<Person> },
    Details { chat_id: i64, details: Box<Details> },
    Reminded(Vec<Reminder>),
    EditorPhoto(Pixels),
    /// A photo was changed; nothing if that failed.
    Edited { before: Arc<Vec<u8>>, photo: Option<PhotoDraft> },
    /// Matches inside the open chat.
    Found { chat_id: i64, query: String, matches: Vec<Cursor> },
    GoTo { chat_id: i64, at: Option<Cursor> },
    Pins { chat_id: i64, pins: Vec<Message> },
    Recorded { chat_id: i64, reply_to: Option<Reply>, result: std::result::Result<Recording, String> },
    Played { message_id: i64, problem: Option<String> },
    Failed(String),
}

/// Sends events to the window from any thread.
#[derive(Clone)]
struct Notifier {
    events: Sender<Event>,
    window: isize,
}

impl Notifier {
    fn send(&self, event: Event) {
        if self.events.send(event).is_ok() {
            let hwnd = HWND(self.window as *mut _);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_EVENTS, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Sends the result, or shows why there is none.
    fn finish(&self, result: store::Result<Event>) {
        self.send(result.unwrap_or_else(|error| Event::Failed(error.to_string())));
    }
}

/// What the next paint has to cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dirty {
    /// Nothing changed: Windows wants the same picture again.
    Unknown,
    Messages,
    /// Only the strip at the bottom, while recording.
    Composer,
    /// Only the call, while there is video.
    Call,
    /// Only the emoji panel, over a chat that stays as it is.
    Panel,
    All,
}

struct App {
    hwnd: HWND,
    dirty: Cell<Dirty>,
    factory: ID2D1Factory,
    canvas: Option<Canvas>,
    engine: TextEngine,
    theme: Theme,
    dpi: f32,
    sidebar: Sidebar,
    conversation: Conversation,
    images: Images,
    decoder: Decoder,
    composer: Composer,
    search: Composer,
    /// For changing your name or about text on your profile.
    field: Composer,
    own: Option<Person>,
    profile: Option<ProfilePage>,
    forward: Option<ForwardPage>,
    info: Option<InfoPage>,
    gallery: Option<GalleryPage>,
    settings: Settings,
    settings_page: Option<SettingsPage>,
    statuses: Vec<Author>,
    statuses_page: Option<StatusPage>,
    /// The photo or video of a status being made.
    new_status: Option<Attachment>,
    /// Its words, while people are being chosen.
    status_text: String,
    /// Who will see it, and whether that was chosen here.
    audience: Option<(Audience, Vec<String>)>,
    audience_picked: bool,
    later: Option<LaterPage>,
    calls_page: Option<CallsPage>,
    /// The call going on, and whether its page is open.
    call: Option<LiveCall>,
    call_page: bool,
    tray: Option<Tray>,
    _icon: Option<Icon>,
    /// Windows sends this when the taskbar starts again.
    taskbar_created: u32,
    /// Sent by the setup program.
    quit_asked: u32,
    /// Messages waiting to be told about together.
    news: Vec<News>,
    /// The chat the last notice was about.
    alert_chat: Option<i64>,
    /// The message a reminder was about.
    alert_at: Option<Cursor>,
    folders: Vec<Folder>,
    /// The folder whose name is being written.
    naming: Option<folders::Naming>,
    /// While logging out: whether to delete the chats afterwards.
    leaving: Option<bool>,
    /// The list to go on with once this window has closed.
    next: Option<(Accounts, RECT)>,
    chats: Vec<Chat>,
    query: String,
    query_serial: u64,
    notice: Option<String>,
    events: Receiver<Event>,
    notifier: Notifier,
    /// Dropped before the worker, which it still uses while stopping.
    backend: Option<Box<dyn Backend>>,
    worker: Arc<Worker>,
    state: Option<State>,
    link_panel: Option<LinkPanel>,
    history: Option<u32>,
    active: bool,
    recorded: Recorded,
    event: Option<EventPage>,
    community: Option<CommunityPage>,
    labels: Vec<Label>,
    replies: Vec<QuickReply>,
    /// The colours chats have of their own.
    looks: HashMap<i64, u32>,
    transfers: Transfers,
    transfers_page: Option<TransfersPage>,
    /// Where downloads go; empty for the usual place.
    save_folder: String,
    /// Other chats that are open, beside this one or alone.
    panes: Vec<panes::Pane>,
    /// Notices of Windows; without them those of the icon are used.
    toasts: Option<Toasts>,
    /// How the photo on the screen is looked at.
    view: viewing::Looking,
    /// One the arrows went to, on its way here.
    photo_wanted: Option<i64>,
    /// Where the sound being played comes from.
    source: Option<viewing::Source>,
    /// A video in a window of its own.
    floating: Option<VideoPlayer>,
    /// What a search is narrowed to, and by how many days.
    wanted: Wanted,
    wanted_days: i64,
    narrowing: bool,
    /// A folder being moved, and where it was taken hold of.
    held_folder: Option<(i64, f32)>,
    /// The edge of a column being moved.
    edge: Option<looks::Edge>,
    /// Pictures behind the messages, by chat; 0 for all.
    backgrounds: HashMap<i64, String>,
    /// Whether the end of the recording is being moved, or its start.
    trimming: Option<bool>,
    video_editor: Option<VideoEditor>,
    /// A picture of the video being changed is being read, of this moment.
    looking: bool,
    looked_at: f64,
    /// Waiting for a picture of the screen: the clipboard before, and how
    /// often it will still be looked at.
    clip: Option<(u32, u32)>,
    /// Where the words in the box look wrong.
    misspelt: Vec<(i32, i32)>,
    playback: Option<Playback>,
    /// A voice note to play once its file has arrived.
    play_next: Option<i64>,
    has_text: bool,
    emoji: Option<EmojiPanel>,
    draft: Draft,
    attachment: Option<Attachment>,
    /// Sent after that one, in this order.
    more: Vec<Attachment>,
    /// Send photos larger this time.
    hd: bool,
    /// What was written and not sent, with the people named in it.
    group: Option<GroupPage>,
    /// Over the group's page.
    about: Option<AboutPage>,
    editor: Option<Editor>,
    /// Photos being changed now, and whether to send once they are done.
    changing: usize,
    send_changed: bool,
    /// A poll being written.
    poll: Option<PollPage>,
    /// What a voice note answers whose chat was left while recording.
    voice_reply: Option<Reply>,
    /// Looking inside the open chat.
    find: Option<Find>,
    /// Messages at the top of the open chat, and which of them is shown.
    pins: Vec<Message>,
    pin_at: usize,
    /// The mouse went down on words and has not come up.
    marking: bool,
    /// Of voice notes, in percent.
    speed: u32,
    filter: Filter,
    rail_scroll: f32,
    /// Whether the message box holds no more than that.
    one_line: bool,
    /// About the chat with this id.
    details: Option<(i64, Box<Details>)>,
    details_scroll: f32,
    /// Whether someone is online, and when they last were.
    presence: HashMap<String, (bool, i64)>,
    /// Who writes in which chat.
    writers: HashMap<String, present::Writer>,
    told: Option<present::Told>,
    /// The file of a message being seen its one time.
    once: Option<PathBuf>,
    drafts: HashMap<i64, (String, Vec<(String, String)>)>,
    /// Files being downloaded, and what each is wanted for.
    waiting_files: Vec<(i64, Next)>,
    /// The photo filling the window.
    viewer: Option<String>,
    modal: Option<Modal>,
    /// The video being watched.
    video: Option<VideoPlayer>,
    tracking_mouse: bool,
    /// The photo last clicked, in case a second click follows.
    photo_pressed: Option<i64>,
    /// Files fetched without a click, each asked for once.
    fetched: HashSet<i64>,
    /// The first link in the message box, and the card made for it.
    linked: Option<String>,
    card: Option<Card>,
    /// A link whose card was closed; it is not offered again.
    card_closed: Option<String>,
    motion: Motion,
    /// Emoji you react with, the most used first.
    often: Vec<String>,
    /// The open group's members, and the list shown while typing "@".
    members: Vec<Person>,
    mention_list: Option<MentionList>,
    /// Names picked from the list, with their addresses.
    picked: Vec<(String, String)>,
    reload_pending: bool,
    options: Options,
    switch_started: Option<Instant>,
    report: Report,
    measure_step: usize,
}

#[derive(Clone, Copy)]
struct Areas {
    rail: Rect,
    search: Rect,
    filters: Rect,
    list: Rect,
    header: Rect,
    messages: Rect,
    composer: Rect,
    /// Beside the chat; without width while it is not shown.
    details: Rect,
    /// Over the messages, for a sound from another chat.
    player: Rect,
}

pub fn run(store: Store, mut options: Options) -> Result<End> {
    unsafe {
        // Refused harmlessly when a second account's window opens.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // The file chooser needs this thread set up for it.
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("RustyWhatsMain"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("RustyWhats"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            400,
            300,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd);
        let (sender, events) = channel();
        let worker = Arc::new(Worker::start(store).map_err(windows::core::Error::from)?);
        let notifier = Notifier { events: sender, window: hwnd.0 as isize };
        let backend = match options.connect.take() {
            Some(connect) => {
                let notifier = notifier.clone();
                let notify = Arc::new(move |update| notifier.send(Event::Update(update)));
                Some(connect(worker.clone(), notify).map_err(windows::core::Error::from)?)
            }
            None => None,
        };
        let side = |metric| GetSystemMetricsForDpi(metric, dpi) as u32;
        let icon = Icon::mark(side(SM_CXICON), false);
        if let Some(icon) = &icon {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0.0 as isize)));
        }
        let options_tray = options.tray;
        let tray = if options.tray { Tray::new(hwnd, side(SM_CXSMICON)) } else { None };
        let toasts = if options_tray { Toasts::new() } else { None };
        let mut app = App {
            hwnd,
            dirty: Cell::new(Dirty::All),
            factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            canvas: None,
            engine: TextEngine::new(FONT)?,
            theme: Theme::from_system(),
            dpi: dpi as f32,
            sidebar: Sidebar::default(),
            conversation: Conversation::default(),
            images: Images::default(),
            decoder: Decoder::start().map_err(windows::core::Error::from)?,
            composer: Composer::new(hwnd, FONT, dpi, Some(WM_BOX_KEY))?,
            search: Composer::new(hwnd, FONT, dpi, Some(WM_BOX_KEY))?,
            field: Composer::new(hwnd, FONT, dpi, Some(WM_BOX_KEY))?,
            own: None,
            profile: None,
            forward: None,
            info: None,
            gallery: None,
            settings: Settings::default(),
            settings_page: None,
            statuses: Vec::new(),
            statuses_page: None,
            new_status: None,
            status_text: String::new(),
            audience: None,
            audience_picked: false,
            later: None,
            calls_page: None,
            call: None,
            call_page: false,
            tray,
            _icon: icon,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            quit_asked: RegisterWindowMessageW(w!("RustyWhatsQuit")),
            news: Vec::new(),
            alert_chat: None,
            alert_at: None,
            folders: Vec::new(),
            naming: None,
            leaving: None,
            next: None,
            chats: Vec::new(),
            query: String::new(),
            query_serial: 0,
            notice: Some("Opening your chats…".into()),
            events,
            notifier,
            backend,
            worker,
            state: None,
            link_panel: None,
            history: None,
            active: false,
            recorded: Recorded::Idle,
            event: None,
            community: None,
            labels: Vec::new(),
            replies: Vec::new(),
            looks: HashMap::new(),
            transfers: Transfers::default(),
            transfers_page: None,
            save_folder: String::new(),
            panes: Vec::new(),
            toasts,
            view: Default::default(),
            photo_wanted: None,
            source: None,
            floating: None,
            wanted: Wanted::default(),
            wanted_days: 0,
            narrowing: false,
            held_folder: None,
            edge: None,
            backgrounds: HashMap::new(),
            trimming: None,
            video_editor: None,
            looking: false,
            looked_at: 0.0,
            clip: None,
            misspelt: Vec::new(),
            playback: None,
            play_next: None,
            has_text: false,
            emoji: None,
            draft: Draft::New,
            attachment: None,
            more: Vec::new(),
            hd: false,
            group: None,
            about: None,
            editor: None,
            changing: 0,
            send_changed: false,
            poll: None,
            voice_reply: None,
            find: None,
            pins: Vec::new(),
            pin_at: 0,
            marking: false,
            speed: 100,
            filter: Filter::All,
            rail_scroll: 0.0,
            one_line: true,
            details: None,
            details_scroll: 0.0,
            presence: HashMap::new(),
            writers: HashMap::new(),
            told: None,
            once: None,
            drafts: HashMap::new(),
            waiting_files: Vec::new(),
            viewer: None,
            modal: None,
            video: None,
            tracking_mouse: false,
            photo_pressed: None,
            fetched: HashSet::new(),
            linked: None,
            card: None,
            card_closed: None,
            motion: Motion::default(),
            often: Vec::new(),
            members: Vec::new(),
            mention_list: None,
            picked: Vec::new(),
            reload_pending: false,
            options,
            switch_started: None,
            report: Report::default(),
            measure_step: 0,
        };
        app.apply_theme();
        DragAcceptFiles(hwnd, true);
        app.conversation.quick = emoji::quick(Vec::new());
        app.load_first_chats();
        app.load_favorite_emoji();
        app.clear_leftovers();
        app.clear_passed();
        app.load_emoji_art();
        let app = Box::into_raw(Box::new(RefCell::new(app)));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        let scale = |value: i32| value * dpi as i32 / 96;
        let place = (*app).borrow().options.place;
        match place {
            Some(RECT { left, top, right, bottom }) => {
                SetWindowPos(hwnd, None, left, top, right - left, bottom - top, SWP_NOZORDER)?;
            }
            None => SetWindowPos(hwnd, None, 0, 0, scale(1200), scale(760), SWP_NOMOVE | SWP_NOZORDER)?,
        }
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let mut app = Box::from_raw(app).into_inner();
        calling::ring(false);
        let next = app.next.take();
        // Dropping the app lets the database finish its queued work.
        drop(app);
        Ok(match next {
            Some((accounts, place)) => End::Change { accounts, place },
            None => End::Quit,
        })
    }
}

/// Brings the copy that is already open to the front.
pub fn show_running_copy() {
    unsafe {
        // One from before the change of name may still be running.
        let running = FindWindowW(w!("RustyWhatsMain"), None).or_else(|_| FindWindowW(w!("MirsalMain"), None));
        if let Ok(hwnd) = running {
            // It may be hidden beside the clock, so it is asked as if its icon
            // had been clicked, and allowed to come to the front.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = PostMessageW(Some(hwnd), WM_TRAY, WPARAM(0), LPARAM(WM_USER as isize));
        }
    }
}

impl App {
    fn load_first_chats(&self) {
        let (notifier, demo) = (self.notifier.clone(), self.options.demo);
        self.worker.run(move |store| {
            let load = |store: &mut Store| {
                if demo && store.chats()?.is_empty() {
                    demo::fill(store, DEMO_CHATS, DEMO_MESSAGES, clock::now())?;
                }
                store.chats()
            };
            notifier.finish(load(store).map(Event::Chats));
            send_own(store, &notifier);
            notifier.finish(store.folders().map(Event::Folders));
            notifier.finish(Settings::load(store).map(Event::Settings));
            notifier.finish(store.backgrounds().map(Event::Backgrounds));
            notifier.finish(labelling::read(store));
            notifier.finish(store.setting(crate::link::SAVE_FOLDER).map(|folder| Event::SaveFolder(folder.unwrap_or_default())));
            notifier.finish(store.statuses(clock::now()).map(Event::Statuses));
        });
    }

    fn areas(&self) -> Areas {
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let (width, height) = (client.right as f32 * 96.0 / self.dpi, client.bottom as f32 * 96.0 / self.dpi);
        let left = rail::WIDTH;
        let usual = ((width - left) * 0.32).clamp(230.0, 340.0).floor();
        // However wide it was made, the chat keeps some room.
        let side = self.settings.side.unwrap_or(usual).min((width - left - 320.0).max(looks::SIDE.0));
        let main = (width - left - side).max(1.0);
        let is_open = self.conversation.chat_id.is_some() && self.link_panel.is_none() && self.viewer.is_none() && !self.has_page();
        let beside = is_open && self.settings.is_on(settings::Switch::Details) && main >= beside::ROOM;
        let beside = match beside {
            _ if is_open && self.has_side_pane() && main >= panes::ROOM => (main / 2.0).floor(),
            true => self.settings.beside.unwrap_or(details::WIDTH).min(main - 380.0),
            false => 0.0,
        };
        let main = main - beside;
        let right = left + side;
        let composer = if self.has_bar() { COMPOSER + BAR } else { COMPOSER };
        // A line to say what is being written over the list.
        let filters = if self.naming.is_some() { 30.0 } else if self.narrows() { searching::ROW } else { 0.0 };
        let list = HEADER + filters;
        let pins = if self.pins.is_empty() { 0.0 } else { finding::PINNED };
        let player = if self.plays_elsewhere() { viewing::STRIP } else { 0.0 };
        let pinned = pins + player;
        Areas {
            rail: Rect { x: 0.0, y: 0.0, width: left, height },
            search: Rect { x: left, y: 0.0, width: side, height: HEADER },
            filters: Rect { x: left, y: HEADER, width: side, height: filters },
            list: Rect { x: left, y: list, width: side, height: (height - list).max(0.0) },
            header: Rect { x: right, y: 0.0, width: main, height: HEADER },
            messages: Rect { x: right, y: HEADER + pinned, width: main, height: (height - HEADER - pinned - composer).max(0.0) },
            composer: Rect { x: right, y: height - composer, width: main, height: composer },
            player: Rect { x: right, y: HEADER + pins, width: main, height: player },
            details: Rect { x: right + main, y: 0.0, width: beside, height },
        }
    }

    fn redraw(&self) {
        self.dirty.set(Dirty::All);
        self.request_paint();
    }

    /// Scrolling a chat leaves the rest of the window as it was.
    fn redraw_messages(&self) {
        self.redraw_part(Dirty::Messages);
    }

    fn redraw_part(&self, part: Dirty) {
        let waiting = self.dirty.get();
        let fits = waiting == Dirty::Unknown || waiting == part;
        self.dirty.set(if fits { part } else { Dirty::All });
        self.request_paint();
    }

    fn request_paint(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn apply_theme(&mut self) {
        let dark = windows::core::BOOL::from(self.theme.dark);
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                size_of_val(&dark) as u32,
            );
        }
        self.composer.set_colors(self.theme.ink, self.theme.panel);
        self.composer.set_cue("Write a message…", self.theme.muted);
        self.search.set_cue("Search", self.theme.muted);
        self.color_panes();
        self.search.set_colors(self.theme.ink, self.theme.field);
        self.field.set_colors(self.theme.ink, self.theme.page);
    }

    /// Whether a page covers the chat.
    fn has_page(&self) -> bool {
        self.profile.is_some()
            || self.forward.is_some()
            || self.info.is_some()
            || self.video.is_some()
            || self.gallery.is_some()
            || self.settings_page.is_some()
            || self.transfers_page.is_some()
            || self.statuses_page.is_some()
            || self.later.is_some()
            || self.calls_page.is_some()
            || self.group.is_some()
            || self.editor.is_some()
            || self.video_editor.is_some()
            || self.poll.is_some()
            || self.event.is_some()
            || self.community.is_some()
            || self.call_page
    }

    fn is_finding(&self) -> bool {
        self.find.is_some() && !self.has_page() && self.viewer.is_none() && self.link_panel.is_none()
    }

    fn place_boxes(&self) {
        let areas = self.areas();
        let place = |hwnd: HWND, area: Rect, show: bool| unsafe {
            let scale = |value: f32| (value * self.dpi / 96.0).round() as i32;
            let _ = MoveWindow(hwnd, scale(area.x), scale(area.y), scale(area.width), scale(area.height), true);
            let _ = ShowWindow(hwnd, if show { SW_SHOWNA } else { SW_HIDE });
        };
        let search = inset(search_box(areas.search), 10.0, 7.0);
        place(self.search.hwnd, Rect { x: search.x + 24.0, width: search.width - 54.0, ..search }, self.naming.is_none());
        let writing = self.conversation.chat_id.is_some()
            && self.link_panel.is_none()
            && self.viewer.is_none()
            && !self.has_page()
            && self.recorded.is_idle();
        // One line stands in the middle, beside the buttons; more fill the box.
        let line = self.settings.words * 1.4 + 4.0;
        let margin = if self.one_line { ((COMPOSER - 18.0 - line) / 2.0).clamp(2.0, 16.0) } else { 7.0 };
        place(self.composer.hwnd, inset(composer_box(areas.composer), 6.0, margin), writing);
        if let Some(video) = &self.video {
            video.place(main_area(areas), self.dpi / 96.0);
        }
        let page = self.profile.as_ref().filter(|_| self.viewer.is_none() && self.gallery.is_none());
        let edited = page.and_then(|page| Some(page.field_area(main_area(areas), page.editing?)));
        let field = match &self.forward {
            Some(_) => Some(ForwardPage::field_area(main_area(areas))),
            None if self.call_page || self.viewer.is_some() || self.info.is_some() || self.video.is_some() => None,
            None => match &self.statuses_page {
                _ if self.naming.is_some() => Some(Rect { x: search.x + 24.0, width: search.width - 24.0, ..search }),
                _ if self.is_finding() => Some(Find::field_area(areas.header)),
                _ if let Some(editor) = &self.editor => editor.field_area(main_area(areas)),
                _ if let Some(page) = &self.poll => Some(page.field_area(main_area(areas))),
                _ if let Some(page) = &self.event => Some(page.field_area(main_area(areas))),
                _ if let Some(page) = &self.about => page.field_area(main_area(areas)),
                _ if self.group.as_ref().is_some_and(|page| page.naming) => Some(GroupPage::field_area(main_area(areas))),
                Some(page) => page.field_area(&self.statuses, main_area(areas)),
                None => edited,
            },
        };
        place(self.field.hwnd, field.unwrap_or_default(), field.is_some());
        self.place_panes();
        // The box takes the colour of what is behind it.
        let (ink, ground) = match (&self.forward, &self.statuses_page) {
            _ if self.naming.is_some() || self.is_finding() || self.editor.is_some() || self.poll.is_some() || self.event.is_some() || self.group.is_some() => (self.theme.ink, self.theme.field),
            (Some(_), _) => (self.theme.ink, self.theme.field),
            (None, Some(page)) => page.field_colors(&self.theme),
            (None, None) => (self.theme.ink, self.theme.panel),
        };
        self.field.set_colors(ink, ground);
    }

    /// Brings the picture up to date and copies it to the window.
    fn paint(&mut self, context: HDC) -> Result<()> {
        let areas = self.areas();
        let (width, height) = client_size(self.hwnd)?;
        if !self.canvas.as_ref().is_some_and(|canvas| (canvas.width, canvas.height) == (width, height)) {
            self.canvas = Some(Canvas::new(&self.factory, width, height, self.dpi)?);
            self.dirty.set(Dirty::All);
        }
        if let (Dirty::Unknown, Some(canvas)) = (self.dirty.get(), &self.canvas) {
            // Windows only wants the picture again; nothing in it changed.
            return canvas.copy_to(context);
        }
        let mut shown = Ok(());
        let Some(canvas) = self.canvas.take() else { return Ok(()) };
        let begun = Instant::now();
        unsafe { canvas.target.BeginDraw() };
        let drawn = match self.dirty.replace(Dirty::Unknown) {
            Dirty::Messages => self.paint_messages(&canvas, areas),
            Dirty::Composer => self.paint_composer(&canvas, areas),
            Dirty::Call => self.paint_call(&canvas, areas),
            Dirty::Panel if self.emoji.is_some() && !self.has_page() => self.paint_panel(&canvas, areas),
            Dirty::Panel => self.paint_messages(&canvas, areas),
            Dirty::All | Dirty::Unknown => {
                unsafe { canvas.target.Clear(Some(&color(self.theme.page))) };
                self.paint_all(&canvas, areas)
            }
        };
        let issued = begun.elapsed();
        let ended = unsafe { canvas.target.EndDraw(None, None) };
        self.report.steps.push((begun.elapsed(), issued, self.conversation.take_layout_time()));
        // If the surface was lost it stays dropped and is rebuilt next time.
        match ended {
            Ok(()) => {
                shown = canvas.copy_to(context);
                self.canvas = Some(canvas);
            }
            Err(error) => {
                eprintln!("drawing failed: {error}");
                self.redraw();
            }
        }
        if !self.conversation.loading && let Some(started) = self.switch_started.take() {
            self.report.switches.push(started.elapsed());
        }
        self.load_more();
        self.fill_gallery();
        self.load_images();
        self.fetch_visible();
        self.keep_moving();
        drawn.and(shown)
    }

    fn paint_all(&mut self, canvas: &Canvas, areas: Areas) -> Result<()> {
        let theme = self.theme;
        let side = Rect { height: areas.list.bottom(), ..areas.search };
        canvas.fill(side, theme.panel)?;
        self.rail_scroll = self.shown_rail().limit(self.rail_scroll, areas.rail);
        self.shown_rail().paint(canvas, &self.engine, &theme, areas.rail)?;
        canvas.fill_rounded(search_box(areas.search), 12.0, theme.field)?;
        let muted = canvas.brush(theme.muted)?;
        let glass = self.engine.label(icon::SEARCH, Style::Icon, 30.0)?;
        let search = search_box(areas.search);
        glass.draw(&canvas.target, search.x + 11.0, search.y + 10.0, &muted);
        if let Some(naming) = &self.naming {
            let hint = self.engine.label(naming.hint(), Style::Small, areas.filters.width - 28.0)?;
            hint.draw(&canvas.target, areas.filters.x + 16.0, areas.filters.y + 8.0, &canvas.brush(theme.accent)?);
        } else if self.narrows() {
            self.paint_narrowing(canvas, areas.filters)?;
        }
        if self.naming.is_none() {
            let button = narrow_button(areas.search);
            let tone = if self.narrows() { canvas.brush(theme.accent)? } else { muted.clone() };
            self.engine.label(icon::NARROW, Style::Icon, 30.0)?.draw(&canvas.target, button.x + 9.0, button.y + 10.0, &tone);
        }
        self.sidebar.paint(canvas, &self.engine, &self.images, &theme, areas.list, self.conversation.chat_id)?;
        if self.query.is_empty() && self.sidebar.is_empty() && self.report.ready.is_some() {
            let label = self.engine.label(self.filter.when_empty(), Style::Small, areas.list.width - 30.0)?;
            let x = areas.list.x + (areas.list.width - label.width) / 2.0;
            label.draw(&canvas.target, x, areas.list.y + 40.0, &muted);
        }
        canvas.fill(Rect { x: side.x + side.width - 1.0, width: 1.0, ..side }, theme.line)?;

        if let Some(status) = self.status_text() {
            let strip = Rect { y: areas.list.bottom() - STRIP, height: STRIP, ..areas.list };
            canvas.fill(strip, theme.selected)?;
            self.engine
                .label(&status, Style::Small, strip.width - 28.0)?
                .draw(&canvas.target, strip.x + 14.0, strip.y + 7.0, &canvas.brush(theme.ink)?);
        }
        if let Some(page) = &self.transfers_page {
            let main = main_area(areas);
            page.paint(&self.transfers, &self.save_folder_shown(), !self.save_folder.is_empty(), canvas, &self.engine, &theme, main)?;
            return self.paint_notice(canvas, main);
        }
        if let Some(page) = &self.settings_page {
            let shown = self.shown_settings();
            return page.paint(&shown, canvas, &self.engine, &self.images, &theme, main_area(areas));
        }
        if self.statuses_page.is_some() && self.info.is_none() && self.forward.is_none() && self.video.is_none() {
            let (page, shown) = (self.statuses_page.as_ref(), self.shown_statuses());
            let main = main_area(areas);
            if let Some(page) = page {
                page.paint(&shown, canvas, &self.engine, &self.images, &theme, main)?;
            }
            return self.paint_notice(canvas, main);
        }
        if let Some(page) = &self.calls_page {
            page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.later {
            page.paint(canvas, &self.engine, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(panel) = &self.link_panel {
            return panel.paint(canvas, &self.engine, &theme, main_area(areas));
        }

        if self.call.is_some() && self.call_page {
            return self.paint_call(canvas, areas);
        }
        if let Some(file) = self.viewer.clone() {
            return self.paint_viewer(canvas, main_area(areas), &file);
        }
        if let Some(video) = &self.video {
            return video.paint(canvas, &self.engine, &theme, main_area(areas));
        }
        if let Some(page) = &self.forward {
            return page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas), &self.chats);
        }
        if let Some(page) = &self.info {
            return page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas));
        }
        if let Some(page) = &self.gallery {
            return page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas));
        }
        if let Some(editor) = &self.editor {
            return editor.paint(canvas, &self.engine, &theme, main_area(areas));
        }
        if let Some(editor) = &self.video_editor {
            editor.paint(canvas, &self.engine, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.about {
            page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.group {
            page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.event {
            page.paint(canvas, &self.engine, &theme, main_area(areas), clock::now())?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.community {
            page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.poll {
            page.paint(canvas, &self.engine, &theme, main_area(areas))?;
            return self.paint_notice(canvas, main_area(areas));
        }
        if let Some(page) = &self.profile {
            return page.paint(canvas, &self.engine, &self.images, &theme, main_area(areas));
        }
        let title = match self.conversation.chat_id {
            Some(id) => self.chats.iter().find(|chat| chat.id == id).cloned(),
            None => None,
        };
        let Some(open) = title else {
            let text = self.notice.as_deref().unwrap_or("Choose a chat to start reading");
            let label = self.engine.label(text, Style::Body, areas.messages.width - 40.0)?;
            let x = areas.messages.x + (areas.messages.width - label.width) / 2.0;
            label.draw(&canvas.target, x, areas.messages.y + areas.messages.height / 2.0, &muted);
            return Ok(());
        };
        canvas.fill(areas.header, theme.panel)?;
        canvas.fill(Rect { y: HEADER - 1.0, height: 1.0, ..areas.header }, theme.line)?;
        self.paint_pinned(canvas, areas)?;
        if self.has_side_pane() {
            self.paint_side_pane(canvas, areas.details)?;
        } else {
            self.paint_details(canvas, areas)?;
        }
        self.paint_player(canvas, areas.player)?;
        if self.is_choosing() {
            self.paint_choosing(canvas, areas.header)?;
            self.paint_composer(canvas, areas)?;
            return self.paint_messages(canvas, areas);
        }
        if let Some(find) = &self.find {
            find.paint(canvas, &self.engine, &theme, areas.header)?;
            self.paint_composer(canvas, areas)?;
            return self.paint_messages(canvas, areas);
        }
        let glass = find_button(areas.header, self.backend.is_none());
        self.engine.label(icon::SEARCH, Style::Icon, 30.0)?.draw(&canvas.target, glass.x + 11.0, glass.y + 12.0, &muted);
        for (button, symbol) in [(column_button(areas.header), icon::COLUMN), (more_button(areas.header), icon::MORE)] {
            let is_on = symbol == icon::COLUMN && areas.details.width > 0.0;
            let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
            let tone = if is_on { canvas.brush(theme.accent)? } else { muted.clone() };
            symbol.draw(&canvas.target, button.x + (button.width - symbol.width) / 2.0, button.y + 12.0, &tone);
        }
        if self.backend.is_some() {
            for (video, symbol) in [(false, icon::PHONE), (true, icon::VIDEO)] {
                let button = call_button(areas.header, video);
                let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
                symbol.draw(&canvas.target, button.x + (button.width - symbol.width) / 2.0, button.y + 12.0, &muted);
            }
        }
        let (below, is_live) = self.header_line(&open);
        let (x, room) = (areas.header.x + 18.0, (areas.header.width - 256.0).max(40.0));
        let name = self.engine.label(&open.name, Style::Strong, room)?;
        name.draw(&canvas.target, x, if below.is_empty() { 21.0 } else { 12.0 }, &canvas.brush(theme.ink)?);
        if !below.is_empty() {
            let tone = if is_live { canvas.brush(theme.accent)? } else { muted.clone() };
            self.engine.label(&below, Style::Small, room)?.draw(&canvas.target, x, 34.0, &tone);
        }
        self.paint_composer(canvas, areas)?;
        self.paint_messages(canvas, areas)
    }

    fn paint_call(&self, canvas: &Canvas, areas: Areas) -> Result<()> {
        let Some(call) = self.call.as_ref().filter(|_| self.call_page) else { return Ok(()) };
        let main = main_area(areas);
        canvas.fill(main, self.theme.page)?;
        calls::paint_call(call, canvas, &self.engine, &self.images, &self.theme, main)?;
        self.paint_notice(canvas, main)
    }

    fn paint_composer(&mut self, canvas: &Canvas, areas: Areas) -> Result<()> {
        let theme = self.theme;
        if self.conversation.chat_id.is_none() || self.link_panel.is_some() || self.viewer.is_some() || self.has_page() {
            return Ok(());
        }
        canvas.fill(areas.composer, theme.panel)?;
        canvas.fill(Rect { height: 1.0, ..areas.composer }, theme.line)?;
        let place = composer_box(areas.composer);
        self.recorded.paint(canvas, &self.engine, &theme, place, self.review())?;
        if self.recorded.is_idle() {
            let muted = canvas.brush(theme.muted)?;
            let ready = [
                (emoji_button(areas.composer), icon::EMOJI),
                (photo_button(areas.composer), icon::ATTACH),
                (later_button(areas.composer), icon::CLOCK),
            ];
            for (button, symbol) in ready {
                let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
                let x = button.x + (button.width - symbol.width) / 2.0;
                symbol.draw(&canvas.target, x, button.y + 9.0, &muted);
            }
            self.paint_bar(canvas, areas.composer)?;
        }
        let symbol = match &self.recorded {
            Recorded::Idle if !self.has_text && self.attachment.is_none() => icon::MICROPHONE,
            Recorded::Idle | Recorded::Active { .. } | Recorded::Ready { .. } => icon::SEND,
            Recorded::Starting { .. } | Recorded::Saving => return Ok(()),
        };
        let button = composer_button(areas.composer);
        let tone = if symbol == icon::SEND { theme.accent } else { theme.muted };
        let symbol = self.engine.label(symbol, Style::Icon, 30.0)?;
        let x = button.x + (button.width - symbol.width) / 2.0;
        symbol.draw(&canvas.target, x, button.y + 13.0, &canvas.brush(tone)?);
        Ok(())
    }

    /// What is being answered, edited or attached.
    fn paint_bar(&self, canvas: &Canvas, area: Rect) -> Result<()> {
        if !self.has_bar() {
            return Ok(());
        }
        let theme = &self.theme;
        let place = Rect { x: area.x + 16.0, y: area.y + 4.0, width: area.width - 32.0, height: BAR - 6.0 };
        canvas.fill_rounded(place, 10.0, theme.panel)?;
        canvas.fill_rounded(Rect { width: 3.0, ..place }, 1.5, theme.accent)?;
        let mut x = place.x + 14.0;
        let is_card = matches!((&self.attachment, &self.draft), (None, Draft::New));
        let has_picture = match &self.attachment {
            Some(Attachment::File { .. }) => false,
            Some(_) => true,
            None => is_card && self.card.as_ref().is_some_and(|card| card.picture.is_some()),
        };
        if has_picture {
            let picture = Rect { x, y: place.y + 4.0, width: 36.0, height: 36.0 };
            match self.images.get(&ATTACHED) {
                Some(pixels) => canvas.picture(picture, 5.0, pixels)?,
                None => canvas.fill_rounded(picture, 5.0, theme.selected)?,
            }
            x += 48.0;
        }
        let (size, shown, many);
        let (title, detail) = match (&self.draft, &self.attachment) {
            (_, Some(Attachment::File { name, size: bytes, .. })) => {
                size = format!("{}  ·  Add a caption if you like, then send", files::size_text(*bytes));
                shown = files::shown_name(name);
                (shown.as_str(), size.as_str())
            }
            (_, Some(Attachment::Sticker { .. })) => ("New sticker", "Press send, or close to throw it away"),
            (Draft::Reply { name, text, .. }, _) => (name.as_str(), text.as_str()),
            (Draft::Edit { .. }, _) => ("Editing your message", "Press Enter to save, or Esc to stop"),
            (Draft::New, Some(Attachment::Video(video))) if video.look == VideoLook::Gif => ("GIF", "Add a caption if you like, then send"),
            (Draft::New, Some(Attachment::Video(video))) if video.look == VideoLook::Round => ("Round video", "Press send, or Edit to change it"),
            (Draft::New, Some(Attachment::Video(_))) => ("Video", "Add a caption if you like, then send"),
            (Draft::New, None) => match &self.card {
                Some(card) => (card.title.as_str(), card.detail.as_str()),
                None => return Ok(()),
            },
            (Draft::New, _) => ("Photo", "Add a caption if you like, then send"),
        };
        let detail = if self.more.is_empty() {
            detail
        } else {
            many = format!("And {} more. What you write goes with the first", self.more.len());
            many.as_str()
        };
        let mut room = place.x + place.width - 50.0 - x;
        if !self.changeable().is_empty() {
            let hd = bar_hd(area);
            if self.has_photo() {
                canvas.fill_rounded(hd, 9.0, if self.hd { theme.accent } else { theme.selected })?;
                let label = self.engine.label("HD", Style::Small, hd.width)?;
                let tone = canvas.brush(if self.hd { theme.on_accent } else { theme.ink })?;
                label.draw(&canvas.target, hd.x + (hd.width - label.width) / 2.0, hd.y + 5.0, &tone);
            }
            let edit = bar_edit(area);
            canvas.fill_rounded(edit, 9.0, theme.selected)?;
            let label = self.engine.label("Edit", Style::Small, edit.width)?;
            label.draw(&canvas.target, edit.x + (edit.width - label.width) / 2.0, edit.y + 5.0, &canvas.brush(theme.ink)?);
            room -= hd.width + edit.width + 16.0;
        }
        let title = self.engine.label(title, Style::Small, room)?;
        title.draw(&canvas.target, x, place.y + 5.0, &canvas.brush(theme.accent)?);
        let detail = self.engine.label(detail, Style::Small, room)?;
        detail.draw(&canvas.target, x, place.y + 23.0, &canvas.brush(theme.ink)?);
        let close = bar_close(area);
        let symbol = self.engine.label(icon::CLOSE, Style::Icon, 30.0)?;
        symbol.draw(&canvas.target, close.x + 10.0, close.y + 13.0, &canvas.brush(theme.muted)?);
        Ok(())
    }

    fn paint_messages(&mut self, canvas: &Canvas, areas: Areas) -> Result<()> {
        if self.link_panel.is_some() || self.viewer.is_some() || self.has_page() {
            return Ok(());
        }
        let theme = self.theme_of(self.conversation.chat_id);
        self.paint_background(canvas, areas.messages)?;
        let playing = self.playback.as_ref().map(Playback::view);
        self.conversation.paint(canvas, &self.engine, &self.images, &theme, areas.messages, playing)?;
        if !self.conversation.at_end() && !self.conversation.loading {
            let place = newest_button(areas.messages);
            canvas.fill_rounded(Rect { x: place.x - 1.0, y: place.y - 1.0, width: 42.0, height: 42.0 }, 21.0, theme.line)?;
            canvas.fill_rounded(place, 20.0, theme.panel)?;
            let symbol = self.engine.label(icon::DOWN, Style::Icon, 30.0)?;
            symbol.draw(&canvas.target, place.x + (40.0 - symbol.width) / 2.0, place.y + 12.0, &canvas.brush(theme.accent)?);
        }
        if let Some(find) = &self.find {
            find.paint_calendar(canvas, &self.engine, &theme, areas.header, clock::now())?;
        }
        if let Some(list) = &self.mention_list {
            list.paint(canvas, &self.engine, &self.images, &theme, areas.messages)?;
        }
        self.paint_panel(canvas, areas)?;
        self.paint_notice(canvas, areas.messages)
    }

    fn paint_panel(&self, canvas: &Canvas, areas: Areas) -> Result<()> {
        let Some(panel) = &self.emoji else { return Ok(()) };
        let place = EmojiPanel::area(areas.messages);
        let moving = &self.conversation.moving;
        panel.paint(canvas, &self.engine, &self.images, &self.theme, place, moving, &self.conversation.art)
    }

    /// Gets the emoji drawn, or read from where they were kept.
    fn load_emoji_art(&self) {
        let mut wanted: Vec<String> = Vec::new();
        for emoji in emoji::all() {
            if !wanted.iter().any(|other| other == emoji) {
                wanted.push(emoji.to_owned());
            }
        }
        let root = self.options.accounts.as_ref().map(|accounts| accounts.root().to_owned());
        let folder = root.unwrap_or_else(|| self.options.folder.clone());
        let (notifier, dpi) = (self.notifier.clone(), self.dpi);
        emoji_art::start(&folder, dpi, wanted, move |drawn| notifier.send(Event::EmojiArt(drawn)));
    }

    /// Something to know, across the top of `area`.
    fn paint_notice(&self, canvas: &Canvas, area: Rect) -> Result<()> {
        if let Some(notice) = &self.notice {
            let bar = Rect { height: 28.0, ..area };
            canvas.fill(bar, self.theme.accent)?;
            let tone = canvas.brush(self.theme.on_accent)?;
            self.engine.label(notice, Style::Small, bar.width - 40.0)?.draw(&canvas.target, bar.x + 20.0, bar.y + 6.0, &tone);
        }
        Ok(())
    }

    fn status_text(&self) -> Option<String> {
        if let Some(call) = self.call.as_ref().filter(|_| !self.call_page) {
            // Digits first would turn round after an Arabic name.
            return Some(format!("Call  ·  {}", call.words(clock::now())));
        }
        let text = match self.state.as_ref()? {
            State::Connecting => "Connecting…",
            State::Offline => "Offline. Trying again…",
            State::Outdated => "WhatsApp needs a newer version of this app",
            State::Failed(reason) => return Some(reason.clone()),
            State::Link { .. } | State::LinkExpired => "Not linked",
            State::Online => {
                let percent = self.history.filter(|percent| *percent < 100)?;
                return Some(format!("Receiving older messages… {percent}%"));
            }
        };
        Some(text.into())
    }

    fn tell(&self, command: Command) {
        if let Some(backend) = &self.backend {
            backend.send(command);
        }
    }

    fn receive_update(&mut self, update: Update) {
        match update {
            Update::State(state) => {
                if matches!(state, State::Link { .. }) && let Some(delete_chats) = self.leaving.take() {
                    self.logged_out(delete_chats);
                }
                self.link_panel = match &state {
                    State::Link { code } => LinkPanel::code(code),
                    State::LinkExpired => Some(LinkPanel::Expired),
                    // Keep the code up while the connection behind it renews.
                    State::Connecting | State::Offline if self.state != Some(State::Online) => {
                        self.link_panel.take().filter(|_| state == State::Offline)
                    }
                    _ => None,
                };
                if state == State::Online {
                    self.watch_open();
                } else {
                    self.forget_presence();
                }
                self.state = Some(state);
                self.place_boxes();
            }
            Update::History(percent) => self.history = percent,
            Update::Notice(text) => self.notice = Some(text),
            Update::News(news) => self.news_arrived(news),
            Update::Call(news) => self.call_changed(news),
            Update::Crowd(crowd) => self.crowd_changed(crowd),
            Update::CallLink(address) => self.call_link_made(&address),
            Update::CallInvite(invite) => {
                self.notice = None;
                self.ask(Modal::ConfirmJoinCall(invite));
            }
            Update::Pictures(pictures) => self.pictures_changed(pictures),
            // Handled where events are read, to draw only what they change.
            Update::Picture { .. } => {}
            Update::Muted(muted) => {
                if let Some(call) = &mut self.call {
                    call.muted = muted;
                }
            }
            Update::Audience(audience) => self.audience_known(audience),
            Update::Face { jid } => self.images.forget(&Key::Profile(jid)),
            Update::Profile { jid, picture, own } => {
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    let person = store.person(&jid);
                    notifier.finish(person.map(|person| Event::ProfileReceived { person, picture, own }));
                });
            }
            Update::Preview { address, card } => self.page_read(address, card),
            Update::Joined { jid } => {
                self.notice = None;
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    if let Ok(Some(chat_id)) = store.chat_id(&jid) {
                        notifier.finish(store.chats().map(Event::Chats));
                        notifier.send(Event::OpenChat { chat_id });
                    }
                });
            }
            Update::Invite(invite) => self.invite_arrived(invite),
            Update::Requests { chat_id, people } => {
                let notifier = self.notifier.clone();
                self.worker.run(move |store| {
                    let people = people.iter().map(|jid| store.person(jid)).collect::<store::Result<_>>();
                    notifier.finish(people.map(|people| Event::Requests { chat_id, people }));
                });
            }
            Update::Settings => self.load_settings(),
            Update::Communities(all) => self.communities_arrived(all),
            Update::Moved { message_id, up, done, total } => self.transfer_moved(message_id, up, done, total),
            Update::MoveEnded { message_id, problem } => self.transfer_ended(message_id, problem),
            Update::Found { jid } => {
                self.notice = None;
                self.open_person(jid);
            }
            Update::InviteLink(link) => {
                if let Err(error) = self.copy_link(&link) {
                    self.notice = Some(error.message());
                }
            }
            Update::Presence { jid, online, last_seen } => self.presence_arrived(jid, online, last_seen),
            Update::Typing { chat, name, recording } => self.typing_arrived(chat, name, recording),
            Update::Once { message_id, path } => self.show_once(message_id, path),
            Update::Sound { message_id, path } => {
                self.photo_pressed = None;
                self.play(message_id, path);
            }
            Update::NoFile { message_id, reason } => self.file_missing(message_id, reason),
            Update::File { message_id, path } => {
                self.images.forget(&Key::Sticker(message_id));
                if let Some(panel) = &mut self.emoji {
                    // A favourite that was still on its way has come.
                    let come = panel.stickers.iter_mut().filter(|sticker| sticker.message_id == message_id);
                    come.for_each(|sticker| sticker.file = Some(path.to_string_lossy().into_owned()));
                }
                self.file_arrived(message_id, path.clone());
                self.wanted_photo_came(message_id, path.to_string_lossy().into_owned());
                if self.play_next == Some(message_id) {
                    self.play_next = None;
                    self.play(message_id, path);
                }
            }
            // Many arrive at once during a sync; one reload covers them all.
            Update::Changed => {
                if !std::mem::replace(&mut self.reload_pending, true) {
                    unsafe { SetTimer(Some(self.hwnd), RELOAD_TIMER, 80, None) };
                }
            }
        }
    }

    fn reload(&mut self) {
        self.reload_pending = false;
        labelling::load(&self.worker, self.notifier.clone());
        if let Some(chat_id) = self.conversation.chat_id.filter(|_| self.members.is_empty()) {
            self.load_members(chat_id);
        }
        self.refresh_info();
        self.load_pins();
        self.load_details();
        self.load_group();
        self.load_statuses();
        if self.later.is_some() {
            self.load_later();
        }
        if self.calls_page.is_some() {
            self.load_calls();
        }
        let notifier = self.notifier.clone();
        let open = self.conversation.chat_id;
        let size = self.conversation.refresh_size(PAGE);
        self.worker.run(move |store| {
            notifier.finish(store.chats().map(Event::Chats));
            send_own(store, &notifier);
            if let Some(chat_id) = open {
                notifier.finish(store.page(chat_id, None, size).map(|messages| Event::Refreshed {
                    chat_id,
                    more: messages.len() == size as usize,
                    messages,
                }));
            }
        });
        self.load_panes();
        self.mark_read();
    }

    /// Marks the open chat read, but only while you can see its newest message.
    fn mark_read(&self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        if !self.active || !self.conversation.at_end() {
            return;
        }
        self.take_unread(chat_id);
    }

    /// Marks a chat read and tells those who wrote.
    fn take_unread(&self, chat_id: i64) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let mut take = || {
                let messages = store.take_unread(chat_id)?;
                Ok::<_, store::Error>((messages, store.chats()?))
            };
            match take() {
                Ok((messages, _)) if messages.is_empty() => {}
                Ok((messages, chats)) => {
                    notifier.send(Event::Unread { chat_id, messages });
                    notifier.send(Event::Chats(chats));
                }
                Err(error) => notifier.send(Event::Failed(error.to_string())),
            }
        });
    }

    fn set_active(&mut self, active: bool) {
        if self.active != active {
            self.active = active;
            self.tell(Command::Active(active));
            if active {
                self.watch_open();
            } else {
                self.stop_activity();
            }
            // Stickers stop moving when nobody is looking.
            self.redraw_messages();
            self.mark_read();
        }
    }

    fn open_chat(&mut self, chat_id: i64, at: Option<Cursor>) {
        self.switch_started = Some(Instant::now());
        let is_other = self.conversation.chat_id != Some(chat_id);
        if is_other {
            if let Recorded::Starting { chat_id: of, .. } | Recorded::Active { chat_id: of, .. } = &self.recorded
                && self.conversation.chat_id == Some(*of)
            {
                self.voice_reply = self.take_reply();
            }
            self.keep_place();
            self.find = None;
            self.pins.clear();
            self.pin_at = 0;
            self.keep_draft();
        }
        let is_group = self.chats.iter().any(|chat| chat.id == chat_id && chat.is_group);
        self.conversation.open(chat_id, is_group);
        self.members.clear();
        if is_other {
            self.details_scroll = 0.0;
        }
        self.close_mentions();
        self.watch_open();
        // A reply or photo belongs to the chat it was started in.
        if is_other && self.has_bar() {
            self.draft = Draft::New;
            self.attachment = None;
            self.more.clear();
            self.hd = false;
        }
        if is_other {
            self.show_draft(chat_id);
        }
        self.emoji = None;
        self.place_boxes();
        // The messages first: they are what is waited for.
        match at {
            None if is_other => self.load_where_left(chat_id),
            at => self.load_at(chat_id, at),
        }
        if is_other {
            self.load_details();
        }
        if is_group {
            self.load_members(chat_id);
            self.tell(Command::Members { chat_id });
        }
        self.load_pins();
    }

    /// Shows another place of the open chat, which stays as it is until then.
    fn go_to(&mut self, at: Cursor) {
        if let Some(chat_id) = self.conversation.chat_id {
            self.load_at(chat_id, Some(at));
        }
    }

    /// Goes on reading where that was left, unless something new came.
    fn load_where_left(&self, chat_id: i64) {
        let unread = self.chats.iter().any(|chat| chat.id == chat_id && chat.unread > 0);
        self.load_from(chat_id, move |store| if unread { None } else { store.reading_place(chat_id).ok().flatten() });
    }

    fn load_at(&self, chat_id: i64, at: Option<Cursor>) {
        self.load_from(chat_id, move |_| at);
    }

    /// Finds the place and reads what is around it in one go: a second trip
    /// to the store would be felt.
    fn load_from(&self, chat_id: i64, place: impl FnOnce(&Store) -> Option<Cursor> + Send + 'static) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let at = place(store);
            let load = |store: &mut Store| {
                let mut messages;
                let mut newer = Vec::new();
                match at {
                    Some(at) => {
                        // The page before the position just after the match
                        // includes the match itself.
                        let including = Cursor { id: at.id + 1, ..at };
                        messages = store.page(chat_id, Some(including), PAGE)?;
                        newer = store.page_after(chat_id, at, PAGE)?;
                    }
                    None => messages = store.page(chat_id, None, PAGE)?,
                }
                let has_older = messages.len() == PAGE as usize;
                let has_newer = newer.len() == PAGE as usize;
                messages.append(&mut newer);
                Ok(Event::Opened { chat_id, messages, has_older, has_newer, at })
            };
            notifier.finish(load(store));
        });
    }

    fn load_more(&mut self) {
        let Some(chat_id) = self.conversation.chat_id else { return };
        let notifier = self.notifier.clone();
        if self.conversation.wants_older() {
            self.conversation.loading = true;
            let before = self.conversation.oldest();
            self.worker.run(move |store| {
                notifier.finish(store.page(chat_id, before, PAGE).map(|messages| Event::Older {
                    chat_id,
                    has_older: messages.len() == PAGE as usize,
                    messages,
                }));
            });
        } else if self.conversation.wants_newer() && let Some(after) = self.conversation.newest() {
            self.conversation.loading = true;
            self.load_after(chat_id, after);
        }
    }

    fn load_after(&self, chat_id: i64, after: Cursor) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            notifier.finish(store.page_after(chat_id, after, PAGE).map(|messages| Event::Newer {
                chat_id,
                has_newer: messages.len() == PAGE as usize,
                messages,
            }));
        });
    }

    fn clear_composer(&mut self) -> Result<()> {
        self.has_text = false;
        self.picked.clear();
        self.close_mentions();
        self.forget_link();
        self.composer.clear()
    }

    /// Demo mode has nobody to send to, so messages count as sent.
    fn store_locally(&self, message: NewMessage, reply_to: Option<Reply>) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let message = NewMessage {
            sender: "me".into(),
            remote_id: format!("local-{nanos}"),
            time: clock::now(),
            outgoing: true,
            ..message
        };
        let notifier = self.notifier.clone();
        self.worker.run(move |store| {
            let queue = |store: &mut Store| {
                let quote = reply_to.map(|reply| store.quote_of(reply.message_id).map(|quote| (quote, reply.part))).transpose()?;
                let quote = quote.map(|(quote, part)| match part {
                    Some(text) => store::Quote { text, ..quote },
                    None => quote,
                });
                if let Some(id) = store.queue_outgoing(&NewMessage { quote, ..message })? {
                    store.advance_status(id, Status::Sent)?;
                }
                Ok(Event::Update(Update::Changed))
            };
            notifier.finish(queue(store));
        });
    }

    fn show_newest(&mut self, chat_id: i64) -> Result<()> {
        if self.conversation.has_newer {
            self.open_chat(chat_id, None);
        } else {
            self.conversation.scroll_by(f32::MAX);
        }
        Ok(())
    }

    fn run_search(&mut self) -> Result<()> {
        self.query = self.search.text()?.trim().to_owned();
        self.query_serial += 1;
        self.place_boxes();
        if self.query.is_empty() && self.wanted.is_any() {
            self.show_chats(false);
            return Ok(());
        }
        let (notifier, query, serial, wanted) = (self.notifier.clone(), self.query.clone(), self.query_serial, self.wanted.clone());
        self.worker.run(move |store| {
            let search = |store: &mut Store| {
                // Narrowed, only messages are looked for.
                let people = if wanted.is_any() { store.find_people(&query, 30)? } else { Vec::new() };
                Ok(Event::Matches { serial, messages: store.search_for(&query, &wanted, MATCHES)?, people })
            };
            notifier.finish(search(store));
        });
        Ok(())
    }

    fn show_chats(&mut self, keep_scroll: bool) {
        if self.filter == Filter::Archived && !self.has_archive() {
            self.filter = Filter::All;
        }
        // The open chat stays in sight while its messages are being read.
        let open = self.conversation.chat_id.filter(|_| self.filter == Filter::Unread);
        let shown = self.chats.iter().filter(|chat| self.filter.shows(chat, &self.folders) || open == Some(chat.id) && !chat.archived);
        let rows = shown.map(|chat| Row::from_chat(chat, self.typing_text(chat))).collect();
        self.sidebar.set_rows(rows, keep_scroll);
        self.redraw();
    }

    fn has_archive(&self) -> bool {
        self.chats.iter().any(|chat| chat.archived)
    }

    /// Marks a chat read without opening it.
    fn read_chat(&self, chat_id: i64) {
        let notifier = self.notifier.clone();
        self.worker.run(move |store| match store.take_unread(chat_id) {
            Ok(messages) => {
                notifier.send(Event::Unread { chat_id, messages });
                notifier.finish(store.chats().map(Event::Chats));
            }
            Err(error) => notifier.send(Event::Failed(error.to_string())),
        });
        self.tell(Command::Chat { chat_id, change: ChatChange::Unread(false) });
    }

    fn show_matches(&mut self, messages: &[Message], people: &[Person]) {
        let wanted = normalize_for_search(&self.query);
        let narrowed = !self.wanted.is_any();
        let named = self.chats.iter().filter(|chat| !narrowed && normalize_for_search(&chat.name).contains(&wanted));
        let mut rows: Vec<Row> = named.map(|chat| Row::from_chat(chat, None)).collect();
        // People without a chat yet, then an offer to look further.
        let known = |person: &&Person| !self.chats.iter().any(|chat| chat.jid == person.jid);
        rows.extend(people.iter().filter(known).map(Row::from_person));
        if self.backend.is_some() && profiles::can_be_found(&self.query) {
            rows.push(Row::find(&self.query));
        }
        rows.extend(messages.iter().filter_map(|message| {
            let chat = self.chats.iter().find(|chat| chat.id == message.chat_id)?;
            Some(Row::from_match(message, chat, &self.query))
        }));
        self.sidebar.set_rows(rows, false);
    }

    fn receive_events(&mut self) -> Result<()> {
        let (mut others, mut pictures) = (false, false);
        while let Ok(event) = self.events.try_recv() {
            let event = match event {
                Event::Update(Update::Picture { mine, from, picture }) => {
                    pictures |= self.picture_arrived(mine, from, picture);
                    continue;
                }
                event => event,
            };
            let already = std::mem::replace(&mut others, true);
            let open = self.conversation.chat_id;
            match event {
                Event::Chats(chats) => {
                    self.chats = chats;
                    self.count_unread();
                    // The open one may have been deleted.
                    if open.is_some_and(|open| !self.chats.iter().any(|chat| chat.id == open)) {
                        self.conversation.chat_id = None;
                        self.place_boxes();
                    }
                    if self.report.ready.is_none() {
                        self.notice = None;
                    }
                    if self.query.is_empty() {
                        self.show_chats(true);
                    }
                    if self.report.ready.is_none() {
                        self.report.ready = Some(self.options.started.elapsed());
                        if self.options.measure {
                            unsafe { SetTimer(Some(self.hwnd), MEASURE_TIMER, 400, None) };
                        }
                    }
                }
                Event::Opened { chat_id, messages, has_older, has_newer, at } if open == Some(chat_id) => {
                    self.conversation.show(messages, has_older, has_newer, at);
                    self.mark_read();
                    if at.is_some() {
                        self.conversation.reveal_highlight(&self.engine, self.areas().messages)?;
                    }
                }
                Event::Older { chat_id, messages, has_older } if open == Some(chat_id) => {
                    self.conversation.prepend(messages, has_older);
                }
                Event::Newer { chat_id, messages, has_newer } if open == Some(chat_id) => {
                    self.conversation.append(&self.engine, messages, has_newer)?;
                }
                Event::Own(person) => {
                    self.own = Some(person);
                    self.note_account();
                }
                Event::Wiped => self.wiped(),
                Event::Statuses(authors) => self.statuses_loaded(authors),
                Event::Calls(calls) => {
                    if let Some(page) = &mut self.calls_page {
                        page.calls = calls;
                    }
                }
                Event::Call { news, person } => self.call_shown(news, person),
                Event::PeoplePicked(people) => self.people_picked(people),
                Event::Contacts(people) => self.contacts_loaded(people)?,
                Event::StatusReply { chat_id, text, reply_to } => self.send_status_reply(chat_id, text, reply_to),
                Event::PostPhoto(photo) => self.post_photo(*photo),
                Event::Scheduled(items) => {
                    if let Some(page) = &mut self.later {
                        page.items = items;
                    }
                }
                Event::LaterChanged => self.tell(Command::Scheduled),
                Event::FirstHidden => self.first_hidden(),
                Event::Profile { person, title, is_group, own } => self.open_profile(person, title, is_group, own),
                Event::ProfileReceived { person, picture, own } => self.profile_received(person, picture, own),
                Event::Info { message_id, info, open } => self.info_received(message_id, info, open),
                Event::Stickers(found) => {
                    if let Some(panel) = &mut self.emoji {
                        panel.stickers = found;
                    }
                }
                Event::StickerWanted { message_id } => {
                    if self.state == Some(State::Online) && self.settings.fetches(Kind::Sticker, 0) {
                        self.fetch_quietly(message_id);
                    }
                }
                Event::Settings(settings) => self.settings_loaded(settings),
                Event::Shelf { chat_id, shelf, before, messages } => {
                    if let Some(page) = &mut self.gallery
                        && (page.chat_id, page.shelf) == (chat_id, shelf)
                        && page.items.last().map(Message::cursor) == before
                    {
                        page.loading = false;
                        page.more = !messages.is_empty();
                        page.items.extend(messages);
                    }
                }
                Event::CardReady { address, card } => self.card_ready(address, card),
                Event::Frames { file, frames, in_tray } => self.frames_read(file, frames, in_tray),
                Event::EmojiArt(drawn) => {
                    // Some may still come in a size used before.
                    let fits = drawn.first().is_some_and(|(_, data)| emoji_art::fits(data, self.dpi));
                    let images = &mut self.images;
                    if fits {
                        self.conversation.art.add(drawn, || images.new_id());
                    }
                }
                Event::FavoriteEmoji(used) => {
                    self.conversation.quick = emoji::quick(used.clone());
                    self.often = used;
                }
                Event::StoreLocally(message, reply_to) => self.store_locally(*message, reply_to),
                Event::Members { chat_id, people } if open == Some(chat_id) => self.members = people,
                Event::OpenChat { chat_id } => self.open_chat(chat_id, None),
                Event::OwnPicture(picture) => self.own_picture_ready(picture),
                Event::Matches { serial, messages, people } if serial == self.query_serial => {
                    self.show_matches(&messages, &people);
                }
                Event::Refreshed { chat_id, messages, more } if open == Some(chat_id) => {
                    self.conversation.refresh(&self.engine, messages, more)?;
                }
                Event::Unread { chat_id, messages } => self.tell(Command::Read { chat_id, messages }),
                Event::Update(update) => self.receive_update(update),
                Event::Image { key, pixels } => self.images.insert(key, pixels),
                Event::Attached(photo) => self.attached(photo),
                Event::StillGif(path) => self.prepare_file(path, false),
                Event::VideoPicture { path, picture } => self.video_picture(&path, picture),
                Event::VideoMade { path, made } => self.video_made(&path, made)?,
                Event::ToListen { chat_id, result } => self.ready_to_listen(chat_id, result),
                Event::PeopleToShare { chat_id, people } => self.people_to_share(chat_id, people)?,
                Event::Share { chat_id, people } => self.send_cards(chat_id, &people),
                Event::Misspelt { text, ranges } => {
                    self.words_checked(&text, &ranges);
                    others = already;
                }
                Event::Located { chat_id, latitude, longitude, metres } => self.located(chat_id, latitude, longitude, metres),
                Event::PhotoReady { chat_id, photo, reply_to } => self.photo_ready(chat_id, photo, reply_to),
                Event::OldPicture { jid } => self.tell(Command::Picture { jid }),
                Event::RecorderReady(result) => self.recorder_ready(result),
                Event::Recorded { chat_id, reply_to, result } => self.recording_saved(chat_id, reply_to, result)?,
                Event::Details { chat_id, details } if open == Some(chat_id) => self.details = Some((chat_id, details)),
                Event::PeopleForGroup(people) => self.people_for_group(people)?,
                Event::GroupPicture { chat_id, picture } => self.group_picture_ready(chat_id, picture),
                Event::Requests { chat_id, people } => self.requests_arrived(chat_id, people),
                Event::PaneNewest { chat_id, messages, more } => self.pane_newest(chat_id, messages, more)?,
                Event::PaneOlder { chat_id, messages, has_older } => self.pane_older(chat_id, messages, has_older),
                Event::Answered { chat_id, answer } => self.notice_answered(chat_id, answer),
                Event::PhotoBeside(photo) => self.photo_beside(photo),
                Event::SaveFolder(folder) => self.save_folder = folder,
                Event::TransferNamed { message_id, name, jid, chat, kind } => self.transfer_named(message_id, name, &jid, chat, kind),
                Event::FileFound { file, select } => self.file_found(&file, select),
                Event::PeopleForCall { people, with } => self.people_for_call(people, with)?,
                Event::Extras(extras) => self.extras_loaded(*extras),
                Event::Backgrounds(all) => self.backgrounds = all,
                Event::Folders(folders) => self.folders_loaded(folders),
                Event::Reminded(due) => self.reminded(due),
                Event::EditorPhoto(picture) => {
                    if let Some(editor) = &mut self.editor {
                        editor.show(Pixels { id: self.images.new_id(), ..picture });
                    }
                }
                Event::Edited { before, photo } => self.edited(&before, photo)?,
                Event::Group { chat_id, group } => self.group_loaded(chat_id, group),
                Event::NewMembers { chat_id, people } => self.choose_members(chat_id, people)?,
                Event::Found { chat_id, query, matches } if open == Some(chat_id) => self.found(query, matches),
                Event::GoTo { chat_id, at: Some(at) } if open == Some(chat_id) => self.go_to(at),
                // Mostly there are none, which changes nothing on the screen.
                Event::Pins { chat_id, pins } if open == Some(chat_id) && pins == self.pins => {
                    others = already;
                }
                Event::Pins { chat_id, pins } if open == Some(chat_id) => {
                    self.pin_at = self.pin_at.min(pins.len().saturating_sub(1));
                    self.pins = pins;
                }
                Event::Played { message_id, problem } => self.played(message_id, problem),
                Event::Failed(reason) => self.notice = Some(format!("Database problem: {reason}")),
                // Answers for a chat or search that is no longer open.
                _ => {}
            }
        }
        if others {
            self.redraw_panes();
            self.redraw();
        } else if pictures {
            self.redraw_part(Dirty::Call);
        }
        Ok(())
    }

    fn click(&mut self, x: f32, y: f32) -> Result<()> {
        let areas = self.areas();
        if let Some(press) = self.shown_rail().hit(x, y, areas.rail) {
            return self.press_rail(press, y);
        }
        if self.take_edge(x) {
            return Ok(());
        }
        if narrow_button(areas.search).contains(x, y) && self.naming.is_none() {
            return self.press_narrow();
        }
        if self.narrows() && areas.filters.contains(x, y) {
            self.click_narrowing(x, y, areas.filters);
            return Ok(());
        }
        if self.viewer.is_some() && !areas.list.contains(x, y) {
            self.click_viewer(x, y, main_area(areas));
            return Ok(());
        }
        let main = main_area(areas);
        if let Some(call) = self.call.as_ref().filter(|_| self.call_page)
            && main.contains(x, y)
        {
            if let Some(press) = calls::hit_call(call, x, y, main) {
                self.press_call(press);
            }
            return Ok(());
        }
        let strip = Rect { y: areas.list.bottom() - STRIP, height: STRIP, ..areas.list };
        if self.call.is_some() && strip.contains(x, y) {
            self.close_pages();
            self.call_page = true;
            self.place_boxes();
            self.redraw();
            return Ok(());
        }
        if self.video.is_some() && main.contains(x, y) {
            return match VideoPlayer::hit(x, y, main) {
                Some(press) => self.press_video(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.forward
            && main.contains(x, y)
        {
            if let Some(press) = page.hit(x, y, main, &self.chats) {
                self.press_forward(press);
            }
            return Ok(());
        }
        if let Some(page) = &self.info
            && main.contains(x, y)
        {
            if InfoPage::is_close(x, y, main) {
                self.close_page();
            } else {
                match page.hit(x, y, main) {
                    Some(super::info::Press::Person(jid)) => {
                        self.info = None;
                        self.show_profile(jid, None);
                    }
                    Some(super::info::Press::TakeBack) => {
                        self.act(Command::React { message_id: page.message_id, emoji: String::new() });
                    }
                    None => {}
                }
            }
            return Ok(());
        }
        if main.contains(x, y) && self.notice.is_some() && self.has_page() {
            self.notice = None;
            self.redraw();
        }
        if let Some(page) = &self.statuses_page
            && main.contains(x, y)
        {
            return match page.hit(x, y, &self.shown_statuses(), main) {
                Some(press) => self.press_statuses(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.calls_page
            && main.contains(x, y)
        {
            if let Some(press) = page.hit(x, y, main) {
                self.press_call(press);
            }
            return Ok(());
        }
        if let Some(page) = &self.later
            && main.contains(x, y)
        {
            return match page.hit(x, y, main) {
                Some(press) => self.press_later(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.transfers_page
            && main.contains(x, y)
        {
            if let Some(press) = page.hit(x, y, &self.transfers, !self.save_folder.is_empty(), main) {
                self.press_transfers(press);
            }
            return Ok(());
        }
        if let Some(page) = &self.settings_page
            && main.contains(x, y)
        {
            if let Some(press) = page.hit(x, y, &self.shown_settings(), main) {
                self.press_settings(press);
            }
            return Ok(());
        }
        if let Some(page) = &self.gallery
            && main.contains(x, y)
        {
            if let Some(press) = page.hit(x, y, main) {
                self.press_gallery(press);
            }
            return Ok(());
        }
        if self.video_editor.is_some() && main.contains(x, y) {
            return self.click_video_editor(x, y);
        }
        if self.editor.is_some() && main.contains(x, y) {
            return self.click_editor(x, y);
        }
        if let Some(page) = &self.about
            && main.contains(x, y)
        {
            return match page.hit(x, y, main) {
                Some(press) => self.press_about(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.group
            && main.contains(x, y)
        {
            self.notice = None;
            return match page.hit(x, y, main) {
                Some(press) => self.press_group(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.event
            && main.contains(x, y)
        {
            self.notice = None;
            return match page.hit(x, y, main) {
                Some(press) => self.press_event(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.community
            && main.contains(x, y)
        {
            self.notice = None;
            return match page.hit(x, y, main) {
                Some(press) => self.press_community(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.poll
            && main.contains(x, y)
        {
            self.notice = None;
            return match page.hit(x, y, main) {
                Some(press) => self.press_poll(press),
                None => Ok(()),
            };
        }
        if let Some(page) = &self.profile
            && main.contains(x, y)
        {
            return match page.hit(x, y, main) {
                Some(press) => self.press_profile(press),
                None => Ok(()),
            };
        }
        if areas.player.contains(x, y) {
            self.click_player(x, y, areas.player);
            return Ok(());
        }
        if areas.details.contains(x, y) && self.has_side_pane() {
            return self.click_side_pane(x, y, areas.details);
        }
        if areas.details.contains(x, y) {
            return self.click_details(x, y, areas.details);
        }
        if self.is_choosing() && self.link_panel.is_none() && main.contains(x, y) && !areas.composer.contains(x, y) {
            return self.click_choosing(x, y, areas);
        }
        if self.link_panel.is_none() && self.find.is_none() && areas.header.contains(x, y) {
            let open = self.conversation.chat_id;
            if let Some(chat) = self.chats.iter().find(|chat| Some(chat.id) == open) {
                if find_button(areas.header, self.backend.is_none()).contains(x, y) {
                    return self.open_find();
                }
                if self.backend.is_some() {
                    let pressed = [false, true].into_iter().find(|video| call_button(areas.header, *video).contains(x, y));
                    if let Some(video) = pressed {
                        self.call_open_chat(video);
                        return Ok(());
                    }
                }
                if more_button(areas.header).contains(x, y) {
                    let online = self.state == Some(State::Online) || self.backend.is_none();
                    self.modal = Some(Modal::Chat(ChatMenu { chat: chat.clone(), online }));
                } else if column_button(areas.header).contains(x, y) || areas.details.width == 0.0 {
                    self.toggle_details(areas.header.width + areas.details.width);
                } else {
                    self.show_open_profile();
                }
            }
            return Ok(());
        }
        if let Some(panel) = &self.emoji {
            let place = EmojiPanel::area(areas.messages);
            if place.contains(x, y) {
                if let Some(pick) = panel.hit(x, y, place) {
                    self.pick(pick);
                }
                self.focus_composer();
                return Ok(());
            }
            // The emoji button closes the panel itself.
            if !emoji_button(areas.composer).contains(x, y) {
                self.emoji = None;
                self.redraw();
            }
        }
        if let Some(LinkPanel::Expired) = self.link_panel
            && LinkPanel::button(main_area(areas)).contains(x, y)
        {
            self.tell(Command::NewCode);
            return Ok(());
        }
        let writing = self.conversation.chat_id.is_some() && self.link_panel.is_none();
        if let Some(find) = self.find.as_ref().filter(|_| writing)
            && let Some(press) = find.hit(x, y, areas.header, clock::now())
        {
            self.press_find(press);
            return Ok(());
        }
        if writing && !self.pins.is_empty() && (areas.header.bottom()..areas.messages.y).contains(&y) && x >= areas.header.x {
            self.press_pinned();
            return Ok(());
        }
        if writing && composer_button(areas.composer).contains(x, y) {
            return self.press_button();
        }
        if writing && self.recorded.is_idle() {
            if emoji_button(areas.composer).contains(x, y) {
                self.emoji = match self.emoji.take() {
                    Some(_) => None,
                    None => Some(EmojiPanel::new(Purpose::Write, self.often.clone())),
                };
                self.focus_composer();
                self.redraw();
                return Ok(());
            }
            if later_button(areas.composer).contains(x, y) {
                return self.open_later();
            }
            if photo_button(areas.composer).contains(x, y) {
                self.modal = self.conversation.chat_id.map(|chat_id| Modal::Attach { chat_id, has_answers: !self.replies.is_empty() });
                return Ok(());
            }
            if !self.changeable().is_empty() && bar_edit(areas.composer).contains(x, y) {
                self.press_edit();
                return Ok(());
            }
            if self.has_photo() && bar_hd(areas.composer).contains(x, y) {
                self.hd = !self.hd;
                self.redraw();
                return Ok(());
            }
            if self.has_bar() && bar_close(areas.composer).contains(x, y) {
                return self.cancel_draft();
            }
        }
        if writing && !self.recorded.is_idle() && composer_box(areas.composer).contains(x, y) {
            self.click_strip(x, y, composer_box(areas.composer));
            return Ok(());
        }
        if writing && !self.conversation.at_end() && newest_button(areas.messages).contains(x, y) {
            if let Some(chat_id) = self.conversation.chat_id {
                self.show_newest(chat_id)?;
            }
            self.redraw();
            return Ok(());
        }
        if writing && areas.messages.contains(x, y) {
            if let Some(row) = self.mention_list.as_ref().and_then(|list| list.row_at(x, y, areas.messages)) {
                return self.pick_mention(Some(row));
            }
            if let Some(jid) = self.conversation.name_at(x, y) {
                self.show_profile(jid, None);
                return Ok(());
            }
            if let Some(address) = self.conversation.link_at(x, y) {
                self.open_link(&address);
                return Ok(());
            }
            match self.conversation.hit(x, y) {
                Some(Hit::Quote { message_id }) => {
                    let quote = self.conversation.message(message_id).and_then(|message| message.quote.as_ref());
                    if let (Some(quote), Some(chat_id)) = (quote, self.conversation.chat_id) {
                        let (remote_id, notifier) = (quote.remote_id.clone(), self.notifier.clone());
                        self.worker.run(move |store| {
                            notifier.finish(store.place_of(chat_id, &remote_id).map(|at| Event::GoTo { chat_id, at }));
                        });
                    }
                }
                Some(Hit::Speed { .. }) => self.change_speed(),
                Some(Hit::Voice { message_id }) => self.press_voice(message_id),
                Some(Hit::Wave { message_id, at }) => {
                    if let Some(playback) = &self.playback
                        && playback.message_id == message_id
                    {
                        playback.player.seek(at);
                    }
                }
                Some(Hit::Photo { message_id }) => self.press_photo(message_id),
                Some(Hit::File { message_id }) => self.press_file(message_id),
                Some(Hit::Option { message_id, index }) => self.press_option(message_id, index),
                Some(Hit::Card { message_id }) => {
                    let message = self.conversation.message(message_id);
                    if let Some(place) = message.and_then(|message| map_address(&message.media.extra)) {
                        actions::open_address(&place);
                        return Ok(());
                    }
                    let text = message.map(|message| message.text.as_str());
                    if let Some(link) = text.and_then(first_web) {
                        { let address = link.address.clone(); self.open_link(&address) };
                    }
                }
                Some(Hit::Quick { message_id, index }) => {
                    let emoji = self.conversation.quick.get(index).cloned().unwrap_or_default();
                    self.react(message_id, &emoji);
                    self.conversation.set_hover(None);
                    self.redraw();
                }
                Some(Hit::React { message_id }) => {
                    self.emoji = Some(EmojiPanel::new(Purpose::React { message_id }, self.often.clone()));
                    self.redraw();
                }
                Some(Hit::Reply { message_id }) => {
                    self.start_reply(message_id);
                    self.place_boxes();
                    self.redraw();
                }
                // Who it was; yours can be taken back there.
                Some(Hit::Reaction { message_id, .. }) => self.show_info(message_id),
                Some(Hit::Sender { message_id }) => {
                    let sender = self.conversation.message(message_id).map(|message| message.sender.clone());
                    if let Some(jid) = sender {
                        self.show_profile(jid, None);
                    }
                    return Ok(());
                }
                Some(Hit::Message { .. }) | None => {
                    self.conversation.unmark();
                    self.marking = self.conversation.start_marking(x, y);
                    if self.marking {
                        unsafe { SetCapture(self.hwnd) };
                    }
                    self.redraw_messages();
                }
            }
        }
        if self.notice.is_some() && areas.messages.contains(x, y) {
            self.notice = None;
            self.redraw();
        }
        if areas.list.contains(x, y) {
            let Some(open) = self.sidebar.row_at(y, areas.list).map(|row| row.open.clone()) else {
                return Ok(());
            };
            self.open_row(open);
            self.redraw();
        }
        if self.conversation.chat_id.is_some() {
            unsafe {
                let _ = SetFocus(Some(self.composer.hwnd));
            }
        }
        Ok(())
    }

    fn right_click(&mut self, x: f32, y: f32) {
        let areas = self.areas();
        let list = areas.list;
        if areas.rail.contains(x, y) {
            if let Some(rail::Press::Filter(Filter::Folder(id))) = self.shown_rail().hit(x, y, areas.rail) {
                self.modal = Some(Modal::Folder(id));
            }
            return;
        }
        if list.contains(x, y) {
            if let Some(Open::Chat { chat_id, .. }) = self.sidebar.row_at(y, list).map(|row| &row.open)
                && let Some(chat) = self.chats.iter().find(|chat| chat.id == *chat_id)
            {
                let online = self.state == Some(State::Online) || self.backend.is_none();
                self.modal = Some(Modal::Chat(ChatMenu { chat: chat.clone(), online }));
            }
            return;
        }
        let main = main_area(self.areas());
        let is_covered = self.viewer.is_some() || self.forward.is_some() || self.gallery.is_some();
        if let Some(page) = self.group.as_ref().filter(|_| !is_covered && main.contains(x, y)) {
            return self.member_menu(page.hit(x, y, main));
        }
        let place = EmojiPanel::area(self.areas().messages);
        if let Some(panel) = self.emoji.as_ref().filter(|_| place.contains(x, y) && !self.has_page()) {
            if let Some(emoji::Pick::Sticker(index)) = panel.hit(x, y, place) {
                let sticker = &panel.stickers[index];
                self.modal = Some(Modal::StickerMenu { hash: sticker.hash.clone(), favorite: sticker.favorite });
            }
            return;
        }
        let hit = self.conversation.hit(x, y);
        let marked = self.conversation.marked();
        let id = match hit {
            Some(
                Hit::Voice { message_id }
                | Hit::Speed { message_id }
                | Hit::Quote { message_id }
                | Hit::Wave { message_id, .. }
                | Hit::Photo { message_id }
                | Hit::File { message_id }
                | Hit::Card { message_id }
                | Hit::Option { message_id, .. }
                | Hit::Message { message_id },
            ) => message_id,
            _ => return,
        };
        let open = self.viewer.is_none() && self.link_panel.is_none() && !self.has_page();
        if open && let Some(message) = self.conversation.message(id) {
            let mut menu = Menu::of(message, clock::now());
            menu.pinned = self.pins.iter().any(|pin| pin.id == id);
            menu.marked = marked.filter(|(of, _)| *of == id).map(|(_, text)| text);
            menu.quick = self.conversation.quick.clone();
            menu.can_comment = !message.deleted && self.backend.is_some() && self.open_chat_entry().is_some_and(|chat| chat.announcements);
            menu.can_report = !message.outgoing && !message.deleted && self.open_chat_entry().is_some_and(|chat| chat.is_group);
            self.modal = Some(Modal::Menu(menu));
        }
    }

    fn move_mouse(&mut self, at: Option<(f32, f32)>) {
        if let Some((x, _)) = at
            && self.move_edge(x)
        {
            return;
        }
        if let Some((x, y)) = at
            && (self.drag_viewer(x, y) || self.drag_folder(y))
        {
            return;
        }
        if self.drag_video(at) {
            return;
        }
        if let Some((x, _)) = at
            && self.drag_recording(x, composer_box(self.areas().composer))
        {
            return;
        }
        let main = main_area(self.areas());
        if let (Some(editor), Some((x, y))) = (&mut self.editor, at) {
            if editor.drag(x, y, main) {
                self.redraw();
            }
            return;
        }
        if self.marking {
            if let Some((x, y)) = at
                && self.conversation.mark_to(x, y)
            {
                self.redraw_messages();
            }
            return;
        }
        if at.is_some() && !std::mem::replace(&mut self.tracking_mouse, true) {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        let messages = self.areas().messages;
        let place = at.filter(|(x, y)| self.emoji.is_none() && !self.has_page() && messages.contains(*x, *y));
        if self.conversation.set_hover(place) {
            unsafe { SetTimer(Some(self.hwnd), REST_TIMER, REST, None) };
            self.redraw_messages();
        }
        let on_link = place.is_some_and(|(x, y)| {
            self.conversation.link_at(x, y).is_some() || self.conversation.name_at(x, y).is_some()
        });
        let on_strip = place.is_some_and(|(x, y)| self.conversation.is_over_strip(x, y));
        if on_link || on_strip {
            unsafe {
                if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                    SetCursor(Some(hand));
                }
            }
        } else if place.is_some_and(|(x, y)| self.conversation.is_over_text(x, y)) {
            unsafe {
                if let Ok(beam) = LoadCursorW(None, IDC_IBEAM) {
                    SetCursor(Some(beam));
                }
            }
        }
    }

    fn close_viewer(&mut self) {
        if let Some(file) = self.viewer.take() {
            // A full-size photo takes several megabytes.
            self.images.forget(&Key::Large(file));
        }
        self.end_once();
        self.place_boxes();
        self.focus_composer();
        self.redraw();
    }

    fn focus_composer(&self) {
        unsafe {
            let _ = SetFocus(Some(self.composer.hwnd));
        }
    }

    fn wheel(&mut self, delta: f32, x: f32, y: f32) {
        let areas = self.areas();
        let main = main_area(areas);
        if areas.rail.contains(x, y) {
            self.rail_scroll = self.shown_rail().limit(self.rail_scroll + delta, areas.rail);
            return self.redraw();
        }
        if areas.details.contains(x, y) && self.has_side_pane() {
            return self.wheel_side_pane(delta);
        }
        if areas.details.contains(x, y) {
            self.scroll_details(delta, areas.details);
            return self.redraw();
        }
        if self.viewer.is_some() && main.contains(x, y) {
            return self.zoom_viewer(delta, x, y, main);
        }
        if main.contains(x, y) && self.viewer.is_none() && self.has_page() {
            if let Some(page) = &mut self.forward {
                page.scroll_by(delta, main, &self.chats);
            }
            if let Some(page) = &mut self.info {
                page.scroll_by(delta, main);
            }
            if let Some(page) = &mut self.gallery {
                page.scroll_by(delta, main);
            } else if let Some(page) = &mut self.about {
                page.scroll_by(delta, main);
            } else if let Some(page) = &mut self.group {
                page.scroll_by(delta, main);
            }
            if let Some(page) = self.statuses_page.as_mut().filter(|_| self.forward.is_none() && self.info.is_none()) {
                page.scroll_by(delta, &self.statuses, main);
            }
            if let Some(page) = &mut self.community {
                page.scroll_by(delta, main);
            }
            if let Some(page) = &mut self.transfers_page {
                page.scroll_by(delta, &self.transfers, main);
            }
            if let Some(page) = &mut self.calls_page {
                page.scroll_by(delta, main);
            }
            if let Some(page) = &mut self.later {
                page.wheel(delta, x, y, main);
            }
            if let Some(mut page) = self.settings_page.take() {
                page.scroll_by(delta, &self.shown_settings(), main);
                self.settings_page = Some(page);
            }
            return self.redraw();
        }
        let panel = EmojiPanel::area(areas.messages);
        if let Some(emoji) = &mut self.emoji
            && panel.contains(x, y)
        {
            emoji.scroll_by(delta, panel);
            return self.redraw_part(Dirty::Panel);
        }
        if x < main.x {
            self.sidebar.scroll_by(delta, areas.list);
            self.redraw();
        } else if self.conversation.chat_id.is_some() {
            self.conversation.scroll_by(delta);
            self.redraw_messages();
        }
    }

    fn box_key(&mut self, key: VIRTUAL_KEY, from: HWND) -> Result<()> {
        if let Some(pane) = self.pane_of_box(from).filter(|_| !is_size_key(key)) {
            return self.pane_key(pane, key);
        }
        let page = self.areas().messages.height * 0.85;
        match key {
            VK_OEM_PLUS | VK_ADD => return self.step_size(1),
            VK_OEM_MINUS | VK_SUBTRACT => return self.step_size(-1),
            VK_0 | VK_NUMPAD0 => return self.step_size(0),
            BOX_MENU => {
                if from == self.composer.hwnd {
                    self.modal = Some(Modal::TextBox(self.composer.word_at_mouse()));
                }
                return Ok(());
            }
            CHAT_ABOVE => {
                self.next_chat(-1);
                return Ok(());
            }
            CHAT_BELOW => {
                self.next_chat(1);
                return Ok(());
            }
            VK_RETURN | VK_ESCAPE if self.naming.is_some() => return self.folder_named(key == VK_RETURN),
            _ => {}
        }
        if from == self.composer.hwnd && let Some(list) = &mut self.mention_list {
            match key {
                VK_UP => list.move_by(-1),
                VK_DOWN => list.move_by(1),
                VK_RETURN | VK_TAB => return self.pick_mention(None),
                VK_ESCAPE => self.close_mentions(),
                _ => {}
            }
            self.redraw_messages();
            return Ok(());
        }
        match key {
            VK_PRIOR => self.conversation.scroll_by(-page),
            VK_NEXT => self.conversation.scroll_by(page),
            VK_RETURN if from == self.composer.hwnd => self.send_message()?,
            VK_RETURN if self.forward.as_ref().is_some_and(|page| !page.chosen.is_empty()) => {
                self.press_forward(forward::Press::Send);
            }
            VK_RETURN if from == self.field.hwnd && self.statuses_page.is_some() => self.send_from_statuses()?,
            VK_RETURN if from == self.field.hwnd && self.is_finding() => self.press_find(super::find::Press::Older),
            VK_RETURN if from == self.field.hwnd && self.editor.is_some() => return self.write_on_photo(),
            VK_RETURN if from == self.field.hwnd && self.event.is_some() => return self.next_event_line(),
            VK_RETURN if from == self.field.hwnd && self.poll.is_some() => return self.next_line(),
            VK_RETURN if from == self.field.hwnd && self.about.is_some() => return self.save_about(),
            VK_RETURN if from == self.field.hwnd && self.group.is_some() => return self.save_group_name(),
            VK_RETURN if from == self.field.hwnd => self.save_field()?,
            VK_F if self.conversation.chat_id.is_some() && !self.has_page() => return self.open_find(),
            VK_C => return self.copy_marked(),
            VK_UP if from == self.composer.hwnd && matches!(self.draft, Draft::New) => return self.edit_last(),
            VK_ESCAPE if self.viewer.is_none() && (self.forward.is_some() || self.info.is_some()) => {
                match self.forward.as_ref().is_some_and(ForwardPage::is_of_people) {
                    true => self.press_forward(forward::Press::Close),
                    false => self.close_page(),
                }
            }
            VK_ESCAPE if self.video.is_none() && self.statuses_page.is_some() => self.close_statuses(),
            VK_ESCAPE if self.call_page || self.calls_page.is_some() => self.press_call(calls::Press::Close),
            VK_ESCAPE if self.later.is_some() => self.close_later(),
            VK_ESCAPE if self.transfers_page.is_some() => self.press_transfers(super::transfers::Press::Close),
            VK_ESCAPE if self.settings_page.is_some() => self.press_settings(settings::Press::Close),
            VK_ESCAPE if self.gallery.is_some() => self.press_gallery(super::gallery::Press::Close),
            VK_ESCAPE if self.is_finding() => self.close_find(),
            VK_ESCAPE if self.video_editor.is_some() => self.close_video_editor(),
            VK_ESCAPE if self.editor.is_some() => self.close_editor(),
            VK_ESCAPE if self.poll.is_some() => self.close_poll()?,
            VK_ESCAPE if self.event.is_some() => self.close_event()?,
            VK_ESCAPE if self.community.is_some() => return self.press_community(super::community::Press::Close),
            VK_ESCAPE if self.about.as_ref().is_some_and(|page| page.editing.is_some()) => {
                if let Some(page) = &mut self.about {
                    page.editing = None;
                }
                self.place_boxes();
            }
            VK_ESCAPE if self.about.is_some() => return self.close_about(),
            VK_ESCAPE if self.group.as_ref().is_some_and(|page| page.naming) => {
                if let Some(page) = &mut self.group {
                    page.naming = false;
                }
                self.place_boxes();
            }
            VK_ESCAPE if self.group.is_some() && self.viewer.is_none() => return self.press_group(super::group::Press::Close),
            VK_ESCAPE if from == self.field.hwnd => self.stop_editing(),
            VK_RETURN => self.run_search()?,
            VK_V => self.attach_clipboard(),
            VK_ESCAPE if self.video.is_some() => self.close_video(),
            VK_ESCAPE if self.viewer.is_some() => self.close_viewer(),
            VK_ESCAPE if self.profile.is_some() => self.close_profile(),
            VK_ESCAPE if self.emoji.is_some() => self.emoji = None,
            VK_ESCAPE if self.is_choosing() => self.stop_choosing(),
            VK_ESCAPE if from == self.composer.hwnd && self.has_bar() => self.cancel_draft()?,
            VK_ESCAPE if from == self.search.hwnd => {
                self.search.clear()?;
                self.run_search()?;
            }
            _ => return Ok(()),
        }
        self.redraw();
        Ok(())
    }

    fn box_changed(&mut self, from: HWND) -> Result<()> {
        if let Some(pane) = self.pane_of_box(from) {
            return self.pane_written(pane);
        }
        if from == self.search.hwnd {
            // Wait for a short pause in typing before searching.
            unsafe { SetTimer(Some(self.hwnd), SEARCH_TIMER, 120, None) };
            self.search.text_changed()
        } else if from == self.field.hwnd {
            if let Some(page) = &mut self.forward {
                page.set_filter(&self.field.text()?);
                self.redraw();
            } else if self.poll.is_some() {
                self.poll_written()?;
            } else if self.event.is_some() {
                self.event_written()?;
            } else if self.is_finding() {
                self.run_find()?;
                self.redraw();
            }
            self.field.text_changed()
        } else {
            let has_text = !self.composer.text()?.trim().is_empty();
            if std::mem::replace(&mut self.has_text, has_text) != has_text {
                self.redraw_part(Dirty::Composer);
            }
            unsafe { SetTimer(Some(self.hwnd), WORDS_TIMER, 500, None) };
            let one_line = self.composer.is_one_line();
            if std::mem::replace(&mut self.one_line, one_line) != one_line {
                self.place_boxes();
            }
            self.note_typing();
            self.update_mentions()?;
            self.note_link()?;
            self.composer.text_changed()
        }
    }

    /// `dpi` is that of the screen; everything is drawn larger or smaller by
    /// the size chosen in the settings.
    fn change_dpi(&mut self, dpi: u32) {
        let dpi = (dpi * self.settings.size + 50) / 100;
        self.dpi = dpi as f32;
        self.canvas = None;
        self.use_font_size();
        self.conversation.art.clear();
        self.load_emoji_art();
    }

    fn use_font_size(&mut self) {
        let dpi = self.dpi.round() as u32;
        self.composer.set_font(self.settings.words, dpi);
        self.search.set_font(FONT, dpi);
        self.field.set_font(FONT, dpi);
    }

    /// Opens twelve chats, scrolls each through 60 frames, then reports.
    fn measure(&mut self) -> Result<()> {
        const CHATS: usize = 12;
        self.report.idle_memory.get_or_insert_with(private_memory);
        let (chat, phase) = (self.measure_step / 7, self.measure_step % 7);
        self.measure_step += 1;
        if chat == CHATS || chat >= self.chats.len() {
            self.report.print();
            return unsafe { DestroyWindow(self.hwnd) };
        }
        if phase == 0 {
            self.open_chat(self.chats[chat].id, None);
        } else {
            for _ in 0..10 {
                self.conversation.scroll_by(-90.0);
                self.redraw_messages();
                let started = Instant::now();
                let context = unsafe { GetDC(Some(self.hwnd)) };
                let painted = self.paint(context);
                unsafe { ReleaseDC(Some(self.hwnd), context) };
                painted?;
                self.report.frames.push(started.elapsed());
            }
        }
        unsafe { SetTimer(Some(self.hwnd), MEASURE_TIMER, 30, None) };
        Ok(())
    }
}

fn inset(area: Rect, x: f32, y: f32) -> Rect {
    Rect { x: area.x + x, y: area.y + y, width: (area.width - 2.0 * x).max(0.0), height: (area.height - 2.0 * y).max(0.0) }
}

/// Everything right of the chat list.
fn main_area(areas: Areas) -> Rect {
    Rect { y: 0.0, height: areas.composer.bottom(), ..areas.header }
}

/// Your own profile, as far as it is known.
fn send_own(store: &Store, notifier: &Notifier) {
    if let Ok(Some(account)) = store.account()
        && let Ok(person) = store.person(&account)
    {
        notifier.send(Event::Own(person));
    }
}

fn search_box(area: Rect) -> Rect {
    Rect { x: area.x + 14.0, y: area.y + 14.0, width: area.width - 28.0, height: 36.0 }
}

fn narrow_button(area: Rect) -> Rect {
    let search = search_box(area);
    Rect { x: search.x + search.width - 36.0, width: 34.0, ..search }
}

fn composer_box(area: Rect) -> Rect {
    let y = area.bottom() - COMPOSER + 6.0;
    Rect { x: area.x + 46.0, y, width: (area.width - 184.0).max(0.0), height: COMPOSER - 18.0 }
}

fn composer_button(area: Rect) -> Rect {
    let y = area.bottom() - COMPOSER + 11.0;
    Rect { x: area.x + area.width - 50.0, y, width: 44.0, height: 46.0 }
}

fn emoji_button(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 92.0, y: area.bottom() - COMPOSER + 15.0, width: 38.0, height: 38.0 }
}

fn photo_button(area: Rect) -> Rect {
    Rect { x: area.x + 8.0, ..emoji_button(area) }
}

fn later_button(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 134.0, ..emoji_button(area) }
}

fn newest_button(messages: Rect) -> Rect {
    Rect { x: messages.x + messages.width - 60.0, y: messages.bottom() - 54.0, width: 40.0, height: 40.0 }
}

fn find_button(header: Rect, is_alone: bool) -> Rect {
    Rect { x: header.x + header.width - if is_alone { 138.0 } else { 226.0 }, ..call_button(header, false) }
}

fn call_button(header: Rect, video: bool) -> Rect {
    Rect { x: header.x + header.width - if video { 138.0 } else { 182.0 }, y: 11.0, width: 42.0, height: 42.0 }
}

/// Shows or hides the details beside the chat.
fn column_button(header: Rect) -> Rect {
    Rect { x: header.x + header.width - 94.0, ..call_button(header, false) }
}

/// The menu of the open chat.
fn more_button(header: Rect) -> Rect {
    Rect { x: header.x + header.width - 50.0, ..call_button(header, false) }
}

fn bar_hd(area: Rect) -> Rect {
    let close = bar_close(area);
    Rect { x: close.x - 46.0, y: close.y + 8.0, width: 42.0, height: 28.0 }
}

fn bar_edit(area: Rect) -> Rect {
    let hd = bar_hd(area);
    Rect { x: hd.x - 56.0, width: 50.0, ..hd }
}

fn bar_close(area: Rect) -> Rect {
    Rect { x: area.x + area.width - 56.0, y: area.y + 4.0, width: 40.0, height: BAR - 6.0 }
}

fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    let name = |index| {
        let mut name = [0u16; 1024];
        let length = unsafe { DragQueryFileW(drop, index, Some(&mut name)) } as usize;
        PathBuf::from(String::from_utf16_lossy(&name[..length]))
    };
    // Folders cannot be sent.
    (0..count).map(name).filter(|path| path.is_file()).collect()
}

extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, message, wparam, lparam);
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
        // A control can call back while the app is already handling something;
        // whoever started that finishes the work.
        let Some(Ok(mut app)) = pointer.as_ref().map(RefCell::try_borrow_mut) else {
            if message == WM_PAINT && !pointer.is_null() {
                // Answering marks the window as drawn, so ask again shortly.
                SetTimer(Some(hwnd), BUSY_TIMER, 30, None);
            }
            return default();
        };
        let point = |lparam: LPARAM| (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
        let result = match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let context = BeginPaint(hwnd, &mut paint);
                let result = app.paint(context);
                let _ = EndPaint(hwnd, &paint);
                result
            }
            WM_SIZE => {
                app.place_boxes();
                app.redraw();
                Ok(())
            }
            WM_DPICHANGED => {
                app.change_dpi(wparam.0 as u32 & 0xFFFF);
                let area = *(lparam.0 as *const RECT);
                // Moving the window sends WM_SIZE, which needs the app again.
                drop(app);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let limits = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd) as f32;
                let scale = |value: f32| (value * dpi / 96.0) as i32;
                limits.ptMinTrackSize = POINT { x: scale(700.0), y: scale(400.0) };
                Ok(())
            }
            WM_SETTINGCHANGE => {
                app.choose_theme();
                Ok(())
            }
            WM_ACTIVATE => {
                app.set_active(wparam.0 & 0xFFFF != 0);
                drop(app);
                return default();
            }
            WM_CLOSE => {
                if !app.hide() {
                    app.close_panes();
                    drop(app);
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_TRAY => {
                app.tray_event(lparam.0 as u32 & 0xFFFF);
                Ok(())
            }
            // Setup is about to replace the program.
            message if message == app.quit_asked && message != 0 => {
                let result = app.quit();
                drop(app);
                if let Err(error) = result {
                    eprintln!("{error}");
                }
                return LRESULT(0);
            }
            message if message == app.taskbar_created && message != 0 => {
                if let Some(tray) = &app.tray {
                    tray.add();
                }
                Ok(())
            }
            WM_VIDEO if wparam.0 >= super::player::FLOAT_CLOSED => {
                app.float_event(wparam.0);
                Ok(())
            }
            WM_VIDEO => {
                if wparam.0 as i32 == MF_MEDIA_ENGINE_EVENT_ERROR.0 && app.video.is_some() {
                    app.close_video();
                    app.notice = Some("Windows cannot play this video. Right-click it to save it.".into());
                }
                app.redraw();
                Ok(())
            }
            WM_EVENTS => app.receive_events(),
            WM_BOX_KEY => app.box_key(VIRTUAL_KEY(wparam.0 as u16), HWND(lparam.0 as *mut _)),
            // The keyboard is here while a page covers the message box.
            WM_KEYDOWN if app.viewer.is_some() && [VK_LEFT.0, VK_RIGHT.0].contains(&(wparam.0 as u16)) => {
                app.turn_photo(wparam.0 as u16 == VK_LEFT.0);
                Ok(())
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => app.box_key(VK_ESCAPE, hwnd),
            WM_KEYDOWN if GetKeyState(VK_CONTROL.0.into()) < 0 && is_size_key(VIRTUAL_KEY(wparam.0 as u16)) => {
                app.box_key(VIRTUAL_KEY(wparam.0 as u16), hwnd)
            }
            WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => app.box_changed(HWND(lparam.0 as *mut _)),
            WM_LBUTTONDOWN => {
                let (x, y) = point(lparam);
                let scale = 96.0 / app.dpi;
                app.click(x as f32 * scale, y as f32 * scale)
            }
            WM_LBUTTONUP => {
                if app.view.held.take().is_some() || app.drop_folder() {
                    let _ = ReleaseCapture();
                }
                if app.leave_edge() {
                    let _ = ReleaseCapture();
                }
                if app.trimming.take().is_some() || app.video_editor.as_mut().is_some_and(VideoEditor::stop) {
                    let _ = ReleaseCapture();
                }
                if let Some(editor) = &mut app.editor {
                    editor.stop();
                    let _ = ReleaseCapture();
                }
                if std::mem::take(&mut app.marking) {
                    let _ = ReleaseCapture();
                }
                Ok(())
            }
            WM_CAPTURECHANGED => {
                app.view.held = None;
                app.drop_folder();
                app.leave_edge();
                app.trimming = None;
                if let Some(editor) = &mut app.video_editor {
                    editor.stop();
                }
                app.marking = false;
                if let Some(editor) = &mut app.editor {
                    editor.stop();
                }
                Ok(())
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = point(lparam);
                let scale = 96.0 / app.dpi;
                app.double_click(x as f32 * scale, y as f32 * scale)
            }
            WM_RBUTTONUP => {
                let (x, y) = point(lparam);
                let scale = 96.0 / app.dpi;
                app.right_click(x as f32 * scale, y as f32 * scale);
                Ok(())
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lparam);
                let scale = 96.0 / app.dpi;
                app.move_mouse(Some((x as f32 * scale, y as f32 * scale)));
                Ok(())
            }
            WM_MOUSELEAVE => {
                app.tracking_mouse = false;
                app.move_mouse(None);
                Ok(())
            }
            WM_DROPFILES => {
                let drop = HDROP(wparam.0 as *mut _);
                let paths = dropped_files(drop);
                DragFinish(drop);
                if app.conversation.chat_id.is_some() {
                    app.attach_files(paths);
                }
                Ok(())
            }
            WM_MOUSEWHEEL => {
                let (x, y) = point(lparam);
                let mut at = POINT { x, y };
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut at);
                let notches = (wparam.0 >> 16) as i16 as f32 / 120.0;
                const CONTROL: usize = 8;
                if wparam.0 & CONTROL != 0 {
                    let _ = app.step_size(if notches > 0.0 { 1 } else { -1 });
                    return LRESULT(0);
                }
                let x = at.x as f32 * 96.0 / app.dpi;
                let y = at.y as f32 * 96.0 / app.dpi;
                app.wheel(-notches * 90.0, x, y);
                Ok(())
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), wparam.0);
                match wparam.0 {
                    SEARCH_TIMER => app.run_search(),
                    MEASURE_TIMER => app.measure(),
                    TYPING_TIMER => {
                        app.typing_tick();
                        Ok(())
                    }
                    WORDS_TIMER => {
                        app.check_words();
                        Ok(())
                    }
                    CLIP_TIMER => {
                        app.look_at_clipboard();
                        Ok(())
                    }
                    PASSING_TIMER => {
                        app.clear_passed();
                        Ok(())
                    }
                    CALL_TIMER => {
                        app.call_tick();
                        Ok(())
                    }
                    ALERT_TIMER => {
                        app.tell_news();
                        Ok(())
                    }
                    LINK_TIMER => {
                        app.ask_for_card();
                        Ok(())
                    }
                    MOVING_TIMER => {
                        app.move_stickers();
                        Ok(())
                    }
                    VIDEO_TIMER => {
                        app.animate_video();
                        app.redraw();
                        Ok(())
                    }
                    REST_TIMER => {
                        if app.conversation.rest() {
                            app.redraw_messages();
                        }
                        Ok(())
                    }
                    BUSY_TIMER => {
                        app.redraw();
                        Ok(())
                    }
                    ANIMATION_TIMER => {
                        app.animate();
                        Ok(())
                    }
                    RELOAD_TIMER => {
                        app.reload();
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            // Only gives a waiting question its turn, below.
            WM_NULL => Ok(()),
            WM_PRINTCLIENT => app.paint(HDC(wparam.0 as *mut _)),
            _ => {
                drop(app);
                return default();
            }
        };
        // Menus and dialogs run their own message loop, which needs the app.
        if let Some(modal) = app.modal.take() {
            let look = Look { engine: app.engine.clone(), theme: app.theme, factory: app.factory.clone(), size: app.settings.size as f32 / 100.0 };
            drop(app);
            if let Some(choice) = modal.run(hwnd, &look)
                && let Some(Ok(mut app)) = pointer.as_ref().map(RefCell::try_borrow_mut)
            {
                if let Err(error) = app.choose(choice) {
                    app.notice = Some(error.message());
                }
                if app.modal.is_some() {
                    // One question led to another: ask it on a fresh turn.
                    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                }
            }
            return LRESULT(0);
        }
        if let Err(error) = result {
            eprintln!("window message {message:#x} failed: {error}");
        }
        LRESULT(0)
    }
}

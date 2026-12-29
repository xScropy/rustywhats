//! Runs the client: linking, receiving, sending and staying connected.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{Notify as Signal, mpsc::UnboundedReceiver, oneshot};
use whatsapp_rust::prelude::*;
use whatsapp_rust::http::HttpRequest;
use whatsapp_rust::wacore::history_sync::HistorySyncStream;
use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::types::events::{Event, UnavailableType};
use whatsapp_rust::wacore::types::message::AddressingMode;
use whatsapp_rust::wacore::types::presence::{ChatActivity, ReceiptType};
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::device_props::PlatformType;
use whatsapp_rust::{
    AppStateResyncMode, MediaReuploadRequest, MediaRetryResult, WAPatchName, PushNameOutcome, UsernameLookup, ProfilePictureLookup, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType,
    HistorySyncDurabilityHook, HistorySyncKey, HistorySyncMetadata, HookResult,
    InboundDurabilityHook, Jid, MessageId, MessageRef, PresencePolicy, PinDuration, PresenceStatus, async_trait,
};

use super::convert;
use super::diary::Diary;
use super::files::{self, Problem};
use super::call_video::Ask;
use super::{calls, chats, community, groups, labels, later, polls, statuses};
use crate::link::{Activity, Reply, Command, Notify, Post, State, Sticker, Update, LOOKS, SAVE_FOLDER};
use crate::store::sync::ChatState;
use crate::text::parts;
use crate::store::people::Picture;
use crate::store::receipts::Times;
use crate::store::worker::Worker;
use crate::store::changes::Target;
use crate::store::{self, Kind, Media, NewMessage, Status, Store};

/// Far above any real history part; stops a corrupt one filling memory.
const LARGEST_HISTORY: u64 = 512 * 1024 * 1024;

pub(super) struct Shared {
    worker: Arc<Worker>,
    pub(super) notify: Notify,
    pub(super) diary: Diary,
    active: AtomicBool,
    /// Where received and recorded files are kept.
    pub(super) media: PathBuf,
    /// Downloads and uploads the user has stopped.
    stopped: files::Stopped,
    pub(super) call: std::sync::Mutex<Option<calls::Live>>,
    /// This account's addresses.
    own: std::sync::Mutex<Vec<String>>,
    /// Profile pictures to look up, the most recently seen last.
    pictures: std::sync::Mutex<Vec<String>>,
    pictures_wanted: Signal,
    /// When each group's members were last asked for.
    pub(super) members_asked: std::sync::Mutex<std::collections::HashMap<i64, i64>>,
    pub(super) outbox: Signal,
    history: Signal,
    /// History may have brought groups that still need a name.
    names: Signal,
}

/// How one session ended, set by its events.
#[derive(Default)]
struct Ending {
    signal: Signal,
    unlinked: AtomicBool,
    codes_ran_out: AtomicBool,
}

impl Shared {
    /// Runs a job on the database thread and waits for its answer.
    pub(super) async fn store<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> store::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let (answer, result) = oneshot::channel();
        self.worker.run(move |store| {
            let _ = answer.send(job(store));
        });
        match result.await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                // SQLite's description of the fault, which holds no chat data.
                let code = error.sqlite_error_code();
                self.diary.note(format_args!("database error {code:?}"));
                Err(error.to_string())
            }
            Err(_) => Err("the database has stopped".into()),
        }
    }

    fn state(&self, state: State) {
        (self.notify)(Update::State(state));
    }

    /// Its members are asked for again when they are next needed.
    pub(super) fn forget_members(&self, chat_id: i64) {
        if let Ok(mut asked) = self.members_asked.lock() {
            asked.remove(&chat_id);
        }
    }

    pub(super) fn own(&self) -> Vec<String> {
        self.own.lock().map(|own| own.clone()).unwrap_or_default()
    }

    fn learn_own(&self, client: &Client) {
        let known: Vec<_> = [client.pn(), client.lid()].into_iter().flatten().map(|jid| jid.to_non_ad_string()).collect();
        if let (false, Ok(mut own)) = (known.is_empty(), self.own.lock()) {
            *own = known;
        }
    }

    pub(super) fn changed(&self) {
        (self.notify)(Update::Changed);
    }
}

pub(super) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as i64)
}

enum Next {
    Restart,
    /// The account was unlinked: forget the session first.
    StartOver,
    /// Codes ran out: wait until someone asks for more.
    WaitForRequest,
    Stop,
}

pub async fn run(
    worker: Arc<Worker>,
    folder: PathBuf,
    notify: Notify,
    mut commands: UnboundedReceiver<Command>,
) {
    let shared = Arc::new(Shared {
        worker,
        notify,
        diary: Diary::open(&folder),
        active: AtomicBool::new(false),
        media: folder.join("media"),
        stopped: Default::default(),
        call: std::sync::Mutex::default(),
        own: std::sync::Mutex::default(),
        pictures: std::sync::Mutex::default(),
        pictures_wanted: Signal::new(),
        members_asked: std::sync::Mutex::default(),
        outbox: Signal::new(),
        history: Signal::new(),
        names: Signal::new(),
    });
    let history = tokio::spawn(read_history(shared.clone()));
    tokio::spawn(complete_media(shared.clone()));
    let mut wait = 2;
    loop {
        shared.state(State::Connecting);
        match session(&shared, &folder, &mut commands).await {
            Ok(Next::Restart) => wait = 2,
            Ok(Next::Stop) => break,
            Ok(Next::StartOver) => {
                if !delete_session(&folder).await {
                    shared.diary.note(format_args!("old session could not be deleted"));
                    shared.state(State::Failed("Close RustyWhats and open it again to link a phone.".into()));
                    break;
                }
            }
            Ok(Next::WaitForRequest) => {
                shared.state(State::LinkExpired);
                loop {
                    match commands.recv().await {
                        None | Some(Command::Stop) => {
                            history.abort();
                            return;
                        }
                        Some(Command::NewCode) => break,
                        Some(_) => {}
                    }
                }
            }
            Err(reason) => {
                shared.diary.note(format_args!("session could not start"));
                shared.state(State::Failed(reason));
                tokio::time::sleep(Duration::from_secs(wait)).await;
                wait = (wait * 2).min(300);
            }
        }
    }
    history.abort();
}

async fn session(
    shared: &Arc<Shared>,
    folder: &Path,
    commands: &mut UnboundedReceiver<Command>,
) -> Result<Next, String> {
    let path = folder.join("session.db");
    let backend = SqliteStore::open(&path.to_string_lossy()).await.map_err(|error| error.to_string())?;
    let ending = Arc::new(Ending::default());
    let events = (shared.clone(), ending.clone());
    let bot = Bot::builder()
        .with_backend(backend)
        // Shown under "Linked devices" on the phone.
        .with_device_props(
            DevicePropsOverride::new().with_os("RustyWhats").with_platform_type(PlatformType::DESKTOP),
        )
        .with_presence_policy(PresencePolicy::Manual)
        .with_inbound_durability_hook(Saver(shared.clone()))
        .with_history_sync_durability_hook(Saver(shared.clone()))
        .on_event(move |event, client| {
            let (shared, ending) = events.clone();
            async move { handle(&shared, &ending, &event, &client).await }
        })
        .build()
        .await
        .map_err(|error| error.to_string())?;
    let mut bot = bot.spawn();
    let client = bot.client();
    shared.learn_own(&client);
    let sender = tokio::spawn(send_queued(shared.clone(), client.clone()));
    let pictures = tokio::spawn(fetch_pictures(shared.clone(), client.clone()));
    let _stop_pictures = AbortOnDrop(pictures);

    let next = loop {
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Stop) => break Next::Stop,
                Some(Command::NewCode) => break Next::Restart,
                Some(Command::Unlink) => {
                    let report = client.logout().await;
                    if !matches!(report.deregistration, DeregistrationOutcome::Confirmed) {
                        shared.diary.note(format_args!("unlinking not confirmed"));
                        (shared.notify)(Update::Notice(
                            "WhatsApp could not be told. Remove RustyWhats under Linked devices on your phone.".into(),
                        ));
                    }
                    break Next::StartOver;
                }
                Some(command) => run_command(shared, &client, command).await,
            },
            () = shared.names.notified(), if client.is_logged_in() => {
                let (shared, client) = (shared.clone(), client.clone());
                tokio::spawn(async move {
                    name_groups(&shared, &client).await;
                    shared.changed();
                });
            }
            () = ending.signal.notified() => break Next::StartOver,
            _ = &mut bot => {
                sender.abort();
                if ending.unlinked.load(Ordering::Relaxed) {
                    return Ok(Next::StartOver);
                }
                if ending.codes_ran_out.load(Ordering::Relaxed) {
                    return Ok(Next::WaitForRequest);
                }
                shared.diary.note(format_args!("client stopped"));
                shared.state(State::Offline);
                tokio::time::sleep(Duration::from_secs(3)).await;
                return Ok(Next::Restart);
            }
        }
    };
    sender.abort();
    calls::leave(shared, &client).await;
    if client.is_logged_in() {
        let _ = client.presence().set_unavailable().await;
    }
    // Leaving must not hang on a dead network; every message is already saved.
    match tokio::time::timeout(Duration::from_secs(5), bot.shutdown()).await {
        Ok(report) if report.is_clean() => {}
        _ => shared.diary.note(format_args!("shutdown was not clean")),
    }
    Ok(next)
}

async fn run_command(shared: &Arc<Shared>, client: &Arc<Client>, command: Command) {
    match command {
        Command::Preview { address } => {
            let shared = shared.clone();
            tokio::task::spawn_blocking(move || {
                let card = super::preview::fetch(&address);
                (shared.notify)(Update::Preview { address, card });
            });
        }
        Command::Send { chat_id, text, reply_to, mentions, card } => {
            let (media, thumb) = match card {
                Some(card) => (Media { title: card.title, detail: card.detail, ..Default::default() }, card.picture),
                None => Default::default(),
            };
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                // Fixed before the first attempt, so a retry is recognised as
                // the same message and never shown twice.
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                status: Status::Waiting,
                text,
                mentions,
                media,
                thumb,
                quote: quoted(shared, reply_to).await,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        Command::Voice { chat_id, voice, reply_to } => {
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                kind: Kind::Voice,
                payload: Some(convert::voice(&voice).encode_to_vec()),
                file: Some(voice.path.to_string_lossy().into_owned()),
                media: Media { seconds: voice.seconds, waveform: voice.waveform, ..Default::default() },
                quote: quoted(shared, reply_to).await,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        Command::Photo { chat_id, photo, reply_to } => {
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                kind: Kind::Photo,
                text: photo.caption.clone(),
                payload: Some(convert::photo(&photo).encode_to_vec()),
                file: Some(photo.path.to_string_lossy().into_owned()),
                media: Media { width: photo.width, height: photo.height, ..Default::default() },
                thumb: Some(photo.preview),
                quote: quoted(shared, reply_to).await,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        Command::Sticker { chat_id, sticker, reply_to } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = send_sticker(&shared, &client, chat_id, sticker, reply_to).await {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::Video { chat_id, video, reply_to } => {
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                kind: Kind::Video,
                text: video.caption.clone(),
                payload: Some(convert::video(&video).encode_to_vec()),
                file: Some(video.path.to_string_lossy().into_owned()),
                media: Media {
                    seconds: video.seconds,
                    width: video.width,
                    height: video.height,
                    size: video.size,
                    ..Default::default()
                },
                thumb: Some(video.preview),
                quote: quoted(shared, reply_to).await,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        Command::Document { chat_id, document, reply_to } => {
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                kind: Kind::File,
                text: document.caption.clone(),
                payload: Some(convert::document(&document).encode_to_vec()),
                file: Some(document.path.to_string_lossy().into_owned()),
                media: Media { name: document.name, size: document.size, ..Default::default() },
                quote: quoted(shared, reply_to).await,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        command @ (Command::Profile { .. }
        | Command::SetName(_)
        | Command::SetAbout(_)
        | Command::SetPicture(_)
        | Command::RemovePicture
        | Command::Find { .. }) => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = profile_command(&shared, &client, command).await {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::Forward { messages, chats, plain } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                // One after the other, so they arrive in their order.
                for message_id in messages {
                    if let Err(reason) = forward(&shared, &client, message_id, chats.clone(), plain).await {
                        shared.diary.note(format_args!("forward not queued"));
                        (shared.notify)(Update::Notice(reason));
                    }
                }
            });
        }
        Command::Members { chat_id } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move { groups::load_members(&shared, &client, chat_id).await });
        }
        command @ (Command::React { .. }
        | Command::Edit { .. }
        | Command::Star { .. }
        | Command::Pin { .. }
        | Command::Revoke { .. }) => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = change_message(&shared, &client, command).await {
                    shared.diary.note(format_args!("change to a message not sent"));
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::Post { post, audience, people } => {
            if let Err(reason) = queue_status(shared, client, post, audience, people).await {
                (shared.notify)(Update::Notice(format!("The status was not saved: {reason}")));
            }
        }
        Command::Call { jid, video } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = calls::place(&shared, &client, jid, video).await {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::Camera(on) => calls::ask(shared, Ask::Camera(on)),
        Command::Screen(on) => calls::ask(shared, Ask::Screen(on)),
        Command::TurnPicture => calls::ask(shared, Ask::Turn),
        command @ (Command::CallMany { .. }
        | Command::CallMore { .. }
        | Command::NewCallLink { .. }
        | Command::LookAtCall { .. }
        | Command::JoinCall(_)
        | Command::Hand(_)
        | Command::Admit { .. }) => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let done = match command {
                    Command::CallMany { people, video } => calls::place_many(&shared, &client, people, video).await,
                    Command::NewCallLink { video } => calls::new_link(&shared, &client, video).await,
                    Command::LookAtCall { address, video } => calls::look(&shared, &client, address, video).await,
                    Command::JoinCall(invite) => calls::join(&shared, &client, invite).await,
                    command => calls::in_crowd(&shared, command).await,
                };
                if let Err(reason) = done {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::Answer { id, video } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = calls::answer(&shared, &client, &id, video).await {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::HangUp { id } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move { calls::hang_up(&shared, &client, &id).await });
        }
        Command::Mute(muted) => {
            let shared = shared.clone();
            tokio::spawn(async move { calls::mute(&shared, muted).await });
        }
        Command::Audience => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let audience = statuses::audience(&shared, &client).await;
                (shared.notify)(Update::Audience(audience));
            });
        }
        Command::Unschedule { id } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = later::cancel(&shared, &client, id).await {
                    shared.diary.note(format_args!("scheduled message not cancelled"));
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::Scheduled => shared.outbox.notify_one(),
        Command::Picture { jid } => {
            if let Ok(mut wanted) = shared.pictures.lock() {
                wanted.retain(|other| *other != jid);
                wanted.push(jid);
                // Someone scrolling fast no longer sees the earliest ones.
                let extra = wanted.len().saturating_sub(80);
                wanted.drain(..extra);
            }
            shared.pictures_wanted.notify_one();
        }
        Command::StopMoving { message_id } => {
            if let Ok(mut stopped) = shared.stopped.lock() {
                stopped.insert(message_id);
            }
        }
        Command::Fetch { message_id, asked } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let gone_then = if asked { Gone::AskPhone } else { Gone::Accept };
                match fetch(&shared, &client, message_id, gone_then).await {
                    Ok(path) => {
                        (shared.notify)(Update::MoveEnded { message_id, problem: None });
                        (shared.notify)(Update::File { message_id, path });
                        shared.changed();
                    }
                    Err(reason) => {
                        shared.diary.note(format_args!("file not downloaded"));
                        (shared.notify)(Update::MoveEnded { message_id, problem: Some(reason.clone()) });
                        (shared.notify)(Update::NoFile { message_id, reason });
                    }
                }
            });
        }
        Command::Chat { chat_id, change } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = chats::change(&shared, &client, chat_id, change).await {
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::Watch { jid } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move { chats::watch(&shared, &client, jid).await });
        }
        Command::Activity { chat_id, activity } => {
            let state = match activity {
                Activity::None => ChatActivity::Idle,
                Activity::Typing => ChatActivity::Typing,
                Activity::Recording => ChatActivity::RecordingAudio,
            };
            // One after the other, so "stopped" never overtakes "typing".
            chats::show_activity(shared, client, chat_id, state).await;
        }
        Command::Group { chat_id, change } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = groups::change(&shared, &client, chat_id, change).await {
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::NewGroup { .. }
        | Command::Invite { .. }
        | Command::Join { .. }
        | Command::Requests { .. }
        | Command::Account(_)
        | Command::Report { .. } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let done = match command {
                    Command::NewGroup { name, people } => groups::create(&shared, &client, name, people).await,
                    Command::Invite { code } => groups::look(&shared, &client, code).await,
                    Command::Join { code } => groups::join(&shared, &client, code).await,
                    Command::Account(change) => chats::account(&shared, &client, change).await,
                    Command::Report { message_id } => report(&shared, &client, message_id).await,
                    Command::Requests { chat_id } => {
                        groups::requests(&shared, &client, chat_id).await;
                        Ok(())
                    }
                    _ => Ok(()),
                };
                if let Err(reason) = done {
                    (shared.notify)(Update::Notice(reason));
                }
            });
        }
        Command::SaveContact { jid, name } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = chats::save_contact(&shared, &client, jid, name).await {
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::Cards { chat_id, cards } => send_part(shared, client, chat_id, Kind::Contact, convert::cards(&cards)).await,
        Command::Place { chat_id, latitude, longitude } => {
            send_part(shared, client, chat_id, Kind::Location, convert::place(latitude, longitude)).await;
        }
        Command::Event { chat_id, event } => send_part(shared, client, chat_id, Kind::Event, convert::event(&event)).await,
        command @ (Command::Label(_)
        | Command::Communities
        | Command::Community(_)
        | Command::Comment { .. }
        | Command::Look { .. }) => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let done = match command {
                    Command::Label(change) => labels::change(&shared, &client, change).await,
                    Command::Community(change) => community::change(&shared, &client, change).await,
                    Command::Comment { message_id, text } => community::comment(&shared, &client, message_id, text).await,
                    Command::Look { chat_id, look } => {
                        let look = look.and_then(|at| LOOKS.get(at)).map(|(id, _, color)| (*id, *color));
                        community::look(&shared, &client, chat_id, look).await
                    }
                    _ => community::load(&shared, &client).await,
                };
                if let Err(reason) = done {
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::Poll { chat_id, question, answers, most, right } => {
            let extra = right.map_or_else(|| parts::poll_text(most, &answers), |right| parts::quiz_text(right, &answers));
            let message = NewMessage {
                chat_id,
                sender: "me".into(),
                remote_id: client.generate_message_id().to_string(),
                time: now(),
                outgoing: true,
                kind: Kind::Poll,
                payload: Some(convert::poll(&question, &answers, most, right).encode_to_vec()),
                media: Media { extra, ..Default::default() },
                text: question,
                ..Default::default()
            };
            queue(shared, message).await;
        }
        Command::Once { message_id } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                match open_once(&shared, &client, message_id).await {
                    Ok(path) => (shared.notify)(Update::Once { message_id, path }),
                    Err(reason) => (shared.notify)(Update::Notice(reason)),
                }
                shared.changed();
            });
        }
        Command::Vote { message_id, choices } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                if let Err(reason) = polls::vote(&shared, &client, message_id, choices).await {
                    (shared.notify)(Update::Notice(reason));
                }
                shared.changed();
            });
        }
        Command::Sound { message_id } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                match fetch_sound(&shared, &client, message_id).await {
                    Ok(path) => (shared.notify)(Update::Sound { message_id, path }),
                    Err(reason) => (shared.notify)(Update::NoFile { message_id, reason }),
                }
            });
        }
        Command::Read { chat_id, messages } => {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let Ok(jid) = shared.store(move |store| store.chat_jid(chat_id)).await else { return };
                let Ok(chat) = jid.parse::<Jid>() else { return };
                for (sender, ids) in by_sender(&messages) {
                    let has_author = chat.is_group() || chat.is_status_broadcast();
                    let sender = if has_author { sender.parse::<Jid>().ok() } else { None };
                    if client.mark_as_read(&chat, sender.as_ref(), &ids).await.is_err() {
                        shared.diary.note(format_args!("read receipt not sent"));
                    }
                }
            });
        }
        Command::Active(active) => {
            shared.active.store(active, Ordering::Relaxed);
            if client.is_logged_in() {
                announce(shared, client).await;
            }
        }
        Command::Unlink | Command::NewCode | Command::Stop => {}
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Looks up profile pictures one at a time with a pause between, as a person
/// scrolling would cause, not all contacts at once.
async fn fetch_pictures(shared: Arc<Shared>, client: Arc<Client>) {
    loop {
        shared.pictures_wanted.notified().await;
        loop {
            if !client.is_logged_in() {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            let Some(jid) = shared.pictures.lock().ok().and_then(|mut wanted| wanted.pop()) else { break };
            match fetch_picture(&shared, &client, &jid).await {
                Ok(true) => (shared.notify)(Update::Face { jid }),
                Ok(false) => {}
                Err(()) => {
                    shared.diary.note(format_args!("picture not received"));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }
}

/// Returns whether there is something new to show.
async fn fetch_picture(shared: &Shared, client: &Client, address: &str) -> Result<bool, ()> {
    let jid = address.parse::<Jid>().map_err(|_| ())?;
    let owner = address.to_owned();
    let known = shared.store(move |store| store.picture(&owner)).await.map_err(|_| ())?;
    let known = known.filter(|picture| picture.data.is_some());
    let target = match jid.is_group() {
        true => ProfilePictureTarget::Group(&jid),
        false => ProfilePictureTarget::Contact(&jid),
    };
    let known_id = known.as_ref().map(|picture| picture.picture_id.as_str()).filter(|id| !id.is_empty());
    let request = ProfilePictureRequest::new(target, ProfilePictureType::Preview).existing_id(known_id);
    let owner = address.to_owned();
    let picture = match client.pictures().lookup(request).await.map_err(|_| ())? {
        ProfilePictureLookup::Found(found) => {
            let response = client.http_client().execute(HttpRequest::get(found.url)).await.map_err(|_| ())?;
            if response.status_code != 200 {
                return Err(());
            }
            Picture { picture_id: found.id, checked: now(), data: Some(response.body) }
        }
        ProfilePictureLookup::Unchanged => {
            shared.store(move |store| store.confirm_picture(&owner, now())).await.map_err(|_| ())?;
            return Ok(false);
        }
        // None set, or hidden from you by their privacy settings.
        _ => Picture { picture_id: String::new(), checked: now(), data: None },
    };
    let is_new = picture.data.is_some() || known.is_some();
    shared.store(move |store| store.set_picture(&owner, &picture)).await.map_err(|_| ())?;
    Ok(is_new)
}

async fn profile_command(shared: &Shared, client: &Client, command: Command) -> Result<(), String> {
    let account = shared.store(|store| store.account()).await?;
    if !client.is_logged_in() {
        // Looking at a profile offline shows what is stored; changes cannot wait.
        return match command {
            Command::Profile { .. } => Ok(()),
            _ => Err("Not connected. Try again in a moment.".into()),
        };
    }
    let own = account.clone().unwrap_or_default();
    match command {
        Command::Profile { jid } => return load_profile(shared, client, jid, &own).await,
        Command::SetName(name) => {
            let outcome =
                client.profile().set_push_name(&name).await.map_err(|_| "Your name was not changed.")?;
            if let PushNameOutcome::SyncPending { .. } = outcome {
                shared.diary.note(format_args!("name changed, other devices not updated yet"));
            }
            shared.store(move |store| store.set_contact(&own, None, Some(&name))).await?;
        }
        Command::SetAbout(about) => {
            client.profile().set_status_text(&about).await.map_err(|_| "Your about text was not changed.")?;
            shared.store(move |store| store.set_profile(&own, None, Some(&about))).await?;
        }
        Command::SetPicture(picture) => {
            client.profile().set_profile_picture(picture).await.map_err(|_| "Your photo was not changed.")?;
            refresh_own_picture(shared, own).await?;
        }
        Command::RemovePicture => {
            client.profile().remove_profile_picture().await.map_err(|_| "Your photo was not removed.")?;
            refresh_own_picture(shared, own).await?;
        }
        Command::Find { query } => return find(shared, client, &query).await,
        _ => {}
    }
    if let Some(jid) = account {
        load_profile(shared, client, jid.clone(), &jid).await?;
    }
    shared.changed();
    Ok(())
}

async fn refresh_own_picture(shared: &Shared, own: String) -> Result<(), String> {
    let jid = own.clone();
    shared.store(move |store| store.expire_picture(&own)).await?;
    (shared.notify)(Update::Face { jid });
    Ok(())
}

/// Gets the about text, username and full-size picture. Parts someone keeps
/// private simply stay empty.
async fn load_profile(shared: &Shared, client: &Client, address: String, own: &str) -> Result<(), String> {
    let jid = address.parse::<Jid>().map_err(|_| "This profile could not be opened.")?;
    let is_own = address == own;
    if !jid.is_group()
        && let Ok(found) = client.contacts().get_user_info(std::slice::from_ref(&jid)).await
        && let Some(info) = found.into_values().next()
    {
        let aliases: Vec<_> = [&info.lid, &info.pn_jid]
            .into_iter()
            .flatten()
            .filter_map(|other| convert::alias(&jid, other))
            .collect();
        let mut username = info.username.map(|name| name.to_string());
        if is_own && let Ok(mine) = client.mex().get_username().await {
            username = mine.and_then(|mine| mine.username);
        }
        let (owner, about) = (address.clone(), info.status);
        shared
            .store(move |store| {
                store.learn_aliases(&aliases)?;
                let username = username.unwrap_or_default();
                store.set_profile(&owner, Some(&username), Some(about.as_deref().unwrap_or_default()))
            })
            .await?;
    }
    if is_own {
        let (owner, name) = (address.clone(), client.push_name());
        if !name.is_empty() {
            shared.store(move |store| store.set_contact(&owner, None, Some(&name))).await?;
        }
    }
    let picture = full_picture(shared, client, &jid).await;
    (shared.notify)(Update::Profile { jid: address, picture, own: is_own });
    Ok(())
}

async fn full_picture(shared: &Shared, client: &Client, jid: &Jid) -> Option<String> {
    let target = match jid.is_group() {
        true => ProfilePictureTarget::Group(jid),
        false => ProfilePictureTarget::Contact(jid),
    };
    let request = ProfilePictureRequest::new(target, ProfilePictureType::Full);
    let found = client.pictures().lookup(request).await.ok()?.into_found()?;
    // Named by picture, so a changed one gets a new file.
    let name: String = found.id.chars().filter(char::is_ascii_alphanumeric).collect();
    let owner: String = jid.user.chars().filter(char::is_ascii_alphanumeric).collect();
    let path = shared.media.join(format!("profile-{owner}-{name}.jpg"));
    if !path.exists() {
        let response = client.http_client().execute(HttpRequest::get(found.url)).await.ok()?;
        if response.status_code != 200 {
            return None;
        }
        let (folder, file) = (shared.media.clone(), path.clone());
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(folder)?;
            std::fs::write(file, response.body)
        })
        .await
        .ok()?
        .ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

/// Finds one person by username or number, only when asked to.
async fn find(shared: &Shared, client: &Client, query: &str) -> Result<(), String> {
    let failed = "WhatsApp could not be asked. Try again in a moment.";
    let nobody = format!("Nobody on WhatsApp was found for {query}.");
    let (jid, other, username) = if let Some(name) = query.trim().strip_prefix('@') {
        let mut parts = name.split_whitespace();
        let (name, key) = (parts.next().unwrap_or_default(), parts.next());
        match client.contacts().find_by_username(name, key).await.map_err(|_| failed)? {
            UsernameLookup::Found(user) => (user.jid, user.pn_jid, Some(name.to_owned())),
            UsernameLookup::KeyRequired { .. } => {
                return Err(format!("@{name} uses a username key. Ask them for it, then search for: @{name} key"));
            }
            _ => return Err(nobody),
        }
    } else {
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        // "00" is how many people dial the "+" of an international number.
        let number = digits.strip_prefix("00").unwrap_or(&digits);
        let jid = format!("{number}@s.whatsapp.net").parse::<Jid>().map_err(|_| nobody.clone())?;
        let found = client.contacts().is_on_whatsapp(&[jid]).await.map_err(|_| failed)?;
        match found.into_iter().find(|result| result.is_registered) {
            Some(result) => (result.jid, result.lid, result.username.map(|name| name.to_string())),
            None => return Err(format!("{nobody} Include the country code, like +966.")),
        }
    };
    let aliases: Vec<_> = other.iter().filter_map(|other| convert::alias(&jid, other)).collect();
    let jid = jid.to_non_ad_string();
    let owner = jid.clone();
    shared
        .store(move |store| {
            store.learn_aliases(&aliases)?;
            store.set_profile(&owner, username.as_deref(), None)
        })
        .await?;
    (shared.notify)(Update::Found { jid });
    Ok(())
}

/// How long an upload is trusted to be still there. WhatsApp keeps them for
/// about a month.
const REUSED: i64 = 14 * 24 * 60 * 60;

async fn send_sticker(
    shared: &Shared,
    client: &Client,
    chat_id: i64,
    sticker: Sticker,
    reply_to: Option<Reply>,
) -> Result<(), String> {
    let (payload, path) = match sticker {
        Sticker::New { path } => {
            let moves = std::fs::read(&path).is_ok_and(|file| crate::sticker::moves(&file));
            (convert::sticker(moves), Some(path))
        }
        Sticker::Again { message_id } => {
            let target = shared.store(move |store| store.target(message_id)).await?;
            let again = target.payload.as_deref().and_then(convert::decode).as_ref().and_then(convert::sticker_again);
            let mut again = again.ok_or("This sticker can no longer be sent.")?;
            let mut path = target.file.map(PathBuf::from).filter(|file| file.exists());
            // The phone renews its favourites, and notes when.
            let renewed = if target.chat == store::stickers::CHAT { target.time } else { 0 };
            if convert::uploaded(&again).max(renewed) < now() - REUSED {
                // WhatsApp may have dropped it: it is uploaded again from here.
                if path.is_none() {
                    path = Some(fetch(shared, client, message_id, Gone::AskPhone).await?);
                }
                files::without_upload(&mut again);
            }
            (again, path)
        }
    };
    let (thumb, media) = convert::details(&payload);
    let message = NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: client.generate_message_id().to_string(),
        time: now(),
        outgoing: true,
        kind: Kind::Sticker,
        payload: Some(payload.encode_to_vec()),
        file: path.map(|path| path.to_string_lossy().into_owned()),
        thumb,
        media,
        quote: quoted(shared, reply_to).await,
        ..Default::default()
    };
    queue(shared, message).await;
    Ok(())
}

async fn forward(shared: &Shared, client: &Client, message_id: i64, chats: Vec<i64>, plain: bool) -> Result<(), String> {
    let kind = shared.store(move |store| store.target(message_id)).await?.kind;
    let mut fresh = None;
    if matches!(kind, Kind::Photo | Kind::Voice | Kind::Audio | Kind::Video | Kind::File | Kind::Sticker) {
        // The file is uploaded again from here, so it must be here.
        fetch(shared, client, message_id, Gone::AskPhone).await?;
        let target = shared.store(move |store| store.target(message_id)).await?;
        if let Some(mut message) = target.payload.as_deref().and_then(convert::decode) {
            files::without_upload(&mut message);
            fresh = Some(message.encode_to_vec());
        }
    }
    if plain && kind != Kind::Text {
        let target = shared.store(move |store| store.target(message_id)).await?;
        let kept = fresh.as_deref().or(target.payload.as_deref()).and_then(convert::decode);
        fresh = kept.map(|message| {
            let mut message = convert::as_new(&message);
            if matches!(kind, Kind::Poll | Kind::Event) {
                convert::new_secret(&mut message);
            }
            message.encode_to_vec()
        });
    }
    let to: Vec<_> = chats.into_iter().map(|chat| (chat, client.generate_message_id().to_string())).collect();
    shared.store(move |store| store.forward(message_id, &to, now(), fresh, !plain)).await?;
    shared.changed();
    shared.outbox.notify_one();
    Ok(())
}

async fn queue_status(
    shared: &Shared,
    client: &Client,
    post: Post,
    audience: store::statuses::Audience,
    people: Vec<String>,
) -> Result<(), String> {
    let base = NewMessage {
        chat_id: shared.store(|store| store.status_chat()).await?,
        sender: "me".into(),
        remote_id: client.generate_message_id().to_string(),
        time: now(),
        outgoing: true,
        ..Default::default()
    };
    let message = match post {
        Post::Text { text, tint } => NewMessage { text, media: Media { tint, ..Default::default() }, ..base },
        Post::Photo(photo) => NewMessage {
            kind: Kind::Photo,
            text: photo.caption.clone(),
            payload: Some(convert::photo(&photo).encode_to_vec()),
            file: Some(photo.path.to_string_lossy().into_owned()),
            media: Media { width: photo.width, height: photo.height, ..Default::default() },
            thumb: Some(photo.preview),
            ..base
        },
        Post::Video(video) => NewMessage {
            kind: Kind::Video,
            text: video.caption.clone(),
            payload: Some(convert::video(&video).encode_to_vec()),
            file: Some(video.path.to_string_lossy().into_owned()),
            media: Media {
                seconds: video.seconds,
                width: video.width,
                height: video.height,
                size: video.size,
                ..Default::default()
            },
            thumb: Some(video.preview),
            ..base
        },
    };
    shared.store(move |store| store.queue_status(&message, audience, &people)).await?;
    shared.changed();
    shared.outbox.notify_one();
    Ok(())
}

async fn quoted(shared: &Shared, reply: Option<Reply>) -> Option<store::Quote> {
    let Reply { message_id, part } = reply?;
    let quote = shared.store(move |store| store.quote_of(message_id)).await.ok()?;
    Some(match part {
        Some(text) => store::Quote { text, ..quote },
        None => quote,
    })
}

/// Reacts, edits or deletes. The change is kept here only once WhatsApp has
/// taken it, so this screen never shows something others do not see.
async fn change_message(shared: &Shared, client: &Client, command: Command) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let id = match &command {
        Command::React { message_id, .. }
        | Command::Edit { message_id, .. }
        | Command::Star { message_id, .. }
        | Command::Pin { message_id, .. }
        | Command::Revoke { message_id } => *message_id,
        _ => return Ok(()),
    };
    let target = shared.store(move |store| store.target(id)).await?;
    let lost = "This message can no longer be changed.";
    let chat = target.chat.parse::<Jid>().map_err(|_| lost)?;
    let sender = if target.outgoing { None } else { target.sender.parse::<Jid>().ok() };
    let remote_id = MessageId::try_from(target.remote_id.clone()).map_err(|_| lost)?;
    let place = || MessageRef::new(&chat, remote_id.clone(), sender.as_ref(), target.outgoing).map_err(|_| lost);
    let Target { chat: address, remote_id: stored_id, .. } = target.clone();
    match command {
        Command::React { emoji, .. } => {
            client.send_reaction(&place()?, &emoji).await.map_err(|_| "The reaction was not sent.")?;
            shared.store(move |store| store.react(&address, &stored_id, "me", &emoji, now())).await?;
        }
        Command::Edit { text, .. } => {
            let request = EditRequest::new(place()?, wa::Message::text(text.clone()));
            client.edit_message(request).await.map_err(|_| "The edit was not sent.")?;
            shared.store(move |store| store.edit(&address, &stored_id, "me", &text)).await?;
        }
        Command::Star { on, .. } => {
            let (place, chats) = (place()?, client.chat_actions());
            let done = if on { chats.star_message(&place).await } else { chats.unstar_message(&place).await };
            done.map_err(|_| "WhatsApp did not take the star. Try again.")?;
            shared.store(move |store| store.star(&address, &stored_id, on)).await?;
        }
        Command::Pin { seconds, .. } => {
            let place = place()?;
            let done = match seconds {
                0 => client.unpin_message(&place).await,
                86_400 => client.pin_message(&place, PinDuration::Hours24).await,
                2_592_000 => client.pin_message(&place, PinDuration::Days30).await,
                _ => client.pin_message(&place, PinDuration::Days7).await,
            };
            done.map_err(|_| "This was not changed. In some groups only admins can pin.")?;
            let until = now() + i64::from(seconds);
            shared.store(move |store| store.pin_message(&address, &stored_id, seconds > 0, until)).await?;
        }
        Command::Revoke { .. } => {
            if chat.is_status_broadcast() {
                let to = shared.store(move |store| store.status_audience(id)).await?;
                // One posted from the phone, whose audience is not known here.
                let to = to.ok_or("Delete this status on your phone, where it was posted.")?;
                statuses::revoke(client, remote_id.clone(), to).await?;
            } else {
                client.revoke_message(&place()?).await.map_err(|_| "The message was not deleted.")?;
            }
            shared.store(move |store| store.revoke(&address, &stored_id, "me")).await?;
        }
        _ => {}
    }
    Ok(())
}

async fn report(shared: &Shared, client: &Client, message_id: i64) -> Result<(), String> {
    let target = shared.store(move |store| store.target(message_id)).await?;
    let refused = "The admins of this group take no reports.";
    let chat: Jid = target.chat.parse().map_err(|_| refused)?;
    client.groups().report_messages_to_admins(&chat, &[target.remote_id]).await.map_err(|_| refused)?;
    (shared.notify)(Update::Notice("The admins were told about this message.".into()));
    Ok(())
}

fn apply(store: &mut Store, changes: &[convert::Change]) -> store::Result<()> {
    use convert::Change::*;
    for change in changes {
        match change {
            React { chat, remote_id, sender, emoji, time } => store.react(chat, remote_id, sender, emoji, *time)?,
            Pin { chat, remote_id, until } => store.pin_message(chat, remote_id, *until > 0, *until)?,
            Lasts { chat, seconds } => store.set_lasts(chat, *seconds)?,
            Reshare { remote_id, sender, time } => store.note_reshare(remote_id, sender, *time)?,
            Edit { chat, remote_id, sender, text } => drop(store.edit(chat, remote_id, sender, text)?),
            Revoke { chat, remote_id, sender } => drop(store.revoke(chat, remote_id, sender)?),
        }
    }
    Ok(())
}

/// Queues something that has no file.
async fn send_part(shared: &Shared, client: &Client, chat_id: i64, kind: Kind, part: wa::Message) {
    let message = NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: client.generate_message_id().to_string(),
        time: now(),
        outgoing: true,
        kind,
        text: convert::words(&part),
        media: convert::details(&part).1,
        payload: Some(part.encode_to_vec()),
        ..Default::default()
    };
    queue(shared, message).await;
}

async fn queue(shared: &Shared, mut message: NewMessage) {
    let queued = shared.store(move |store| {
        // Yours disappear like everyone else's in the chat.
        message.media.lasts = store.lasts(message.chat_id)?;
        store.queue_outgoing(&message)
    });
    match queued.await {
        Ok(_) => {
            shared.changed();
            shared.outbox.notify_one();
        }
        Err(reason) => (shared.notify)(Update::Notice(format!("The message was not saved: {reason}"))),
    }
}

const PHONE_SILENT: &str = "Your phone did not answer. Open WhatsApp on it and try again.";

/// What to do when WhatsApp no longer has a file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gone {
    Accept,
    /// The phone is asked for it, and the user told, as it takes a moment.
    AskPhone,
    AskQuietly,
}

/// Downloads a message's file, once; later calls return the same file.
async fn fetch(shared: &Shared, client: &Client, message_id: i64, gone_then: Gone) -> Result<PathBuf, String> {
    let target = shared.store(move |store| store.target(message_id)).await?;
    if let Some(file) = target.file.clone().map(PathBuf::from).filter(|file| file.exists()) {
        return Ok(file);
    }
    let gone = "This file is no longer available on WhatsApp.";
    let message = target.payload.as_deref().and_then(convert::decode).ok_or(gone)?;
    let extension = if message.document_message.is_set() {
        let name = convert::details(&message).1.name;
        // The name comes last, so Windows still knows what kind of file it is.
        format!("-{name}")
    } else if message.audio_message.is_set() {
        ".ogg".into()
    } else if message.image_message.is_set() {
        ".jpg".into()
    } else if message.sticker_message.is_set() {
        ".webp".into()
    } else {
        ".mp4".into()
    };
    let mut path = shared.media.join(format!("{message_id}{extension}"));
    let is_shown = matches!(target.kind, Kind::Photo | Kind::Video | Kind::Audio | Kind::Voice | Kind::File);
    if is_shown && target.kind != Kind::Voice {
        // Stickers and voice notes are of no use outside.
        let folder = shared.store(|store| store.setting(SAVE_FOLDER)).await?.filter(|folder| !folder.is_empty());
        if let Some(folder) = folder {
            let name = extension.strip_prefix('-').unwrap_or_default();
            path = saved_path(&PathBuf::from(folder), target.kind, name, target.time, message_id);
        }
    }
    if let Ok(mut stopped) = shared.stopped.lock() {
        stopped.remove(&message_id);
    }
    let total = convert::details(&message).1.size;
    let meter = || {
        let (notify, stopped) = (shared.notify.clone(), shared.stopped.clone());
        is_shown.then_some(files::Meter { message_id, up: false, total, notify, stopped })
    };
    if let Err(reason) = files::download(client, &message, &path, meter()).await {
        if reason == files::STOPPED {
            return Err(reason);
        }
        if gone_then == Gone::Accept {
            return Err(reason);
        }
        if gone_then == Gone::AskPhone {
            (shared.notify)(Update::Notice("Asking your phone for this older file. Keep it connected…".into()));
        }
        let message = upload_again(shared, client, &target, message).await?;
        files::download(client, &message, &path, meter()).await?;
        let payload = message.encode_to_vec();
        let _ = shared.store(move |store| store.set_payload(message_id, &payload)).await;
    }
    let stored = path.to_string_lossy().into_owned();
    shared.store(move |store| store.set_file(message_id, &stored)).await?;
    Ok(path)
}

/// The place of a download in a folder the user looks into: named for people,
/// and never over a file that is there.
fn saved_path(folder: &std::path::Path, kind: Kind, name: &str, time: i64, message_id: i64) -> PathBuf {
    let when = crate::ui::clock::local(time);
    let ((year, month, day), minute) = (when.date(), when.minute_of_day());
    let ending = match kind {
        Kind::Photo => "jpg",
        Kind::Video => "mp4",
        _ => "ogg",
    };
    let name = match name {
        "" => format!("WhatsApp {year}-{month:02}-{day:02} {:02}.{:02} {message_id}.{ending}", minute / 60, minute % 60),
        name => name.to_owned(),
    };
    let path = folder.join(&name);
    if !path.exists() {
        return path;
    }
    let (stem, ending) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(stem, ending)| (stem, format!(".{ending}")));
    folder.join(format!("{stem} ({message_id}){ending}"))
}

/// WhatsApp keeps files for some weeks only. The phone still has older ones
/// and can upload them again.
async fn upload_again(
    shared: &Shared,
    client: &Client,
    target: &Target,
    mut message: wa::Message,
) -> Result<wa::Message, String> {
    let gone = "This file is no longer on WhatsApp, and your phone does not have it either.";
    let media_key = files::media_key(&message).ok_or(gone)?;
    let chat = target.chat.parse::<Jid>().map_err(|_| gone)?;
    let sender = if target.outgoing { None } else { target.sender.parse::<Jid>().ok() };
    let remote_id = MessageId::try_from(target.remote_id.clone()).map_err(|_| gone)?;
    let place = MessageRef::new(&chat, remote_id, sender.as_ref(), target.outgoing).map_err(|_| gone)?;
    let answer = client.media_reupload().request(&MediaReuploadRequest { target: place, media_key: &media_key }).await;
    shared.diary.note(format_args!("phone asked for an old file, found: {}", matches!(answer, Ok(MediaRetryResult::Success { .. }))));
    match answer {
        Ok(MediaRetryResult::Success { direct_path, .. }) => {
            files::moved(&mut message, direct_path);
            Ok(message)
        }
        Ok(_) => Err(gone.into()),
        Err(_) => Err(PHONE_SILENT.into()),
    }
}

/// Gets a message that may be seen once. Its sender learns that it was
/// opened, and nothing but the file shown now is kept.
async fn open_once(shared: &Shared, client: &Client, message_id: i64) -> Result<PathBuf, String> {
    let target = shared.store(move |store| store.target(message_id)).await?;
    let gone = "This can no longer be opened.";
    let message = target.payload.as_deref().and_then(convert::decode).ok_or(gone)?;
    let ending = if message.image_message.is_set() {
        "jpg"
    } else if message.audio_message.is_set() {
        "ogg"
    } else {
        "mp4"
    };
    let path = shared.media.join(format!("{}{message_id}.{ending}", crate::link::ONCE_FILE));
    files::download(client, &message, &path, None).await?;
    shared.store(move |store| store.seen_once(message_id)).await?;
    if let (Ok(chat), Ok(remote_id)) = (target.chat.parse::<Jid>(), MessageId::try_from(target.remote_id)) {
        let sender = target.sender.parse::<Jid>().ok();
        if let Ok(place) = MessageRef::new(&chat, remote_id, sender.as_ref(), false)
            && client.mark_message_played(&place).await.is_err()
        {
            shared.diary.note(format_args!("the sender was not told a message was opened"));
        }
    }
    Ok(path)
}

async fn fetch_sound(shared: &Shared, client: &Client, message_id: i64) -> Result<PathBuf, String> {
    let path = shared.media.join(format!("{message_id}-sound.ogg"));
    if path.exists() {
        return Ok(path);
    }
    let target = shared.store(move |store| store.target(message_id)).await?;
    let message = target.payload.as_deref().and_then(convert::decode).as_ref().and_then(convert::sticker_sound);
    files::download(client, &message.ok_or("This sticker has no sound.")?, &path, None).await?;
    Ok(path)
}

/// Fetches the pictures of favourites, a few at a time, so the tray is full
/// when it is opened.
async fn fetch_favorites(shared: Arc<Shared>, client: Arc<Client>) {
    let wanted = shared.store(|store| store.favorites_to_fetch()).await.unwrap_or_default();
    let (count, mut got) = (wanted.len(), 0);
    for some in wanted.chunks(4) {
        let mut tasks = tokio::task::JoinSet::new();
        for id in some.iter().copied() {
            let (shared, client) = (shared.clone(), client.clone());
            tasks.spawn(async move {
                let path = fetch(&shared, &client, id, Gone::Accept).await.ok()?;
                (shared.notify)(Update::File { message_id: id, path });
                Some(())
            });
        }
        while let Some(done) = tasks.join_next().await {
            got += usize::from(matches!(done, Ok(Some(()))));
        }
        if !client.is_logged_in() {
            break;
        }
    }
    if count > 0 {
        shared.diary.note(format_args!("favourite stickers fetched: {got} of {count}"));
    }
    // WhatsApp drops old ones. Where the same sticker is in a chat, the phone
    // can bring it back; one at a time, and not for long if it is away.
    let left = shared.store(|store| store.favorites_to_fetch()).await.unwrap_or_default();
    let (mut back, mut silent, mut failed) = (0, 0, 0);
    for id in left {
        if silent == 4 || !client.is_logged_in() {
            break;
        }
        let Ok(Some(copy)) = shared.store(move |store| store.sent_copy(id)).await else { continue };
        match fetch(&shared, &client, copy, Gone::AskQuietly).await {
            Ok(path) => {
                (back, silent) = (back + 1, 0);
                let kept = path.to_string_lossy().into_owned();
                let _ = shared.store(move |store| store.set_file(id, &kept)).await;
                (shared.notify)(Update::File { message_id: id, path });
            }
            // One it does not have says nothing about the next.
            Err(reason) if reason == PHONE_SILENT => silent += 1,
            Err(_) => failed += 1,
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if back + silent + failed > 0 {
        shared.diary.note(format_args!("favourite stickers brought back by the phone: {back}, not: {failed}, no answer: {silent}"));
    }
}

/// Favourites chosen before RustyWhats listened for them, once.
async fn load_favorites(shared: &Shared, client: &Client) {
    let known = shared.store(|store| store.setting("favorites_loaded")).await;
    if !matches!(known, Ok(None)) {
        return;
    }
    let done = client.resync_app_state([WAPatchName::RegularLow], AppStateResyncMode::Snapshot).await;
    shared.diary.note(format_args!("favourite stickers asked for: {}", done.is_ok()));
    if done.is_ok() {
        let _ = shared.store(|store| store.set_setting("favorites_loaded", "1")).await;
    }
}

/// Builds what is sent, uploading the file first if that is still to be done.
/// The upload is saved, so a retry does not repeat it.
async fn prepare(shared: &Shared, client: &Client, id: i64) -> Result<wa::Message, Unsent> {
    let target = shared.store(move |store| store.target(id)).await.map_err(|_| Unsent::Later)?;
    let (text, mentions) = group_mentions(client, &target).await;
    let asked = target.quote.as_ref().map(|quote| quote.remote_id.clone());
    let of_status = match asked {
        Some(asked) => shared.store(move |store| store.is_status(&asked)).await.unwrap_or(false),
        None => false,
    };
    let quote = |message: wa::Message| match &target.quote {
        _ if target.forwarded => convert::as_forward(&message),
        Some(quote) if of_status => convert::as_status_reply(message, quote, &quote.sender),
        Some(quote) => {
            let own = client.pn().map(|jid| jid.to_non_ad_string()).unwrap_or_default();
            let author = if quote.sender == "me" { own } else { quote.sender.clone() };
            convert::with_context(message, Some((quote, &author)), &mentions)
        }
        None => convert::with_context(message, None, &mentions),
    };
    if target.kind == Kind::Text {
        let known = shared.store(move |store| Ok((store.media(id)?, store.thumb(id)?))).await;
        return Ok(quote(match known {
            Ok((media, _)) if media.tint != 0 => convert::text_status(text, media.tint),
            Ok((media, thumb)) if !media.title.is_empty() => convert::text_with_card(text, &media, thumb),
            _ => wa::Message::text(text),
        }));
    }
    let mut message = target.payload.as_deref().and_then(convert::decode).ok_or(Unsent::Never)?;
    if matches!(target.kind, Kind::Poll | Kind::Event) {
        let mut message = quote(message);
        if target.forwarded {
            // A copy is a poll or event of its own, with its own secret for votes.
            convert::new_secret(&mut message);
            let payload = message.encode_to_vec();
            let _ = shared.store(move |store| store.set_payload(id, &payload)).await;
        }
        return Ok(message);
    }
    if matches!(target.kind, Kind::Contact | Kind::Location) || files::is_uploaded(&message) {
        return Ok(quote(message));
    }
    let kind = files::kind(&message).ok_or(Unsent::Never)?;
    let path = target.file.clone().ok_or(Unsent::Never)?;
    if target.kind == Kind::Voice {
        let path = path.clone();
        let _ = tokio::task::spawn_blocking(move || files::repair_voice(path.as_ref())).await;
    }
    let (notify, stopped) = (shared.notify.clone(), shared.stopped.clone());
    let meter = files::Meter { message_id: id, up: true, total: 0, notify, stopped };
    let upload = files::upload(client, path.into(), kind, &shared.media, meter).await;
    let problem = match &upload {
        Ok(_) => None,
        Err(Problem::Later) => Some("Not sent yet. It will be tried again."),
        Err(Problem::Never) => Some("Not sent"),
    };
    (shared.notify)(Update::MoveEnded { message_id: id, problem: problem.map(str::to_owned) });
    let upload = upload.map_err(|problem| match problem {
        Problem::Later => Unsent::Later,
        Problem::Never => Unsent::Never,
    })?;
    let hash = convert::hex(&upload.file_sha256);
    files::set_upload(&mut message, upload);
    if target.kind == Kind::Sticker {
        // Lets a sticker made here be offered again.
        let _ = shared.store(move |store| store.set_hash(id, &hash)).await;
    }
    let payload = message.encode_to_vec();
    let _ = shared.store(move |store| store.set_payload(id, &payload)).await;
    Ok(quote(message))
}

/// Some groups know their members by private id only. There a mention must
/// use that id, in the text as well, or nobody is notified.
async fn group_mentions(client: &Client, target: &Target) -> (String, Vec<String>) {
    let (mut text, mut mentions) = (target.text.clone(), target.mentions.clone());
    let Ok(chat) = target.chat.parse::<Jid>() else { return (text, mentions) };
    if mentions.is_empty() || !chat.is_group() {
        return (text, mentions);
    }
    let private = client.groups().routing_info(&chat).await.is_ok_and(|group| group.addressing_mode == AddressingMode::Lid);
    if private {
        for mention in &mut mentions {
            let Ok(jid) = mention.parse::<Jid>() else { continue };
            if jid.is_pn() && let Ok(Some(entry)) = client.get_lid_pn_entry(&jid).await {
                text = text.replace(&format!("@{}", jid.user), &format!("@{}", entry.lid));
                *mention = format!("{}@lid", entry.lid);
            }
        }
    }
    (text, mentions)
}

enum Unsent {
    Later,
    Never,
}

/// Fills in previews and lengths for media received before they were kept.
async fn complete_media(shared: Arc<Shared>) {
    let done = shared.store(|store| store.setting("media_details")).await;
    // The number grows whenever more details are kept.
    if !matches!(&done, Ok(version) if version.as_deref() != Some("5")) {
        return;
    }
    let mut after = 0;
    loop {
        let Ok(items) = shared.store(move |store| store.media_after(after, 200)).await else { return };
        let Some(last) = items.last() else { break };
        after = last.0;
        let details: Vec<_> = items
            .iter()
            .filter_map(|(id, payload)| {
                let (thumb, media) = convert::details(&convert::decode(payload)?);
                Some((*id, thumb, media))
            })
            .collect();
        let texts: Vec<_> = items
            .iter()
            .filter_map(|(id, payload)| Some((*id, convert::words(convert::decode(payload)?.get_base_message()))))
            .filter(|(_, text)| !text.is_empty())
            .collect();
        if shared.store(move |store| store.set_texts(&texts)).await.is_err() {
            return;
        }
        if shared.store(move |store| store.set_media(&details)).await.is_err() {
            return;
        }
    }
    let _ = shared.store(|store| store.set_setting("media_details", "5")).await;
    shared.changed();
}

fn by_sender(messages: &[store::sync::Unread]) -> Vec<(&str, Vec<&str>)> {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for message in messages {
        match groups.iter_mut().find(|(sender, _)| *sender == message.sender) {
            Some((_, ids)) => ids.push(&message.remote_id),
            None => groups.push((&message.sender, vec![&message.remote_id])),
        }
    }
    groups
}

async fn announce(shared: &Shared, client: &Client) {
    let presence = client.presence();
    let result = match shared.active.load(Ordering::Relaxed) {
        true => presence.set_available().await,
        false => presence.set_unavailable().await,
    };
    if result.is_err() {
        shared.diary.note(format_args!("presence not sent"));
    }
}

/// Removes the login keys of an unlinked session. Chats stay until a different
/// account is linked.
async fn delete_session(folder: &Path) -> bool {
    for _ in 0..20 {
        let left = ["session.db", "session.db-wal", "session.db-shm"].into_iter().any(|name| {
            let path = folder.join(name);
            std::fs::remove_file(&path).is_err() && path.exists()
        });
        if !left {
            return true;
        }
        // The library may still be closing the file.
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    false
}

/// Sends whatever is due: when asked, and every few seconds for retries.
async fn send_queued(shared: Arc<Shared>, client: Arc<Client>) {
    loop {
        let _ = tokio::time::timeout(Duration::from_secs(5), shared.outbox.notified()).await;
        later::tick(&shared, &client).await;
        if !client.is_logged_in() {
            continue;
        }
        let Ok(due) = shared.store(|store| store.due_outgoing(now(), 20)).await else { continue };
        for message in due {
            let id = message.id;
            let chat_id = message.chat_id;
            // Counted first: a crash while sending then waits before retrying.
            let jid = shared
                .store(move |store| {
                    store.retry_later(id, now())?;
                    store.chat_jid(chat_id)
                })
                .await;
            let (Ok(Ok(chat)), Ok(remote_id)) =
                (jid.map(|jid| jid.parse::<Jid>()), MessageId::try_from(message.remote_id))
            else {
                continue;
            };
            let content = match prepare(&shared, &client, id).await {
                Ok(content) => content,
                Err(Unsent::Later) => {
                    shared.diary.note(format_args!("upload failed, will retry"));
                    continue;
                }
                Err(Unsent::Never) => {
                    shared.diary.note(format_args!("message has no file to send"));
                    let _ = shared.store(move |store| store.mark_failed(id)).await;
                    shared.changed();
                    continue;
                }
            };
            if chat.is_status_broadcast() {
                let to = shared.store(move |store| store.status_audience(id)).await;
                let sent = match to {
                    Ok(Some(to)) => statuses::post(&client, content, remote_id, to).await,
                    _ => Err(false),
                };
                if let Err(again) = sent {
                    shared.diary.note(format_args!("status not sent, again: {again}"));
                    if !again {
                        let _ = shared.store(move |store| store.mark_failed(id)).await;
                        shared.changed();
                    }
                }
                continue;
            }
            let mut options = SendOptions::default().with_message_id(remote_id);
            if message.expires > 0 {
                options = options.with_ephemeral_expiration((message.expires - message.time).max(0) as u32);
            }
            let request = SendRequest::new(&chat, content).with_options(options);
            match client.send(request).await {
                // The tick appears when the server confirms it, in `handle`.
                Ok(_) => {}
                Err(SendError::InvalidRequest(_) | SendError::NoRecipientDevice(_)) => {
                    shared.diary.note(format_args!("message refused before sending"));
                    let _ = shared.store(move |store| store.mark_failed(id)).await;
                    shared.changed();
                }
                Err(_) => shared.diary.note(format_args!("send failed, will retry")),
            }
        }
    }
}

struct Saver(Arc<Shared>);

#[async_trait]
impl InboundDurabilityHook for Saver {
    /// WhatsApp is told a message arrived only after this returns `Ok`.
    async fn on_messages(&self, client: Arc<Client>, batch: &[InboundMessage]) -> HookResult<()> {
        let own = self.0.own();
        let aliases: Vec<_> =
            batch.iter().flat_map(|item| convert::source_aliases(&item.info.source)).collect();
        let mut messages: Vec<_> = batch.iter().filter_map(|item| convert::live_message(item, &own)).collect();
        let changes: Vec<_> = batch.iter().filter_map(convert::live_change).collect();
        let sealed: Vec<_> = batch.iter().filter_map(later::sealed).collect();
        let has_votes = batch.iter().any(polls::is_vote);
        if aliases.is_empty() && messages.is_empty() && changes.is_empty() && sealed.is_empty() && !has_votes {
            return Ok(());
        }
        let votes = polls::votes(&self.0, &client, batch).await;
        let news = self
            .0
            .store(move |store| {
                store.learn_aliases(&aliases)?;
                for message in &mut messages {
                    // A comment only says which message it is about.
                    if let Some(quote) = message.quote.as_mut().filter(|quote| quote.text.is_empty())
                        && let Some(found) = store.quote_remote(&message.chat, &quote.remote_id)?
                    {
                        *quote = found;
                    }
                }
                let mut news = store.save_with_news(&messages, now())?;
                for change in &changes {
                    // Asked before it is kept, to tell a new one from one repeated.
                    if let convert::Change::React { chat, remote_id, sender, emoji, time } = change {
                        news.extend(store.reaction_news(chat, remote_id, sender, emoji, *time, now())?);
                    }
                }
                for message in messages.iter().filter(|message| message.media.lasts > 0) {
                    // It was turned on where RustyWhats was not told.
                    store.set_lasts(&message.chat, message.media.lasts)?;
                }
                apply(store, &changes)?;
                for vote in &votes {
                    store.vote(&vote.chat, &vote.poll, &vote.voter, &vote.choices, vote.time)?;
                }
                for (reveal_id, message, key) in &sealed {
                    store.keep_sealed(reveal_id, message, key.as_deref())?;
                }
                Ok(news)
            })
            .await?;
        if !news.is_empty() {
            (self.0.notify)(Update::News(news));
        }
        self.0.changed();
        Ok(())
    }
}

#[async_trait]
impl HistorySyncDurabilityHook for Saver {
    async fn on_notification(
        &self,
        _: &HistorySyncKey,
        _: &HistorySyncMetadata<'_>,
        _: &[u8],
    ) -> HookResult<()> {
        Ok(())
    }

    async fn on_compressed_chunk(
        &self,
        _: &HistorySyncKey,
        _: &HistorySyncMetadata<'_>,
        compressed: &[u8],
    ) -> HookResult<()> {
        let data = compressed.to_vec();
        self.0.store(move |store| store.keep_history_part(&data)).await?;
        self.0.history.notify_one();
        Ok(())
    }
}

/// Works through stored history parts, including any left by a crash.
async fn read_history(shared: Arc<Shared>) {
    loop {
        while let Ok(Some((id, data))) = shared.store(|store| store.next_history_part()).await {
            let reader = shared.clone();
            let read = tokio::task::spawn_blocking(move || read_part(&reader, &data)).await;
            match read {
                Ok(Ok((chats, messages, progress))) => {
                    shared.diary.note(format_args!("history part: {chats} chats, {messages} messages"));
                    (shared.notify)(Update::History(progress));
                }
                // Reading it again would fail the same way.
                Ok(Err(_)) | Err(_) => shared.diary.note(format_args!("history part unreadable, skipped")),
            }
            if shared.store(move |store| store.finish_history_part(id)).await.is_err() {
                break;
            }
            shared.changed();
        }
        shared.names.notify_one();
        shared.history.notified().await;
    }
}

/// Reads one conversation at a time, so memory stays small.
fn read_part(shared: &Shared, data: &[u8]) -> Result<(usize, usize, Option<u32>), String> {
    let wait = tokio::runtime::Handle::current();
    let own = shared.own();
    let mut stream = HistorySyncStream::new(data, LARGEST_HISTORY);
    let (mut chats, mut saved) = (0, 0);
    while let Some(conversation) = stream.next_conversation().map_err(|error| error.to_string())? {
        let Some(history) = convert::history(conversation, &own) else { continue };
        saved += wait.block_on(shared.store(move |store| {
            store.learn_aliases(history.alias.as_slice())?;
            let saved =
                store.save_history(&history.chat, history.is_group, &history.state, &history.messages)?;
            apply(store, &history.reactions)?;
            for remote_id in &history.starred {
                store.star(&history.chat, remote_id, true)?;
            }
            if history.lasts > 0 {
                store.set_lasts(&history.chat, history.lasts)?;
            }
            for (remote_id, person, times) in &history.receipts {
                store.note_receipts(&history.chat, std::slice::from_ref(remote_id), person, *times)?;
            }
            Ok(saved)
        }))?;
        chats += 1;
        if chats % 25 == 0 {
            shared.changed();
        }
    }
    let rest = stream.remainder().map_err(|error| error.to_string())?;
    let aliases: Vec<_> = rest
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|pair| convert::alias_from_text(pair.lid_jid.as_deref(), pair.pn_jid.as_deref()))
        .collect();
    let names: Vec<_> =
        rest.pushnames.into_iter().filter_map(|entry| Some((entry.id?, entry.pushname?))).collect();
    wait.block_on(shared.store(move |store| {
        store.learn_aliases(&aliases)?;
        for (jid, name) in &names {
            store.set_contact(jid, None, Some(name))?;
        }
        Ok(())
    }))?;
    Ok((chats, saved, rest.progress))
}

async fn handle(shared: &Arc<Shared>, ending: &Ending, event: &Event, client: &Arc<Client>) {
    let set_state = |jid: &Jid, state: ChatState| {
        let jid = jid.to_non_ad_string();
        shared.store(move |store| store.set_chat_state(&jid, &state))
    };
    let stored = match event {
        Event::PairingQrCode(qr) => {
            shared.state(State::Link { code: qr.code.clone() });
            return;
        }
        Event::PairingQrCodesExhausted(_) => {
            ending.codes_ran_out.store(true, Ordering::Relaxed);
            return;
        }
        Event::PairSuccess(pair) => {
            shared.diary.note(format_args!("linked"));
            let account = pair.id.to_non_ad_string();
            let aliases: Vec<_> = convert::alias(&pair.lid, &pair.id).into_iter().collect();
            shared.state(State::Connecting);
            shared
                .store(move |store| {
                    store.use_account(&account)?;
                    store.learn_aliases(&aliases)
                })
                .await
        }
        Event::Connected(_) => {
            shared.diary.note(format_args!("connected"));
            shared.state(State::Online);
            shared.learn_own(client);
            announce(shared, client).await;
            let result = shared.store(|store| store.retry_now()).await;
            shared.outbox.notify_one();
            name_groups(shared, client).await;
            {
                let (shared, client) = (shared.clone(), client.clone());
                tokio::spawn(async move {
                    load_favorites(&shared, &client).await;
                    chats::load(&shared, &client).await;
                    labels::load(&shared, &client).await;
                    // What was asked for arrives through the events first.
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    fetch_favorites(shared, client).await;
                });
            }
            if let Ok(Some(own)) = shared.store(|store| store.account()).await {
                let _ = load_profile(shared, client, own.clone(), &own).await;
                shared.changed();
            }
            result
        }
        Event::Disconnected(_) => {
            shared.diary.note(format_args!("disconnected"));
            shared.state(State::Offline);
            return;
        }
        Event::LoggedOut(_) => {
            shared.diary.note(format_args!("unlinked"));
            ending.unlinked.store(true, Ordering::Relaxed);
            ending.signal.notify_one();
            return;
        }
        Event::ClientOutdated(_) => {
            shared.diary.note(format_args!("library outdated"));
            shared.state(State::Outdated);
            return;
        }
        Event::ServerAck(ack) if ack.class.as_deref() == Some("message") => {
            if let Some(code) = &ack.error {
                shared.diary.note(format_args!("message refused, code {code}"));
            }
            let (id, accepted) = (ack.id.clone(), ack.error.is_none());
            shared.store(move |store| store.acknowledge(&id, accepted)).await.map(drop)
        }
        Event::Receipt(receipt) => {
            let chat = receipt.source.chat.to_non_ad_string();
            let is_group = receipt.source.chat.is_group();
            let status = match receipt.r#type {
                ReceiptType::ReadSelf | ReceiptType::PlayedSelf => {
                    // You read it on another device.
                    let read = ChatState { unread: Some(0), ..Default::default() };
                    let _ = set_state(&receipt.source.chat, read).await;
                    shared.changed();
                    return;
                }
                // In a group this is one reader, not everybody.
                ReceiptType::Read | ReceiptType::Played if !is_group => Status::Read,
                ReceiptType::Read | ReceiptType::Played | ReceiptType::Delivered => Status::Delivered,
                _ => return,
            };
            let ids: Vec<String> = receipt.message_ids.iter().map(|id| id.to_string()).collect();
            let person = receipt.source.sender.to_non_ad_string();
            let at = receipt.timestamp.as_secs();
            let times = match receipt.r#type {
                ReceiptType::Read => Times { delivered: at, read: at, played: 0 },
                ReceiptType::Played => Times { delivered: at, read: at, played: at },
                _ => Times { delivered: at, ..Default::default() },
            };
            // Your own other devices send receipts as well.
            let own_device = receipt.source.is_from_me || shared.own().contains(&person);
            shared
                .store(move |store| {
                    if !own_device {
                        store.note_receipts(&chat, &ids, &person, times)?;
                    }
                    store.advance_remote(&chat, &ids, status)
                })
                .await
                .map(drop)
        }
        // The hook has already stored these unless it was bypassed.
        Event::Messages(batch) if !batch.hook_committed => {
            let own = shared.own();
            let messages: Vec<_> = batch.iter().filter_map(|item| convert::live_message(item, &own)).collect();
            shared.store(move |store| store.save_incoming(&messages)).await.map(drop)
        }
        Event::ContactUpdate(update) => {
            let action = &update.action;
            let jid = update.jid.to_non_ad_string();
            let name = action.full_name.clone().or_else(|| action.first_name.clone());
            let aliases: Vec<_> =
                convert::alias_from_text(action.lid_jid.as_deref(), action.pn_jid.as_deref())
                    .or_else(|| convert::alias_from_text(action.lid_jid.as_deref(), Some(&jid)))
                    .into_iter()
                    .collect();
            shared
                .store(move |store| {
                    store.learn_aliases(&aliases)?;
                    store.set_contact(&jid, Some(name.as_deref().unwrap_or_default()), None)
                })
                .await
        }
        Event::PinUpdate(update) => {
            set_state(&update.jid, ChatState { pinned: update.action.pinned, ..Default::default() }).await
        }
        Event::ArchiveUpdate(update) => {
            let archived = update.action.archived;
            set_state(&update.jid, ChatState { archived, ..Default::default() }).await
        }
        Event::MuteUpdate(update) => {
            let until = match update.action.muted {
                Some(true) => convert::mute_end(update.action.mute_end_timestamp.unwrap_or(-1)),
                _ => 0,
            };
            set_state(&update.jid, ChatState { muted_until: Some(until), ..Default::default() }).await
        }
        Event::MarkChatAsReadUpdate(update) if update.action.read == Some(false) && !update.from_full_sync => {
            set_state(&update.jid, ChatState { unread: Some(1), ..Default::default() }).await
        }
        Event::StarUpdate(update) => {
            let (chat, id) = (update.chat_jid.to_non_ad_string(), update.message_id.clone());
            let on = update.action.starred == Some(true);
            shared.store(move |store| store.star(&chat, &id, on)).await
        }
        Event::DisableLinkPreviewsUpdate(update) => {
            chats::account_changed(shared, Some(!update.previews_disabled), None).await;
            return;
        }
        Event::UnarchiveChatsSettingUpdate(update) => {
            chats::account_changed(shared, None, Some(!update.unarchive_chats)).await;
            return;
        }
        Event::FavoritesUpdate(update) => {
            let list: Vec<_> = update.action.favorites.iter().filter_map(|one| one.id.clone()).collect();
            shared.store(move |store| store.set_favorite_chats(&list)).await
        }
        Event::Presence(update) => {
            let online = update.status == PresenceStatus::Available;
            let last_seen = update.last_seen.map_or(0, |at| at.as_secs());
            chats::came_or_went(shared, update.from.clone(), online, last_seen).await;
            return;
        }
        Event::ChatPresence(update) if !update.source.is_from_me => {
            chats::activity_seen(shared, &update.source.chat, &update.source.sender, update.state).await;
            return;
        }
        Event::MarkChatAsReadUpdate(update) if update.action.read == Some(true) => {
            set_state(&update.jid, ChatState { unread: Some(0), ..Default::default() }).await
        }
        Event::LabelEditUpdate(update) => {
            let update = update.clone();
            shared.store(move |store| labels::edited(store, &update)).await
        }
        Event::LabelAssociationUpdate(update) => {
            let (id, chat, on) = (update.label_id.clone(), update.chat_jid.to_non_ad_string(), update.action.labeled == Some(true));
            shared.store(move |store| store.set_labelled(&id, &chat, "", on)).await
        }
        Event::MessageLabelAssociationUpdate(update) => {
            let (id, chat, on) = (update.label_id.clone(), update.chat_jid.to_non_ad_string(), update.action.labeled == Some(true));
            let message = update.message_id.clone();
            shared.store(move |store| store.set_labelled(&id, &chat, &message, on)).await
        }
        Event::QuickReplyUpdate(update) => {
            let update = update.clone();
            shared.store(move |store| labels::reply_kept(store, &update)).await
        }
        Event::ChatThemeUpdate(update) => {
            let chat = update.chat.to_non_ad_string();
            let color = update.theme.as_ref().and_then(|theme| theme.color_scheme_id.as_deref()).and_then(community::named_color);
            shared.store(move |store| store.set_look(&chat, color)).await
        }
        Event::PictureUpdate(update) => {
            let jid = update.jid.to_non_ad_string();
            let owner = jid.clone();
            let result = shared.store(move |store| store.expire_picture(&owner)).await;
            (shared.notify)(Update::Face { jid });
            result
        }
        Event::IncomingCall(incoming) => {
            calls::offered(shared, client, incoming).await;
            return;
        }
        Event::MissedCall(missed) => {
            calls::over(shared, &missed.from, &missed.call_id, missed.timestamp.as_secs(), None).await;
            return;
        }
        Event::CallEndedElsewhere(ended) => {
            let at = ended.timestamp.as_secs();
            calls::over(shared, &ended.from, &ended.call_id, at, Some(&ended.outcome)).await;
            return;
        }
        Event::ScheduledMessagePosted(outcome) => {
            later::posted(shared, &outcome.reveal_key_id, outcome.was_posted()).await;
            return;
        }
        Event::ScheduledMessageRevealed(found) => {
            let at = found.scheduled_at.map(|at| at as i64);
            later::revealed(shared, &found.reveal_key_id, found.reveal_key.as_bytes(), at).await;
            return;
        }
        Event::UndecryptableMessage(lost) if lost.is_unavailable && lost.unavailable_type == UnavailableType::ViewOnce => {
            // WhatsApp shows these only on the phone.
            let Some(message) = convert::on_phone(&lost.info) else { return };
            shared.store(move |store| store.save_incoming(&[message])).await.map(drop)
        }
        Event::FavoriteStickerUpdate(update) => {
            let Some((hash, message)) = convert::favorite(&update.filehash, &update.action) else { return };
            let wanted = update.action.is_favorite == Some(true) && update.action.is_lottie != Some(true);
            let (time, payload) = (update.timestamp.as_secs(), wanted.then(|| message.encode_to_vec()));
            shared.store(move |store| store.sync_favorite(&hash, time, payload.as_deref())).await
        }
        Event::UserStatusMuteUpdate(update) => {
            let (jid, muted) = (update.jid.to_non_ad_string(), update.muted);
            shared.store(move |store| store.mute_statuses(&jid, muted)).await
        }
        Event::GroupUpdate(update) => match &*update.action {
            // Someone came, left, or became an admin.
            GroupNotificationAction::Add { .. }
            | GroupNotificationAction::Remove { .. }
            | GroupNotificationAction::Promote { .. }
            | GroupNotificationAction::Demote { .. } => {
                let chat = update.group_jid.to_non_ad_string();
                if let Ok(Some(chat_id)) = shared.store(move |store| store.chat_id(&chat)).await {
                    shared.forget_members(chat_id);
                }
                return;
            }
            GroupNotificationAction::Ephemeral { expiration, .. } => {
                let (chat, seconds) = (update.group_jid.to_non_ad_string(), *expiration);
                shared.store(move |store| store.set_lasts(&chat, seconds)).await
            }
            GroupNotificationAction::Subject { subject, .. } => {
                let name = Some(subject.to_string());
                set_state(&update.group_jid, ChatState { name, ..Default::default() }).await
            }
            _ => return,
        },
        _ => return,
    };
    if stored.is_ok() {
        shared.changed();
    }
}

/// Asks WhatsApp for group names, only when some are missing.
async fn name_groups(shared: &Shared, client: &Client) {
    let missing = shared.store(|store| store.unnamed_groups()).await;
    if missing.is_ok_and(|groups| groups.is_empty()) {
        return;
    }
    let Ok(groups) = client.groups().list_participating().await else {
        shared.diary.note(format_args!("group names not received"));
        return;
    };
    let names: Vec<_> = groups
        .into_iter()
        .filter_map(|group| Some((group.id.to_non_ad_string(), group.subject?)))
        .collect();
    let _ = shared
        .store(move |store| {
            for (jid, name) in names {
                store.set_chat_state(&jid, &ChatState { name: Some(name), ..Default::default() })?;
            }
            Ok(())
        })
        .await;
}

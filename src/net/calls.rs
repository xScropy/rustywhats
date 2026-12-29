//! Calls with one person or several. Nothing here answers by itself: the
//! microphone opens only once the user has called or answered, and what it
//! hears before the other side is there is thrown away.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use whatsapp_rust::prelude::*;
use whatsapp_rust::voip::{CallEvent, CallHandle, CallLinkMedia, GroupCallState, ScreenShareState};
use whatsapp_rust::wacore::types::call::{CallAction, ElsewhereOutcome, IncomingCall};
use whatsapp_rust::wacore::voip_control::signaling::CallPhase;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::Jid;

use super::call_video::{Ask, Video};
use super::convert;
use super::session::{Shared, now};
use crate::audio::call::CallAudio;
use crate::link::{Call, CallInvite, Command, Crowd, InCall, Phase, Update};
use crate::live_video::View;
use crate::store::calls::{NewCall, Outcome};

/// The one call there can be at a time.
pub(super) struct Live {
    log: NewCall,
    offer: Option<Arc<IncomingCall>>,
    handle: Option<CallHandle>,
    /// Set once the user has answered, declined or hung up.
    settled: Arc<AtomicBool>,
    /// Reaches the picture side of the running call.
    asks: Option<UnboundedSender<Ask>>,
}

fn show(shared: &Shared, log: &NewCall, phase: Phase) {
    (shared.notify)(Update::Call(Call { id: log.id.clone(), jid: log.jid.clone(), incoming: log.incoming, video: log.video, phase }));
}

/// Takes the call away if it is still the current one.
fn take(shared: &Shared, id: &str) -> Option<Live> {
    let mut live = shared.call.lock().ok()?;
    if live.as_ref().is_some_and(|live| live.log.id == id) { live.take() } else { None }
}

async fn end(shared: &Arc<Shared>, log: NewCall, words: &str) {
    show(shared, &log, Phase::Ended(words.into()));
    shared.diary.note(format_args!("call ended after {} s", log.seconds));
    let _ = shared.store(move |store| store.log_call(&log)).await;
    shared.changed();
}

pub(super) async fn offered(shared: &Arc<Shared>, client: &Arc<Client>, incoming: &IncomingCall) {
    let CallAction::Offer { call_id, call_creator, caller_pn, is_video, .. } = &incoming.action else { return };
    if incoming.is_stale_offer() {
        return;
    }
    // A call of a group is with the group, whoever began it.
    let group = incoming.group.as_ref().and_then(|group| group.group_jid.as_ref());
    let creator = group.unwrap_or(call_creator).to_non_ad_string();
    let alias = caller_pn.as_ref().and_then(|number| convert::alias(call_creator, number));
    let jid = shared
        .store(move |store| {
            store.learn_aliases(alias.as_slice())?;
            Ok(store.person(&creator)?.jid)
        })
        .await;
    let Ok(jid) = jid else { return };
    let log = NewCall {
        id: call_id.clone(),
        jid,
        incoming: true,
        video: *is_video,
        time: now(),
        seconds: 0,
        outcome: Outcome::Missed,
    };
    let is_free = shared.call.lock().is_ok_and(|mut live| {
        let is_free = live.is_none();
        if is_free {
            let offer = Some(Arc::new(incoming.clone()));
            *live = Some(Live { log: log.clone(), offer, handle: None, settled: Arc::default(), asks: None });
        }
        is_free
    });
    if !is_free {
        // Busy: it goes on ringing on the phone, and is listed here.
        let _ = shared.store(move |store| store.log_call(&log)).await;
        return;
    }
    shared.diary.note(format_args!("call offered"));
    show(shared, &log, Phase::Ringing);
    // An offer whose end is never announced must not ring for ever.
    let (shared, client, id) = (shared.clone(), client.clone(), log.id.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(75)).await;
        let unanswered = shared.call.lock().is_ok_and(|live| {
            live.as_ref().is_some_and(|live| live.log.id == id && !live.settled.load(Ordering::Relaxed))
        });
        if unanswered && let Some(live) = take(&shared, &id) {
            end(&shared, live.log, "Missed call").await;
        }
        drop(client);
    });
}

/// The caller gave up, or the call was dealt with on another device.
pub(super) async fn over(shared: &Arc<Shared>, from: &Jid, id: &str, time: i64, elsewhere: Option<&ElsewhereOutcome>) {
    let outcome = if elsewhere.is_some() { Outcome::Elsewhere } else { Outcome::Missed };
    let words = match elsewhere {
        Some(ElsewhereOutcome::Accepted) => "Answered on another device",
        Some(_) => "Declined on another device",
        None => "Missed call",
    };
    let ringing = shared.call.lock().is_ok_and(|live| {
        live.as_ref().is_some_and(|live| live.log.id == id && !live.settled.load(Ordering::Relaxed))
    });
    if ringing && let Some(live) = take(shared, id) {
        return end(shared, NewCall { outcome, ..live.log }, words).await;
    }
    // One this computer never heard ring.
    let log = NewCall {
        id: id.to_owned(),
        jid: from.to_non_ad_string(),
        incoming: true,
        video: false,
        time,
        seconds: 0,
        outcome,
    };
    let _ = shared.store(move |store| store.log_call(&log)).await;
    shared.changed();
}

/// Whom a new call is for.
enum Target {
    Person(Jid),
    Group(Jid),
    People(Vec<Jid>),
    Link(String, CallLinkMedia),
}

/// Calls a person, or everyone in a group.
pub(super) async fn place(shared: &Arc<Shared>, client: &Arc<Client>, jid: String, with_video: bool) -> Result<(), String> {
    let peer = jid.parse::<Jid>().map_err(|_| "This person cannot be called.")?;
    let target = if peer.is_group() { Target::Group(peer) } else { Target::Person(peer) };
    begin(shared, client, target, jid, with_video).await
}

pub(super) async fn place_many(shared: &Arc<Shared>, client: &Arc<Client>, people: Vec<String>, with_video: bool) -> Result<(), String> {
    let first = people.first().cloned().unwrap_or_default();
    if people.len() == 1 {
        return place(shared, client, first, with_video).await;
    }
    let people = people.iter().filter_map(|person| person.parse().ok()).collect();
    begin(shared, client, Target::People(people), first, with_video).await
}

pub(super) async fn join(shared: &Arc<Shared>, client: &Arc<Client>, invite: CallInvite) -> Result<(), String> {
    if invite.waits {
        (shared.notify)(Update::Notice("Someone in the call must let you in.".into()));
    }
    begin(shared, client, Target::Link(invite.address, media(invite.video)), invite.jid, invite.video).await
}

fn media(video: bool) -> CallLinkMedia {
    if video { CallLinkMedia::Video } else { CallLinkMedia::Audio }
}

pub(super) async fn new_link(shared: &Shared, client: &Client, video: bool) -> Result<(), String> {
    let link = client.voip().create_call_link(media(video)).await.map_err(|_| "The link was not made. Try again.")?;
    (shared.notify)(Update::CallLink(link.url()));
    Ok(())
}

/// Tells what a call link leads to, without joining.
pub(super) async fn look(shared: &Shared, client: &Client, address: String, video: bool) -> Result<(), String> {
    let found = client.voip().preview_call_link(&address, media(video)).await.map_err(|_| "This call link no longer works.")?;
    let creator = found.creator.to_non_ad_string();
    let alias = found.creator_pn.as_ref().and_then(|number| convert::alias(&found.creator, number));
    let person = shared
        .store(move |store| {
            store.learn_aliases(alias.as_slice())?;
            store.person(&creator)
        })
        .await?;
    let waits = found.waiting_room_enabled && !found.is_admin;
    (shared.notify)(Update::CallInvite(CallInvite { address, video, name: person.name(), jid: person.jid, waits }));
    Ok(())
}

/// Comes back once the user has given up on a call that is still being made.
async fn given_up(settled: &AtomicBool) {
    while !settled.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn begin(shared: &Arc<Shared>, client: &Arc<Client>, target: Target, jid: String, with_video: bool) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    // Named here until WhatsApp gives the call its own id.
    let log = NewCall {
        id: format!("placing-{}", now()),
        jid,
        incoming: false,
        video: with_video,
        time: now(),
        seconds: 0,
        outcome: Outcome::NoAnswer,
    };
    let settled: Arc<AtomicBool> = Arc::default();
    {
        let mut live = shared.call.lock().map_err(|_| "Calls are not available.")?;
        if live.is_some() {
            return Err("You are already in a call.".into());
        }
        *live = Some(Live { log: log.clone(), offer: None, handle: None, settled: settled.clone(), asks: None });
    }
    show(shared, &log, Phase::Calling);
    shared.diary.note(format_args!("call placed, video: {with_video}"));
    let (sound, source, sink) = Sound::new();
    let (asks, asked) = unbounded_channel();
    let mut video = Video::new(shared.clone(), asks.clone());
    let voip = client.voip();
    let pictures = if with_video { video.open(View::Camera) } else { None };
    // Each kind of call has a type of its own, with the same steps.
    macro_rules! start {
        ($call:expr) => {{
            let mut call = $call.audio(source, sink);
            if let Some((camera, screen)) = pictures {
                call = call.video(camera, screen);
            }
            tokio::select! {
                started = call.start() => Some(started),
                () = given_up(&settled) => None,
            }
        }};
    }
    let started = match &target {
        Target::Person(peer) => start!(voip.call(peer)),
        Target::Group(group) => start!(voip.group_call_by_id(group)),
        Target::People(people) => start!(voip.group_call(people)),
        Target::Link(address, media) => start!(voip.call_link(address, *media)),
    };
    let Some(started) = started else {
        // Ended by `hang_up` already.
        video.end().await;
        return Ok(());
    };
    if started.is_err() && matches!(target, Target::Group(_) | Target::People(_)) {
        (shared.notify)(Update::Notice("The call could not be made. A call takes up to 32 people.".into()));
    }
    let started = started.map_err(|_| "The call could not be made.");
    run(shared.clone(), client.clone(), log, started, Running { sound, settled, video, asks, asked }).await;
    Ok(())
}

pub(super) async fn answer(shared: &Arc<Shared>, client: &Arc<Client>, id: &str, with_video: bool) -> Result<(), String> {
    let found = shared.call.lock().ok().and_then(|live| {
        let live = live.as_ref().filter(|live| live.log.id == id)?;
        // Two quick clicks answer once.
        let first = !live.settled.swap(true, Ordering::Relaxed);
        first.then(|| Some((live.log.clone(), live.offer.clone()?, live.settled.clone())))?
    });
    let Some((log, offer, settled)) = found else { return Err("This call has ended.".into()) };
    show(shared, &log, Phase::Connecting);
    shared.diary.note(format_args!("call answered, video: {with_video}"));
    let (sound, source, sink) = Sound::new();
    let (asks, asked) = unbounded_channel();
    let mut video = Video::new(shared.clone(), asks.clone());
    let voip = client.voip();
    let mut call = voip.accept(&offer).audio(source, sink);
    if with_video && log.video && let Some((camera, screen)) = video.open(View::Camera) {
        call = call.video(camera, screen);
    }
    let started = call.start().await.map_err(|_| "The call could not be answered.");
    run(shared.clone(), client.clone(), log, started, Running { sound, settled, video, asks, asked }).await;
    Ok(())
}

pub(super) async fn hang_up(shared: &Arc<Shared>, client: &Arc<Client>, id: &str) {
    let found = shared.call.lock().ok().and_then(|live| {
        let live = live.as_ref().filter(|live| live.log.id == id)?;
        live.settled.store(true, Ordering::Relaxed);
        Some((live.handle.clone(), live.offer.clone()))
    });
    match found {
        // `run` sees the call end and does the rest.
        Some((Some(handle), _)) => drop(handle.terminate().await),
        Some((None, Some(offer))) => {
            if let Some(live) = take(shared, id) {
                end(shared, NewCall { outcome: Outcome::Declined, ..live.log }, "Declined").await;
            }
            if client.voip().reject(&offer).await.is_err() {
                shared.diary.note(format_args!("call not declined"));
            }
        }
        // Still being placed: taking it away makes `run` end it.
        Some((None, None)) => {
            if let Some(live) = take(shared, id) {
                end(shared, live.log, "Cancelled").await;
            }
        }
        None => {}
    }
}

/// Before the program or the connection stops.
pub(super) async fn leave(shared: &Arc<Shared>, client: &Arc<Client>) {
    let id = shared.call.lock().ok().and_then(|live| live.as_ref().map(|live| (live.log.id.clone(), live.handle.is_some())));
    // One that is only ringing is left to ring on the phone.
    if let Some((id, true)) = id {
        hang_up(shared, client, &id).await;
    }
}

pub(super) async fn mute(shared: &Shared, muted: bool) {
    let handle = shared.call.lock().ok().and_then(|live| live.as_ref()?.handle.clone());
    if let Some(handle) = handle
        && handle.set_muted(muted).await.is_err()
        && !muted
    {
        // The microphone is still closed, so the screen must say so.
        (shared.notify)(Update::Notice("The microphone could not be opened again. Try once more.".into()));
        (shared.notify)(Update::Muted(true));
    }
}

/// Asks something of the picture side of the running call.
pub(super) fn ask(shared: &Shared, ask: Ask) {
    let asks = shared.call.lock().ok().and_then(|live| live.as_ref()?.asks.clone());
    if let Some(asks) = asks {
        let _ = asks.send(ask);
    }
}

/// What only a call of several people has.
pub(super) async fn in_crowd(shared: &Shared, command: Command) -> Result<(), String> {
    let handle = shared.call.lock().ok().and_then(|live| live.as_ref()?.handle.clone()).ok_or("There is no call now.")?;
    match command {
        Command::Hand(up) => handle.set_hand_raised(up).await.map_err(|_| "The others were not told about your hand.".into()),
        Command::Admit { address, let_in } => {
            let person: Jid = address.parse().map_err(|_| "This person is gone.")?;
            let done = if let_in { handle.admit_waiting_user(&person).await } else { handle.deny_waiting_user(&person).await };
            done.map_err(|_| "Only those who began the call can let people in.".into())
        }
        Command::CallMore { people } => {
            let mut left_out = 0;
            for person in people.iter().filter_map(|person| person.parse::<Jid>().ok()) {
                // One who was in it before is rung again.
                if handle.invite_participant(&person).await.is_err() && handle.ring_participant(&person).await.is_err() {
                    left_out += 1;
                }
            }
            if left_out == 0 { Ok(()) } else { Err(format!("{left_out} could not be called into it.")) }
        }
        _ => Ok(()),
    }
}

/// Who is in the call, by address, and who waits to be let in.
#[derive(Default, PartialEq)]
struct Roster {
    people: Vec<InCall>,
    waiting: Vec<String>,
    hand: bool,
}

fn roster(state: &GroupCallState, own: &[String]) -> Roster {
    let is_mine = |jid: &Jid| own.contains(&jid.to_non_ad_string());
    let raised = |jid: &Jid| state.raised_hands().iter().any(|one| one.to_non_ad() == jid.to_non_ad());
    let shows = |jid: &Jid| {
        state.screen_shares().iter().any(|(one, share)| one.to_non_ad() == jid.to_non_ad() && share.state == ScreenShareState::Started)
    };
    let all = state.snapshot().map(|snapshot| &snapshot.participants[..]).unwrap_or_default();
    let people: Vec<InCall> = all
        .iter()
        .filter(|one| !is_mine(&one.jid) && !one.pn.as_ref().is_some_and(is_mine))
        .map(|one| InCall {
            address: one.jid.to_non_ad_string(),
            here: one.is_connected(),
            hand: raised(&one.jid),
            screen: shows(&one.jid),
            ..Default::default()
        })
        .collect();
    let waiting = state.waiting_room().filter(|room| room.is_admin).map(|room| room.users.iter().map(|user| user.jid.to_non_ad_string()));
    let waiting = waiting.into_iter().flatten().filter(|user| !people.iter().any(|one| one.here && one.address == *user)).collect();
    Roster { waiting, hand: state.raised_hands().iter().any(is_mine), people }
}

/// Finds their names and tells the window.
async fn tell_crowd(shared: &Shared, roster: &Roster) {
    let (mut people, waiting, hand) = (roster.people.clone(), roster.waiting.clone(), roster.hand);
    let crowd = shared
        .store(move |store| {
            for one in &mut people {
                let person = store.person(&one.address)?;
                (one.name, one.jid) = (person.name(), person.jid);
            }
            let named = |address: String| Ok((address.clone(), store.person(&address)?.name()));
            let waiting = waiting.into_iter().map(named).collect::<crate::store::Result<_>>()?;
            Ok(Crowd { people, waiting, hand })
        })
        .await;
    if let Ok(crowd) = crowd {
        (shared.notify)(Update::Crowd(crowd));
    }
}

/// What goes along with a call while it runs.
struct Running {
    sound: Sound,
    settled: Arc<AtomicBool>,
    video: Video,
    asks: UnboundedSender<Ask>,
    asked: UnboundedReceiver<Ask>,
}

/// The two ends of a call's sound. Windows can take half a second to open
/// them, so that is done before the other side answers.
struct Sound {
    spoken: async_channel::Sender<Vec<i16>>,
    unsent: async_channel::Receiver<Vec<i16>>,
    heard: async_channel::Receiver<Vec<i16>>,
}

impl Sound {
    fn new() -> (Self, async_channel::Receiver<Vec<i16>>, async_channel::Sender<Vec<i16>>) {
        let (spoken, source) = async_channel::bounded(4);
        let (sink, heard) = async_channel::bounded(32);
        (Self { spoken, unsent: source.clone(), heard }, source, sink)
    }

    /// Forgets what was said before anyone could hear it.
    fn forget(&self) {
        while self.unsent.try_recv().is_ok() {}
    }

    fn open(&self, shared: &Arc<Shared>) -> Option<CallAudio> {
        let (spoken, heard, shared) = (self.spoken.clone(), self.heard.clone(), shared.clone());
        // Parts that find no room are dropped: late sound is worse than none.
        let speak = move |part| drop(spoken.try_send(part));
        CallAudio::start(speak, move || heard.try_recv().ok(), move |text| (shared.notify)(Update::Notice(text))).ok()
    }
}

/// Follows a call from its start to its end.
async fn run(
    shared: Arc<Shared>,
    client: Arc<Client>,
    mut log: NewCall,
    started: Result<CallHandle, &'static str>,
    Running { sound, settled, mut video, asks, mut asked }: Running,
) {
    let handle = match started {
        Ok(handle) => handle,
        Err(reason) => {
            shared.diary.note(format_args!("call did not start"));
            video.end().await;
            if take(&shared, &log.id).is_some() {
                end(&shared, log, reason).await;
            }
            return;
        }
    };
    let known = shared.call.lock().is_ok_and(|mut live| {
        let live = live.as_mut().filter(|live| live.log.id == log.id);
        live.map(|live| (live.handle, live.asks) = (Some(handle.clone()), Some(asks))).is_some()
    });
    if !known {
        // Hung up before it had begun.
        video.end().await;
        let _ = handle.terminate().await;
        return;
    }
    tokio::spawn(async move {
        let mut events = handle.take_events();
        let audio = sound.open(&shared);
        let mut since = None;
        let mut problem = None;
        let mut shown = Phase::Connecting;
        let (own, mut crowd) = (shared.own(), Roster::default());
        let mut tick = tokio::time::interval(Duration::from_millis(300));
        loop {
            let event = async {
                match &mut events {
                    Some(events) => events.recv().await.ok(),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = handle.wait_ended() => break,
                Some(ask) = asked.recv() => video.handle(&handle, ask).await,
                event = event => match event {
                    Some(CallEvent::RelayAllocateFailed(code)) => {
                        shared.diary.note(format_args!("call relay refused, code {code}"));
                        problem = Some("WhatsApp's call server refused");
                    }
                    Some(CallEvent::RelayAllocateTimedOut | CallEvent::RelayReconnectTimedOut) => {
                        shared.diary.note(format_args!("call relay did not answer"));
                        problem = Some("The connection was lost");
                    }
                    Some(CallEvent::MediaSetupFailed(_)) => {
                        shared.diary.note(format_args!("call sound could not be set up"));
                        problem = Some("The sound could not be set up");
                    }
                    Some(CallEvent::AudioCodecSwitched { .. }) => shared.diary.note(format_args!("call codec switched")),
                    Some(CallEvent::AudioSilent { .. }) => shared.diary.note(format_args!("call packets without sound")),
                    Some(CallEvent::AudioReceptionStalled { .. }) => shared.diary.note(format_args!("call sound stalled")),
                    Some(event) => video.heard(&event).await,
                    // No more events will come; the end is still awaited.
                    None => tokio::time::sleep(Duration::from_millis(300)).await,
                },
                _ = tick.tick() => {}
            }
            let phase = match (handle.media_connected(), handle.phase()) {
                (true, _) => {
                    let since = *since.get_or_insert_with(now);
                    Phase::Active { since }
                }
                (false, Some(CallPhase::Ringing)) => Phase::Ringing,
                (false, Some(CallPhase::Calling)) => Phase::Calling,
                (false, Some(CallPhase::Ended) | None) => break,
                (false, _) => Phase::Connecting,
            };
            if matches!(phase, Phase::Active { .. }) && log.outcome != Outcome::Answered {
                sound.forget();
                shared.diary.note(format_args!("call connected"));
                log.outcome = Outcome::Answered;
            }
            log.video |= video.is_on();
            if let Some(now) = handle.group_state().map(|state| roster(&state, &own)).filter(|now| *now != crowd) {
                crowd = now;
                tell_crowd(&shared, &crowd).await;
            }
            if phase != shown {
                shown = phase.clone();
                show(&shared, &log, phase);
            }
        }
        video.end().await;
        // Stopping the sound waits for its threads.
        let _ = tokio::task::spawn_blocking(move || drop(audio)).await;
        let stats = handle.media_stats();
        shared.diary.note(format_args!("call sound: {stats:?}"));
        log.seconds = since.map_or(0, |since| now() - since);
        let hung_up = settled.load(Ordering::Relaxed) && !log.incoming;
        let words = match (problem, log.outcome, hung_up) {
            (Some(problem), Outcome::NoAnswer, _) => problem,
            (_, Outcome::NoAnswer, true) => "Cancelled",
            (_, Outcome::NoAnswer, false) => "No answer",
            _ => "Call ended",
        };
        if take(&shared, &log.id).is_some() {
            end(&shared, log, words).await;
        }
        drop(client);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::voip::{GroupCallParticipant, GroupCallUpdate, ScreenShare};

    #[test]
    fn the_roster_leaves_you_out_and_knows_who_shows_what() {
        let jid = |text: &str| text.parse::<Jid>().unwrap();
        let one = |text: &str, state: &str| {
            let mut one = GroupCallParticipant::new(jid(text), Vec::new());
            one.state = Some(state.into());
            one
        };
        let update = GroupCallUpdate::builder()
            .call_id("C".into())
            .call_creator(jid("1@lid"))
            .transaction_id(1)
            .media("video".into())
            .connected_limit(32)
            .joinable(true)
            .av_upgradable(false)
            .rekey_requested(false)
            .participants(vec![one("1@lid", "connected"), one("2@lid", "connected"), one("3@lid", "invited")])
            .build();
        let mut state = GroupCallState::new("C", jid("1@lid"));
        state.apply_update(update);
        state.set_raised_hand(&jid("1@lid"), true);
        state.set_screen_share(&jid("2@lid"), ScreenShare::new(ScreenShareState::Started, None));
        let found = roster(&state, &["1@lid".into()]);
        let people: Vec<_> = found.people.iter().map(|one| (one.address.as_str(), one.here, one.hand, one.screen)).collect();
        assert_eq!(people, [("2@lid", true, false, true), ("3@lid", false, false, false)]);
        assert!(found.hand && found.waiting.is_empty());
    }
}

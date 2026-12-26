//! What you decide about a chat, told to your phone; and who is there now.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::types::presence::ChatActivity;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{AppStateResyncMode, Jid, WAPatchName, schemas};

use super::session::{Shared, now};
use crate::link::Update;
use crate::store::chats::{ChatChange, MOST_PINNED};

/// Set once the choices made before RustyWhats knew of them have been read.
const LOADED: &str = "chats_loaded";

pub(super) async fn change(shared: &Shared, client: &Client, chat_id: i64, change: ChatChange) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let jid: Jid = shared.store(move |store| store.chat_jid(chat_id)).await?.parse().map_err(|_| "This chat cannot be changed.")?;
    if change == ChatChange::Pinned(true) {
        let chats = shared.store(|store| store.chats()).await?;
        if chats.iter().filter(|chat| chat.pinned).count() >= MOST_PINNED {
            return Err(format!("WhatsApp lets you pin {MOST_PINNED} chats. Unpin one first."));
        }
    }
    let chats = client.chat_actions();
    let done = match change {
        ChatChange::Pinned(true) => chats.pin_chat(&jid).await,
        ChatChange::Pinned(false) => chats.unpin_chat(&jid).await,
        ChatChange::Archived(true) => chats.archive_chat(&jid, None).await,
        ChatChange::Archived(false) => chats.unarchive_chat(&jid, None).await,
        ChatChange::MutedUntil(0) => chats.unmute_chat(&jid).await,
        ChatChange::MutedUntil(i64::MAX) => chats.mute_chat(&jid).await,
        ChatChange::MutedUntil(time) => chats.mute_chat_until(&jid, time.saturating_mul(1000)).await,
        ChatChange::Unread(unread) => chats.mark_chat_as_read(&jid, !unread, None).await,
        ChatChange::Favorite(on) => return favorite(shared, client, chat_id, on).await,
        ChatChange::Blocked(on) => {
            let blocking = client.blocking();
            let done = if on { blocking.block(&jid).await } else { blocking.unblock(&jid).await };
            if done.is_err() {
                shared.diary.note(format_args!("block list not changed"));
                return Err("WhatsApp did not change this. Try again on your phone.".into());
            }
            Ok(())
        }
    };
    if done.is_err() {
        shared.diary.note(format_args!("a chat setting was not taken"));
        return Err("WhatsApp did not take the change. Try again.".into());
    }
    shared.store(move |store| store.change_chat(chat_id, change)).await
}

/// Favourites are sent as a whole list, so it must be known first: sending
/// one too short would lose the others on your phone.
async fn favorite(shared: &Shared, client: &Client, chat_id: i64, on: bool) -> Result<(), String> {
    if shared.store(|store| store.setting(LOADED)).await?.is_none() {
        return Err("Your favourites are still being read. Try again in a minute.".into());
    }
    let mut list = shared.store(|store| store.favorite_chats()).await?;
    let jid = shared.store(move |store| store.chat_jid(chat_id)).await?;
    list.retain(|other| *other != jid);
    if on {
        list.push(jid);
    }
    let mut action = wa::sync_action_value::FavoritesAction::default();
    action.favorites = list
        .into_iter()
        .map(|jid| {
            let mut one = wa::sync_action_value::favorites_action::Favorite::default();
            one.id = Some(jid);
            one
        })
        .collect();
    let mut value = wa::SyncActionValue::default();
    value.favorites_action = whatsapp_rust::protobuf::MessageField::some(action);
    value.timestamp = Some(now() * 1000);
    if client.send_app_state_action(&schemas::FAVORITES, &[], &value).await.is_err() {
        return Err("WhatsApp did not take the change. Try again.".into());
    }
    shared.store(move |store| store.change_chat(chat_id, ChatChange::Favorite(on))).await
}

/// Reads, once, what was muted, starred or a favourite before RustyWhats kept
/// that; and the block list, each time.
pub(super) async fn load(shared: &Shared, client: &Client) {
    if matches!(shared.store(|store| store.setting(LOADED)).await, Ok(None)) {
        let done = client.resync_app_state([WAPatchName::RegularHigh], AppStateResyncMode::Snapshot);
        let done = done.await.is_ok();
        shared.diary.note(format_args!("chat settings read: {done}"));
        if done {
            // What it brought arrives through the events first.
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let _ = shared.store(|store| store.set_setting(LOADED, "1")).await;
        }
    }
    match client.blocking().get_blocklist().await {
        Ok(list) => {
            let people: Vec<_> = list.iter().map(|entry| entry.jid.to_non_ad_string()).collect();
            let _ = shared.store(move |store| store.set_all_blocked(&people)).await;
        }
        Err(_) => shared.diary.note(format_args!("block list not received")),
    }
    shared.changed();
}

/// Asks to be told when this person comes and goes. WhatsApp follows their
/// privacy choice, and yours.
pub(super) async fn watch(shared: &Shared, client: &Client, jid: String) {
    let Ok(jid) = jid.parse::<Jid>() else { return };
    if client.is_logged_in() && client.presence().subscribe(jid).await.is_err() {
        shared.diary.note(format_args!("presence not asked for"));
    }
}

/// Tells the others in a chat what you are doing.
pub(super) async fn show_activity(shared: &Shared, client: &Client, chat_id: i64, activity: ChatActivity) {
    let Ok(jid) = shared.store(move |store| store.chat_jid(chat_id)).await else { return };
    let Ok(jid) = jid.parse::<Jid>() else { return };
    if client.is_logged_in() {
        // Not worth a word when it fails: it is over in seconds.
        let _ = client.chatstate().send(&jid, activity).await;
    }
}

pub(super) async fn came_or_went(shared: &Shared, jid: Jid, online: bool, last_seen: i64) {
    let jid = jid.to_non_ad_string();
    if let Ok(person) = shared.store(move |store| store.person(&jid)).await {
        (shared.notify)(Update::Presence { jid: person.jid, online, last_seen });
    }
}

pub(super) async fn activity_seen(shared: &Shared, chat: &Jid, sender: &Jid, state: ChatActivity) {
    let (chat, sender) = (chat.to_non_ad_string(), sender.to_non_ad_string());
    let found = shared.store(move |store| Ok((store.person(&chat)?.jid, store.person(&sender)?.name()))).await;
    let recording = match state {
        ChatActivity::Typing => Some(false),
        ChatActivity::RecordingAudio => Some(true),
        _ => None,
    };
    if let Ok((chat, name)) = found {
        (shared.notify)(Update::Typing { chat, name, recording });
    }
}

/// Saves someone's name in your contacts, on your phone too.
pub(super) async fn save_contact(shared: &Shared, client: &Client, jid: String, name: String) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let address: Jid = jid.parse().map_err(|_| "This contact cannot be saved.")?;
    let address = if address.is_pn() {
        address
    } else {
        let entry = client.get_lid_pn_entry(&address).await.ok().flatten();
        entry.map(|entry| Jid::pn(&*entry.phone_number)).ok_or("They do not share their number, so they cannot be saved.")?
    };
    let first = name.split_whitespace().next().map(str::to_owned);
    if client.chat_actions().save_contact(&address, Some(name.clone()), first, true).await.is_err() {
        return Err("WhatsApp did not save the contact. Try again.".into());
    }
    shared.store(move |store| store.set_contact(&jid, Some(&name), None)).await
}

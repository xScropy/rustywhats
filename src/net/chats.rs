//! What you decide about a chat, told to your phone; and who is there now.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::types::presence::ChatActivity;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::{AppStateResyncMode, ClearChatOptions, Jid, MessageId, TextStatusExpiry, WAPatchName, message_range, schemas};

use super::session::{Shared, now};
use crate::link::{AccountChange, Update};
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
        ChatChange::Lasts(seconds) => {
            let done = match jid.is_group() {
                true => client.groups().set_ephemeral(&jid, seconds).await.is_ok(),
                false => client.set_chat_disappearing_timer(jid.clone(), seconds).await.is_ok(),
            };
            if !done {
                return Err("WhatsApp did not take the change. In some groups only admins can.".into());
            }
            Ok(())
        }
        ChatChange::Clear | ChatChange::Delete => {
            let whole = change == ChatChange::Delete;
            let newest = shared.store(move |store| store.newest_target(chat_id)).await?;
            // The phone deletes up to this message, not what came later.
            let range = newest.and_then(|newest| {
                let sender = if newest.outgoing { None } else { newest.sender.parse::<Jid>().ok() };
                let id = MessageId::try_from(newest.remote_id).ok()?;
                let last = MessageRef::new(&jid, id, sender.as_ref(), newest.outgoing).ok()?;
                Some(message_range(newest.time, None, [(last, newest.time)]))
            });
            let done = match whole {
                true => chats.delete_chat(&jid, false, range).await,
                false => chats.clear_chat_with_options(&jid, ClearChatOptions::default(), range).await,
            };
            if done.is_err() {
                return Err("WhatsApp did not take the change, so nothing was deleted.".into());
            }
            let (files, media) = (shared.store(move |store| store.empty_chat(chat_id, whole)).await?, shared.media.clone());
            // Only copies RustyWhats made itself; never a file you picked.
            for file in files.iter().map(std::path::Path::new).filter(|file| file.starts_with(&media)) {
                let _ = std::fs::remove_file(file);
            }
            return Ok(());
        }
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

/// Changes something for the whole account, then keeps it here.
pub(super) async fn account(shared: &Shared, client: &Client, change: AccountChange) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let settings = client.app_state_settings();
    let (done, name, value) = match change {
        AccountChange::Previews(on) => (settings.set_link_previews_disabled(!on).await.is_ok(), PREVIEWS, flag(on)),
        AccountChange::KeepArchived(on) => (settings.set_keep_chats_archived(on).await.is_ok(), KEEP_ARCHIVED, flag(on)),
        AccountChange::Lasts(seconds) => (client.set_default_disappearing_mode(seconds).await.is_ok(), "account.lasts", seconds.to_string()),
        AccountChange::Note(text) => {
            let day = std::time::Duration::from_secs(86_400);
            let done = match text.is_empty() {
                true => client.profile().clear_text_status().await.is_ok(),
                false => client.profile().set_text_status(&text, None, TextStatusExpiry::After(day)).await.is_ok(),
            };
            (done, "account.note", text)
        }
    };
    if done {
        shared.store(move |store| store.set_setting(name, &value)).await?;
    }
    // Also after a refusal, so the switch goes back.
    (shared.notify)(Update::Settings);
    if done { Ok(()) } else { Err("WhatsApp did not take the change. Try again.".into()) }
}

const PREVIEWS: &str = "account.previews";
const KEEP_ARCHIVED: &str = "account.keep_archived";

fn flag(on: bool) -> String {
    String::from(if on { "1" } else { "0" })
}

/// The same choices, made on your phone.
pub(super) async fn account_changed(shared: &Shared, previews: Option<bool>, keep_archived: Option<bool>) {
    let kept = shared.store(move |store| {
        for (name, on) in [(PREVIEWS, previews), (KEEP_ARCHIVED, keep_archived)] {
            if let Some(on) = on {
                store.set_setting(name, &flag(on))?;
            }
        }
        Ok(())
    });
    if kept.await.is_ok() {
        (shared.notify)(Update::Settings);
    }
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

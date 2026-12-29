//! Labels, which WhatsApp keeps for all your devices. On a phone without
//! WhatsApp Business they are its lists of chats.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::types::events::{LabelEditUpdate, QuickReplyUpdate};
use whatsapp_rust::{ChatLabel, ChatLabelsSyncState, Jid, MessageId};

use super::session::Shared;
use crate::store;
use crate::store::labels::{LabelChange, Labelled, QuickReply};

const REFUSED: &str = "WhatsApp did not take the change. Try again in a moment.";

/// Takes over what the phone has, once that is known here completely.
pub(super) async fn load(shared: &Shared, client: &Client) {
    let labels = client.labels();
    let view = match labels.view().await {
        Ok(view) if matches!(view.sync_state, ChatLabelsSyncState::Synced { .. }) => view,
        Ok(_) => {
            let Ok(guard) = labels.guard() else { return };
            match guard.rebuild_if_uninitialized().await {
                Ok(rebuilt) if matches!(rebuilt.view.sync_state, ChatLabelsSyncState::Synced { .. }) => rebuilt.view,
                _ => return shared.diary.note(format_args!("labels not received")),
            }
        }
        Err(_) => return shared.diary.note(format_args!("labels not read")),
    };
    let known: Vec<_> = view
        .labels
        .iter()
        .filter(|label| label.is_custom())
        .map(|label| (label.id.clone(), label.name.clone(), label.color.unwrap_or(0).max(0) as u32))
        .collect();
    let chats: Vec<_> = view.memberships.iter().map(|one| (one.label_id.clone(), one.chat_jid.to_non_ad_string())).collect();
    if shared.store(move |store| store.set_labels(&known, &chats)).await.is_ok() {
        shared.changed();
    }
}

/// A label was made, renamed or deleted on another device.
pub(super) fn edited(store: &mut store::Store, update: &LabelEditUpdate) -> store::Result<()> {
    let action = &update.action;
    let mut label = ChatLabel::new(update.label_id.clone(), action.name.clone().unwrap_or_default());
    label.list_type = action.r#type.map(|kind| kind as i32);
    label.predefined_id = action.predefined_id;
    if action.deleted == Some(true) {
        store.delete_label(&update.label_id)
    } else if label.is_custom() && !label.name.is_empty() {
        store.put_label(&update.label_id, &label.name, action.color.unwrap_or(0).max(0) as u32)
    } else {
        Ok(())
    }
}

/// Answers kept in WhatsApp Business come along too.
pub(super) fn reply_kept(store: &mut store::Store, update: &QuickReplyUpdate) -> store::Result<()> {
    let action = &update.action;
    let (shortcut, text) = (action.shortcut.clone().unwrap_or_default(), action.message.clone().unwrap_or_default());
    if action.deleted == Some(true) || text.is_empty() {
        return store.delete_quick_reply(&update.id);
    }
    store.keep_quick_reply(&QuickReply { id: update.id.clone(), shortcut: shortcut.trim_start_matches('/').to_owned(), text })
}

async fn put(shared: &Shared, client: &Client, id: &str, what: Labelled, on: bool) -> Result<(), String> {
    let labels = client.labels();
    let done = match what {
        Labelled::Nothing => return Ok(()),
        Labelled::Chat(chat_id) => {
            let chat: Jid = shared.store(move |store| store.chat_jid(chat_id)).await?.parse().map_err(|_| REFUSED)?;
            if on { labels.add_chat_label(id, &chat).await } else { labels.remove_chat_label(id, &chat).await }
        }
        Labelled::Message(message_id) => {
            let target = shared.store(move |store| store.target(message_id)).await?;
            let chat: Jid = target.chat.parse().map_err(|_| REFUSED)?;
            let message = MessageId::new(target.remote_id).map_err(|_| REFUSED)?;
            if on { labels.add_message_label(id, &chat, &message).await } else { labels.remove_message_label(id, &chat, &message).await }
        }
    };
    done.map_err(|_| REFUSED.into())
}

pub(super) async fn change(shared: &Shared, client: &Client, change: LabelChange) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let labels = client.labels();
    let mut new = String::new();
    match &change {
        LabelChange::New { name, on } => {
            // Lists that are not shown here have numbers as well.
            let all = labels.view_all().await.map_err(|_| REFUSED)?.labels;
            let largest = all.iter().filter_map(|label| label.id.parse::<u32>().ok()).max().unwrap_or(0);
            let here = shared.store(|store| store.free_label_id()).await?;
            let number = here.max(largest + 1);
            new = number.to_string();
            let mut label = ChatLabel::custom(new.clone(), name.clone());
            label.color = Some(number as i32 % 20);
            labels.write_label(&label).await.map_err(|_| REFUSED)?;
            let made = LabelChange::New { name: name.clone(), on: Labelled::Nothing };
            let id = new.clone();
            shared.store(move |store| store.change_label(&made, &id)).await?;
            put(shared, client, &new, *on, true).await?;
        }
        LabelChange::Rename { id, name } => {
            let all = labels.view_all().await.map_err(|_| REFUSED)?.labels;
            let mut label = all.into_iter().find(|label| label.id == *id).ok_or(REFUSED)?;
            label.name.clone_from(name);
            labels.write_label(&label).await.map_err(|_| REFUSED)?;
        }
        LabelChange::Delete { id } => labels.delete_label(id).await.map_err(|_| REFUSED)?,
        LabelChange::Put { id, what, on } => put(shared, client, id, *what, *on).await?,
    }
    shared.store(move |store| store.change_label(&change, &new)).await
}

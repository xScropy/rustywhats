//! Scheduled messages. WhatsApp holds them where the account allows it;
//! otherwise RustyWhats sends them itself at the time.

use std::sync::Arc;

use whatsapp_rust::features::{ScheduledAcknowledgement, ScheduledError, ScheduledMessage, ScheduledRevealKey};
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Jid, MessageId, MessageRef};

use super::convert;
use super::session::{Shared, now};
use crate::link::Update;
use crate::store::later::{Later, Plan};
use crate::store::sync::Incoming;

/// Sends what is due and hands new ones over. Called every few seconds.
pub(super) async fn tick(shared: &Arc<Shared>, client: &Arc<Client>) {
    if let Ok(true) = shared.store(|store| store.find_missed(now())).await {
        shared.diary.note(format_args!("a scheduled message missed its time"));
        let text = "A scheduled message missed its time. Click the clock beside the message box to decide.";
        (shared.notify)(Update::Notice(text.into()));
        shared.changed();
    }
    if !client.is_logged_in() {
        return;
    }
    for later in shared.store(|store| store.due_here(now())).await.unwrap_or_default() {
        let remote_id = client.generate_message_id().to_string();
        if let Ok(true) = shared.store(move |store| store.release(later.id, &remote_id, now())).await {
            shared.diary.note(format_args!("scheduled message queued"));
            shared.changed();
            shared.outbox.notify_one();
        }
    }
    for later in shared.store(|store| store.scheduled()).await.unwrap_or_default() {
        if later.plan == Plan::New {
            let (id, plan) = (later.id, hand_over(shared, client, later).await);
            if let Some(plan) = plan {
                let _ = shared.store(move |store| store.set_plan(id, plan)).await;
            }
            shared.changed();
        }
    }
}

/// Asks WhatsApp to hold a message. Returns who sends it, or nothing while
/// that is unsure.
async fn hand_over(shared: &Shared, client: &Client, later: Later) -> Option<Plan> {
    let Ok(chat) = later.jid.parse::<Jid>() else { return Some(Plan::Here) };
    let text = wa::Message::text(later.text.clone());
    let Ok(mut prepared) = client.scheduled().prepare(chat, text, later.send_at.max(0) as u64) else {
        return Some(Plan::Here);
    };
    let remote_id = prepared.message_ref().ok()?.id().to_string();
    let reveal_id = prepared.reveal_key_id().to_owned();
    shared.store(move |store| store.hand_over(later.id, &remote_id, &reveal_id)).await.ok()?;
    match prepared.publish().await {
        Ok(result) => match result.acknowledgement {
            ScheduledAcknowledgement::Accepted => {
                shared.diary.note(format_args!("whatsapp holds a scheduled message"));
                Some(Plan::WhatsApp)
            }
            ScheduledAcknowledgement::Rejected { .. } => Some(Plan::Here),
            _ => None,
        },
        // It may have left before the fault, so it is not sent again.
        Err(ScheduledError::Send(_)) => {
            shared.diary.note(format_args!("scheduling unsure"));
            None
        }
        Err(_) => {
            shared.diary.note(format_args!("scheduling not available, will send from here"));
            Some(Plan::Here)
        }
    }
}

pub(super) async fn cancel(shared: &Shared, client: &Client, id: i64) -> Result<(), String> {
    let Some(later) = shared.store(move |store| store.scheduled_one(id)).await? else { return Ok(()) };
    let held = matches!(later.plan, Plan::WhatsApp | Plan::Unsure) && later.send_at > now();
    if held {
        let problem = "WhatsApp did not confirm. The message may still be sent; try again, or cancel it on your phone.";
        if !client.is_logged_in() {
            return Err("Not connected. Try again in a moment.".into());
        }
        let chat = later.jid.parse::<Jid>().map_err(|_| problem)?;
        let remote_id = MessageId::try_from(later.remote_id).map_err(|_| problem)?;
        let target = MessageRef::new(&chat, remote_id, None, true).map_err(|_| problem)?;
        let result = client.scheduled().unschedule(&target, &later.reveal_id).await.map_err(|_| problem)?;
        if result.acknowledgement != ScheduledAcknowledgement::Accepted {
            return Err(problem.into());
        }
    }
    shared.store(move |store| store.unschedule(id)).await?;
    shared.changed();
    Ok(())
}

/// WhatsApp says what became of a message it was holding.
pub(super) async fn posted(shared: &Arc<Shared>, reveal_id: &str, sent: bool) {
    if !sent {
        shared.diary.note(format_args!("whatsapp could not send a scheduled message"));
        (shared.notify)(Update::Notice("WhatsApp could not send a scheduled message.".into()));
        return;
    }
    let id = reveal_id.to_owned();
    if let Ok(true) = shared.store(move |store| store.was_posted(&id)).await {
        shared.changed();
        return;
    }
    // Scheduled on another of your devices, which sent its key along.
    let id = reveal_id.to_owned();
    if let Ok(Some((_, Some(key)))) = shared.store(move |store| store.sealed(&id)).await {
        revealed(shared, reveal_id, &key, None).await;
    }
}

/// A scheduled message from someone arrives locked, and is kept until then.
pub(super) fn sealed(inbound: &InboundMessage) -> Option<(String, Incoming, Option<Vec<u8>>)> {
    let reveal_id = inbound.scheduled_message()?.reveal_key_id().to_owned();
    let key = inbound.scheduled_metadata().and_then(|metadata| metadata.reveal_key.as_ref());
    Some((reveal_id, convert::locked(inbound)?, key.map(|key| key.as_bytes().to_vec())))
}

/// Its key has arrived: the message joins its chat.
pub(super) async fn revealed(shared: &Arc<Shared>, reveal_id: &str, key: &[u8], at: Option<i64>) {
    let id = reveal_id.to_owned();
    let Ok(Some((kept, _))) = shared.store(move |store| store.sealed(&id)).await else { return };
    let opened = (|| {
        let locked = convert::decode(kept.payload.as_deref()?)?;
        let key = ScheduledRevealKey::from_bytes(key.try_into().ok()?);
        let message = ScheduledMessage::from_message(&locked)?.open(&key).ok()?;
        convert::unlocked(kept.clone(), &message, at.unwrap_or_else(now), &shared.own())
    })();
    let Some(message) = opened else {
        shared.diary.note(format_args!("a scheduled message could not be opened"));
        return;
    };
    let id = reveal_id.to_owned();
    let news = shared
        .store(move |store| {
            let news = store.save_with_news(&[message], now())?;
            store.drop_sealed(&id)?;
            Ok(news)
        })
        .await;
    if let Ok(news) = news {
        if !news.is_empty() {
            (shared.notify)(Update::News(news));
        }
        shared.changed();
    }
}

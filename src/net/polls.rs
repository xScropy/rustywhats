//! Votes in polls. They travel locked with a secret that came with the poll.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::poll::{PollVoteCiphertext, compute_option_hash};
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use whatsapp_rust::wacore::reporting_token::extract_message_secret;
use whatsapp_rust::wacore::types::message::AddressingMode;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::wacore::event::decrypt_event_response_with_secret;
use whatsapp_rust::{EventResponseType, Jid};

use super::convert;
use super::session::{Shared, now};
use crate::store::Kind;
use crate::text::parts;

pub(super) struct Vote {
    pub chat: String,
    pub poll: String,
    pub voter: String,
    pub choices: Vec<usize>,
    pub time: i64,
}

/// What is needed to read or cast votes in a stored poll.
struct Known {
    chat: Jid,
    remote_id: String,
    creator: Jid,
    secret: Vec<u8>,
    options: Vec<String>,
    most: u32,
}

pub(super) fn is_vote(item: &InboundMessage) -> bool {
    let base = item.message.get_base_message();
    base.poll_update_message.is_set() || base.enc_event_response_message.is_set()
}

async fn known(shared: &Shared, client: &Client, message_id: i64) -> Option<Known> {
    let (target, media) =
        shared.store(move |store| Ok((store.target(message_id)?, store.media(message_id)?))).await.ok()?;
    let message = convert::decode(target.payload.as_deref()?)?;
    let secret = extract_message_secret(&message)?.to_vec();
    let chat: Jid = target.chat.parse().ok()?;
    let creator = if !target.outgoing {
        target.sender.parse().ok()?
    } else if chat.is_group()
        && client.groups().routing_info(&chat).await.is_ok_and(|group| group.addressing_mode == AddressingMode::Lid)
    {
        // Such a group knows you by your private id only.
        client.lid()?.to_non_ad()
    } else {
        client.pn()?.to_non_ad()
    };
    let answers = if target.kind == Kind::Event { parts::event_answers() } else { media.extra };
    let (most, options) = parts::poll(&answers)?;
    Some(Known { chat, remote_id: target.remote_id, creator, secret, options, most })
}

/// The answers to an event, in the order they are shown.
const ANSWERS: [EventResponseType; 3] = [EventResponseType::GOING, EventResponseType::MAYBE, EventResponseType::NOT_GOING];

/// Someone's answer to an event, unlocked.
async fn answer(shared: &Shared, client: &Client, item: &InboundMessage) -> Option<Vote> {
    let update = item.message.get_base_message().enc_event_response_message.as_option()?;
    let source = &item.info.source;
    let (chat, event) = (convert::chat_address(&source.chat)?, update.event_creation_message_key.as_option()?.id.clone()?);
    let (place, id) = (chat.clone(), event.clone());
    let message_id = shared.store(move |store| store.find_remote(&place, &id)).await.ok()??;
    let known = known(shared, client, message_id).await?;
    let unlock = |creator: &Jid, sender: &Jid| {
        let (payload, iv) = (update.enc_payload.as_deref()?, update.enc_iv.as_deref()?);
        let (creator, sender) = (creator.to_non_ad_string(), sender.to_non_ad_string());
        decrypt_event_response_with_secret(payload, iv, &known.secret, &event, &creator, &sender).ok()
    };
    // Which of their addresses it was locked with depends on the chat.
    let others = [Some(&source.sender), source.sender_alt.as_ref()];
    let found = others.into_iter().flatten().find_map(|sender| unlock(&known.creator, sender))?;
    let choices = ANSWERS.iter().position(|answer| Some(*answer) == found.response).into_iter().collect();
    let voter = if source.is_from_me { "me".into() } else { source.sender.to_non_ad_string() };
    let time = found.timestamp_ms.map_or(item.info.timestamp.as_secs(), |ms| ms / 1000);
    Some(Vote { chat, poll: event, voter, choices, time })
}

/// The votes among newly arrived messages, unlocked. One for a poll that is
/// not known here says nothing.
pub(super) async fn votes(shared: &Shared, client: &Client, batch: &[InboundMessage]) -> Vec<Vote> {
    let mut found = Vec::new();
    for item in batch {
        let base = item.message.get_base_message();
        if base.enc_event_response_message.is_set() {
            match answer(shared, client, item).await {
                Some(vote) => found.push(vote),
                None => shared.diary.note(format_args!("an answer to an event could not be read")),
            }
            continue;
        }
        let Some(update) = base.poll_update_message.as_option() else { continue };
        let vote = async {
            let key = update.poll_creation_message_key.as_option()?;
            let locked = update.vote.as_option()?;
            let source = &item.info.source;
            let (chat, poll) = (convert::chat_address(&source.chat)?, key.id.clone()?);
            let (place, id) = (chat.clone(), poll.clone());
            let message_id = shared.store(move |store| store.find_remote(&place, &id)).await.ok()??;
            let known = known(shared, client, message_id).await?;
            let locked = PollVoteCiphertext {
                enc_payload: locked.enc_payload.as_deref()?,
                enc_iv: locked.enc_iv.as_deref()?,
            };
            let polls = client.polls();
            let hashes = polls.decrypt_vote_raw(locked, &known.secret, &poll, &known.creator, &source.sender).await.ok()?;
            let voter = if source.is_from_me { "me".into() } else { source.sender.to_non_ad_string() };
            let time = update.sender_timestamp_ms.map_or(item.info.timestamp.as_secs(), |ms| ms / 1000);
            Some(Vote { chat, poll, voter, choices: chosen(&known.options, &hashes), time })
        };
        match vote.await {
            Some(vote) => found.push(vote),
            None => shared.diary.note(format_args!("a vote could not be read")),
        }
    }
    found
}

/// Places of the options a vote names by their fingerprints.
pub(super) fn chosen(options: &[String], hashes: &[Vec<u8>]) -> Vec<usize> {
    let is_chosen = |option: &String| hashes.iter().any(|hash| hash[..] == compute_option_hash(option)[..]);
    options.iter().enumerate().filter(|(_, option)| is_chosen(option)).map(|(at, _)| at).collect()
}

pub(super) async fn vote(shared: &Shared, client: &Client, message_id: i64, choices: Vec<usize>) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let known = known(shared, client, message_id).await.ok_or("Answer this one on your phone.")?;
    if shared.store(move |store| store.target(message_id)).await?.kind == Kind::Event {
        let answer = choices.first().and_then(|at| ANSWERS.get(*at)).ok_or("Choose another answer instead.")?;
        let sent = client.events().respond_raw(known.chat.clone(), &known.remote_id, &known.creator, &known.secret, *answer, None).await;
        sent.map_err(|_| "Your answer was not sent.")?;
        let chat = known.chat.to_non_ad_string();
        return shared.store(move |store| store.vote(&chat, &known.remote_id, "me", &choices, now())).await;
    }
    if known.most > 0 && choices.len() > known.most as usize {
        return Err(format!("You can choose up to {}.", known.most));
    }
    let names: Vec<String> = choices.iter().filter_map(|at| known.options.get(*at).cloned()).collect();
    let sent = client.polls().vote_raw(known.chat.clone(), &known.remote_id, &known.creator, &known.secret, &names).await;
    if sent.is_err() {
        shared.diary.note(format_args!("vote not sent"));
        return Err("Your vote was not sent.".into());
    }
    let chat = known.chat.to_non_ad_string();
    shared.store(move |store| store.vote(&chat, &known.remote_id, "me", &choices, now())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vote_is_matched_by_fingerprint() {
        let options: Vec<String> = ["بيتزا", "كشري", "Sushi"].map(str::to_owned).to_vec();
        let hash = |name: &str| compute_option_hash(name).to_vec();
        assert_eq!(chosen(&options, &[hash("Sushi"), hash("بيتزا")]), [0, 2]);
        assert!(chosen(&options, &[]).is_empty() && chosen(&options, &[hash("else"), vec![1]]).is_empty());
    }
}

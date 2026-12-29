//! Communities: groups that belong together, with one place where their
//! admins write to everybody.

use std::collections::HashSet;

use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{ChatTheme, CreateCommunityOptions, Jid};

use super::groups;
use super::session::{Shared, now};
use crate::link::{Community, CommunityChange, Part, Update};
use crate::store::sync::Incoming;
use crate::store::{Kind, Media, Status};

const OFFLINE: &str = "Not connected. Try again in a moment.";
const REFUSED: &str = "WhatsApp did not take the change. You may need to be an admin.";

/// Tells which communities you are in, and their groups.
pub(super) async fn load(shared: &Shared, client: &Client) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err(OFFLINE.into());
    }
    let lost = "The communities were not received. Try again.";
    let all = client.community().fetch_participating_metadata().await.map_err(|_| lost)?;
    let mine: HashSet<Jid> = client.groups().list_participating().await.map_err(|_| lost)?.into_iter().map(|group| group.id).collect();
    let own = shared.own();
    let mut found = Vec::with_capacity(all.len());
    for (jid, group) in all {
        let parts = client.community().get_subgroups(&jid).await.unwrap_or_default();
        let part = |one: whatsapp_rust::CommunitySubgroup| Part {
            joined: mine.contains(&one.id),
            jid: one.id.to_non_ad_string(),
            name: one.subject,
            people: one.participant_count.unwrap_or(0),
            announcements: one.is_default_sub_group,
        };
        let mut parts: Vec<Part> = parts.into_iter().map(part).collect();
        parts.sort_by_key(|part| (!part.announcements, !part.joined, part.name.to_lowercase()));
        found.push(Community {
            jid: jid.to_non_ad_string(),
            name: group.subject.clone().unwrap_or_default(),
            admin: groups::rights(&group, &own).admin,
            parts,
        });
    }
    found.sort_by_key(|one| one.name.to_lowercase());
    (shared.notify)(Update::Communities(found));
    Ok(())
}

pub(super) async fn change(shared: &Shared, client: &Client, change: CommunityChange) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err(OFFLINE.into());
    }
    let community = client.community();
    let address = |jid: &str| jid.parse::<Jid>().map_err(|_| REFUSED.to_owned());
    let done = match &change {
        CommunityChange::New(name) => {
            let options = CreateCommunityOptions::new(name.clone()).map_err(|_| "This name is too long.")?;
            community.create(options).await.map(drop).map_err(|_| "The community was not made. Try again.".to_owned())
        }
        CommunityChange::Add { community: to, group } => {
            let answer = community.link_subgroups(address(to)?, &[address(group)?]).await;
            match answer {
                Ok(answer) if answer.failed_groups.is_empty() => Ok(()),
                _ => Err("The group was not added. You must be an admin of both the group and the community.".into()),
            }
        }
        CommunityChange::Remove { community: from, group } => {
            let answer = community.unlink_subgroups(address(from)?, &[address(group)?], false).await;
            match answer {
                Ok(answer) if answer.failed_groups.is_empty() => Ok(()),
                _ => Err(REFUSED.to_owned()),
            }
        }
        CommunityChange::Join { community: of, group } => {
            let joined = community.join_subgroup(address(of)?, address(group)?).await;
            let joined = joined.map_err(|_| "You could not join. An admin may have to let you in.")?;
            return groups::keep(shared, client, &joined.id, joined.subject.clone().unwrap_or_default()).await;
        }
    };
    let loaded = load(shared, client).await;
    done.and(loaded)
}

/// Comments on a message of the admins. It is shown like a reply.
pub(super) async fn comment(shared: &Shared, client: &Client, message_id: i64, text: String) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err(OFFLINE.into());
    }
    let target = shared.store(move |store| store.target(message_id)).await?;
    let chat: Jid = target.chat.parse().map_err(|_| REFUSED)?;
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(target.chat.clone());
    key.from_me = Some(target.outgoing);
    key.id = Some(target.remote_id.clone());
    key.participant = (!target.outgoing).then(|| target.sender.clone());
    let sent = client.comments().send_text_raw(chat, key, &text).await;
    let sent = sent.map_err(|_| "The comment was not sent. It is only possible on messages that arrived while RustyWhats was linked.")?;
    let remote_id = sent.message_id.to_string();
    shared
        .store(move |store| {
            let quote = store.quote_remote(&target.chat, &target.remote_id)?;
            store.save_incoming(&[Incoming {
                chat: target.chat,
                is_group: true,
                sender: "me".into(),
                push_name: String::new(),
                remote_id,
                time: now(),
                outgoing: true,
                status: Status::Sent,
                kind: Kind::Text,
                text,
                payload: None,
                thumb: None,
                media: Media::default(),
                quote,
                forwarded: false,
                mentions: Vec::new(),
                unread: false,
            }])
        })
        .await
        .map(drop)
}

/// Gives everyone in a chat this look, or takes it away.
pub(super) async fn look(shared: &Shared, client: &Client, chat_id: i64, look: Option<(&'static str, u32)>) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err(OFFLINE.into());
    }
    let chat = shared.store(move |store| store.chat_jid(chat_id)).await?;
    let jid: Jid = chat.parse().map_err(|_| REFUSED)?;
    let themes = client.chat_themes();
    let sent = match look {
        Some((name, _)) => themes.set(jid, ChatTheme::color_scheme(name)).await,
        None => themes.clear(jid).await,
    };
    sent.map_err(|_| "The look was not sent.")?;
    shared.store(move |store| store.set_look(&chat, look.map(|(_, color)| color))).await
}

/// The colour a look of WhatsApp's is named after.
pub(super) fn named_color(name: &str) -> Option<u32> {
    let name = name.to_lowercase();
    let known = [
        ("royal", 0x3050C8),
        ("emerald", 0x109868),
        ("purple", 0x7848B8),
        ("violet", 0x7848B8),
        ("pink", 0xC84888),
        ("rose", 0xC84868),
        ("red", 0xC04040),
        ("orange", 0xD07020),
        ("yellow", 0xB89010),
        ("gold", 0xB89010),
        ("teal", 0x108888),
        ("cyan", 0x1090A8),
        ("green", 0x208858),
        ("blue", 0x2878C8),
    ];
    known.into_iter().find(|(word, _)| name.contains(word)).map(|(_, color)| color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_of_whatsapp_get_a_colour_like_theirs() {
        assert_eq!(named_color("Royal-Blue@Tonal"), Some(0x3050C8));
        assert_eq!(named_color("Default-Blue@Minimal"), Some(0x2878C8));
        assert_eq!(named_color("something new"), None);
    }
}

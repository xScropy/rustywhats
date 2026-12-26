//! Who is in a group, and changing that.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::types::wire_enums::MemberAddMode;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::{GroupMetadata, GroupSubject, Jid};

use super::convert;
use super::session::{Shared, now};
use crate::link::{GroupChange, Update};
use crate::store::groups::Rights;

/// Asks who is in a group, unless that was done lately.
pub(super) async fn load_members(shared: &Shared, client: &Client, chat_id: i64) {
    let Ok(chat) = shared.store(move |store| store.chat_jid(chat_id)).await else { return };
    let Ok(jid) = chat.parse::<Jid>() else { return };
    if !jid.is_group() || !client.is_logged_in() {
        return;
    }
    if let Ok(mut asked) = shared.members_asked.lock() {
        // Opening the same group again and again must not ask each time.
        let lately = asked.insert(chat_id, now()).is_some_and(|at| at + 600 > now());
        if lately {
            return;
        }
    }
    let Ok(group) = client.groups().fetch_metadata(&jid).await else {
        shared.forget_members(chat_id);
        shared.diary.note(format_args!("group members not received"));
        return;
    };
    let mut aliases = Vec::new();
    let mut people = Vec::with_capacity(group.participants.len());
    let mut admins = Vec::new();
    for member in &group.participants {
        let others = [&member.phone_number, &member.lid];
        aliases.extend(others.into_iter().flatten().filter_map(|other| convert::alias(&member.jid, other)));
        people.push(member.jid.to_non_ad_string());
        if member.is_admin() {
            admins.push(member.jid.to_non_ad_string());
        }
    }
    let own = shared.own();
    let rights = rights(&group, &own);
    let lasts = group.ephemeral.as_ref().and_then(|ephemeral| ephemeral.expiration).unwrap_or(0);
    let stored = shared
        .store(move |store| {
            store.learn_aliases(&aliases)?;
            store.set_members(&chat, &people, &own)?;
            store.set_admins(&chat, &admins, rights)?;
            store.set_lasts(&chat, lasts)
        })
        .await;
    if stored.is_ok() {
        shared.changed();
    }
}

fn rights(group: &GroupMetadata, own: &[String]) -> Rights {
    let is_me = |jid: &Jid| own.contains(&jid.to_non_ad_string());
    let me = group.participants.iter().find(|member| {
        is_me(&member.jid) || member.phone_number.as_ref().is_some_and(is_me) || member.lid.as_ref().is_some_and(is_me)
    });
    let Some(me) = me else { return Rights::default() };
    let admin = me.is_admin();
    let all_add = group.member_add_mode == Some(MemberAddMode::AllMemberAdd);
    Rights { known: true, admin, rename: admin || !group.is_locked, add: admin || all_add }
}

pub(super) async fn change(shared: &Shared, client: &Client, chat_id: i64, change: GroupChange) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    let refused = "WhatsApp did not take the change. You may need to be an admin.";
    let chat = shared.store(move |store| store.chat_jid(chat_id)).await?;
    let jid: Jid = chat.parse().map_err(|_| refused)?;
    let groups = client.groups();
    let people = |people: &[String]| people.iter().filter_map(|person| person.parse::<Jid>().ok()).collect::<Vec<_>>();
    let answers = match &change {
        GroupChange::Rename(name) => {
            let subject = GroupSubject::new(name).map_err(|_| "This name is too long.")?;
            groups.set_subject(&jid, subject).await.map_err(|_| refused)?;
            let name = Some(name.clone());
            let state = crate::store::sync::ChatState { name, ..Default::default() };
            return shared.store(move |store| store.set_chat_state(&chat, &state)).await;
        }
        GroupChange::Link => {
            let link = groups.get_invite_link(&jid, false).await.map_err(|_| "Only admins can share the invite link.")?;
            let link = if link.starts_with("http") { link } else { format!("https://chat.whatsapp.com/{link}") };
            (shared.notify)(Update::InviteLink(link));
            return Ok(());
        }
        GroupChange::Leave => {
            groups.leave(&jid).await.map_err(|_| "You are still in the group. Try again.")?;
            (shared.notify)(Update::Notice("You left the group. Its messages stay on this computer.".into()));
            return shared.store(move |store| store.set_admins(&chat, &[], Rights::default())).await;
        }
        GroupChange::Add(new) => groups.add_participants(&jid, &people(new)).await,
        GroupChange::Remove(person) => groups.remove_participants(&jid, &people(std::slice::from_ref(person))).await,
        GroupChange::Admin(person, true) => groups.promote_participants(&jid, &people(std::slice::from_ref(person))).await,
        GroupChange::Admin(person, false) => groups.demote_participants(&jid, &people(std::slice::from_ref(person))).await,
    };
    let answers = answers.map_err(|_| refused)?;
    let left_out = answers.iter().filter(|answer| !answer.is_ok()).count();
    shared.forget_members(chat_id);
    load_members(shared, client, chat_id).await;
    match (left_out, change) {
        (0, _) => Ok(()),
        (count, GroupChange::Add(_)) => {
            Err(format!("{count} could not be added: they only join by an invite link. Send it to them."))
        }
        _ => Err(refused.into()),
    }
}

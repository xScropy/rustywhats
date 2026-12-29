//! Who is in a group, and changing that.

use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::types::wire_enums::MemberAddMode;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::{
    GroupCreateOptions, GroupDescription, GroupMetadata, GroupParticipantOptions, GroupSubject, Jid, JoinGroupResult, MemberLinkMode,
    MembershipApprovalMode, PreviousDescription,
};

use super::convert;
use super::session::{Shared, now};
use crate::link::{GroupChange, Invite, Update};
use crate::store::groups::{Rights, Rule, Rules};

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
    let community = group.parent_group_jid.as_ref().map(|jid| jid.to_non_ad_string()).unwrap_or_default();
    let announcements = group.is_default_sub_group;
    let (rules, description) = (rules(&group), group.description.clone().unwrap_or_default());
    let stored = shared
        .store(move |store| {
            store.learn_aliases(&aliases)?;
            store.set_about(&chat, &description, rules)?;
            store.set_community(&chat, &community, announcements)?;
            store.set_members(&chat, &people, &own)?;
            store.set_admins(&chat, &admins, rights)?;
            store.set_lasts(&chat, lasts)
        })
        .await;
    if stored.is_ok() {
        shared.changed();
    }
}

fn rules(group: &GroupMetadata) -> Rules {
    let mut rules = Rules::default();
    for (rule, on) in [
        (Rule::Announce, group.is_announcement),
        (Rule::Locked, group.is_locked),
        (Rule::AllAdd, group.member_add_mode == Some(MemberAddMode::AllMemberAdd)),
        (Rule::AllLink, group.member_link_mode == Some(MemberLinkMode::AllMemberLink)),
        (Rule::Approval, group.membership_approval),
        (Rule::History, group.has_group_history),
    ] {
        rules.set(rule, on);
    }
    rules
}

fn parse_all(people: &[String]) -> Vec<Jid> {
    people.iter().filter_map(|person| person.parse().ok()).collect()
}

/// Keeps a group you have just come into, and shows it.
pub(super) async fn keep(shared: &Shared, client: &Client, jid: &Jid, name: String) -> Result<(), String> {
    let address = jid.to_non_ad_string();
    let kept = address.clone();
    let chat_id = shared.store(move |store| store.upsert_chat(&kept, &name, true)).await?;
    load_members(shared, client, chat_id).await;
    shared.changed();
    (shared.notify)(Update::Joined { jid: address });
    Ok(())
}

pub(super) async fn create(shared: &Shared, client: &Client, name: String, people: Vec<String>) -> Result<(), String> {
    if !client.is_logged_in() {
        return Err("Not connected. Try again in a moment.".into());
    }
    GroupSubject::new(&name).map_err(|_| "This name is too long.")?;
    let people = parse_all(&people).into_iter().map(GroupParticipantOptions::new).collect();
    let options = GroupCreateOptions::new(name.clone()).with_participants(people);
    let made = client.groups().create_group(options).await.map_err(|_| "The group was not made. Try again.")?;
    keep(shared, client, &made.metadata.id, name).await
}

pub(super) async fn look(shared: &Shared, client: &Client, code: String) -> Result<(), String> {
    let gone = "This invite link no longer works.";
    let group = client.groups().get_invite_info(&code).await.map_err(|_| gone)?;
    (shared.notify)(Update::Invite(Invite {
        code,
        name: group.subject.clone().unwrap_or_default(),
        description: group.description.clone().unwrap_or_default(),
        members: group.participant_count.map_or(group.participants.len(), |count| count as usize),
        asks: group.membership_approval,
    }));
    Ok(())
}

pub(super) async fn join(shared: &Shared, client: &Client, code: String) -> Result<(), String> {
    let groups = client.groups();
    match groups.join_with_invite_code(&code).await.map_err(|_| "You could not join this group.")? {
        JoinGroupResult::PendingApproval(_) => {
            (shared.notify)(Update::Notice("The admins were asked to let you in.".into()));
            Ok(())
        }
        JoinGroupResult::Joined(jid) => {
            let name = groups.fetch_metadata(&jid).await.ok().and_then(|group| group.subject).unwrap_or_default();
            keep(shared, client, &jid, name).await
        }
    }
}

pub(super) async fn requests(shared: &Shared, client: &Client, chat_id: i64) {
    let Ok(chat) = shared.store(move |store| store.chat_jid(chat_id)).await else { return };
    let Ok(jid) = chat.parse::<Jid>() else { return };
    if let Ok(asking) = client.groups().get_membership_requests(&jid).await {
        let people = asking.iter().map(|one| one.jid.to_non_ad_string()).collect();
        (shared.notify)(Update::Requests { chat_id, people });
    }
}

async fn set_rule(client: &Client, jid: &Jid, rule: Rule, on: bool) -> bool {
    let groups = client.groups();
    let done = match rule {
        Rule::Announce => groups.set_announce(jid, on).await,
        Rule::Locked => groups.set_locked(jid, on).await,
        Rule::AllAdd => groups.set_member_add_mode(jid, if on { MemberAddMode::AllMemberAdd } else { MemberAddMode::AdminAdd }).await,
        Rule::AllLink => groups.set_member_link_mode(jid, if on { MemberLinkMode::AllMemberLink } else { MemberLinkMode::AdminLink }).await,
        Rule::Approval => groups.set_membership_approval(jid, if on { MembershipApprovalMode::On } else { MembershipApprovalMode::Off }).await,
        Rule::History => groups.set_group_history(jid, on).await,
    };
    done.is_ok()
}

pub(super) fn rights(group: &GroupMetadata, own: &[String]) -> Rights {
    let is_me = |jid: &Jid| own.contains(&jid.to_non_ad_string());
    let me = group.participants.iter().find(|member| {
        is_me(&member.jid) || member.phone_number.as_ref().is_some_and(is_me) || member.lid.as_ref().is_some_and(is_me)
    });
    let Some(me) = me else { return Rights::default() };
    let admin = me.is_admin();
    let all_add = group.member_add_mode == Some(MemberAddMode::AllMemberAdd);
    Rights { known: true, admin, rename: admin || !group.is_locked, add: admin || all_add }
}

/// Reads the group again, however lately that was done.
async fn renew(shared: &Shared, client: &Client, chat_id: i64) -> Result<(), String> {
    shared.forget_members(chat_id);
    load_members(shared, client, chat_id).await;
    Ok(())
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
        GroupChange::Describe(text) => {
            let text = match text.is_empty() {
                true => None,
                false => Some(GroupDescription::new(text).map_err(|_| "This description is too long.")?),
            };
            groups.set_description(&jid, text, PreviousDescription::Resolve).await.map_err(|_| refused)?;
            return renew(shared, client, chat_id).await;
        }
        GroupChange::Picture(picture) => {
            let done = match picture {
                Some(picture) => groups.set_profile_picture(&jid, picture.clone()).await,
                None => groups.remove_profile_picture(&jid).await,
            };
            done.map_err(|_| refused)?;
            let address = chat.clone();
            shared.store(move |store| store.expire_picture(&address)).await?;
            (shared.notify)(Update::Face { jid: chat });
            return Ok(());
        }
        GroupChange::Rule(rule, on) => {
            let done = set_rule(client, &jid, *rule, *on).await;
            renew(shared, client, chat_id).await?;
            return if done { Ok(()) } else { Err(refused.into()) };
        }
        GroupChange::Label(label) => {
            groups.update_member_label(&jid, label.as_str()).await.map_err(|_| "Your label was not changed.")?;
            (shared.notify)(Update::Notice("Your label in this group is changed.".into()));
            return Ok(());
        }
        GroupChange::Answer(person, let_in) => {
            let people = people(std::slice::from_ref(person));
            let done = match let_in {
                true => groups.approve_membership_requests(&jid, &people).await,
                false => groups.reject_membership_requests(&jid, &people).await,
            };
            done.map_err(|_| refused)?;
            return renew(shared, client, chat_id).await;
        }
        GroupChange::Link | GroupChange::ResetLink => {
            let link = groups.get_invite_link(&jid, change == GroupChange::ResetLink).await.map_err(|_| "Only admins can share the invite link.")?;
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

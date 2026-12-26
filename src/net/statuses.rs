//! Posting statuses, to the people the phone's own setting allows.

use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::sync_action_value::status_privacy_action::StatusDistributionMode;
use whatsapp_rust::{Jid, MessageId, StatusPrivacySetting, StatusSendOptions};

use super::session::Shared;
use crate::store::people::Person;
use crate::store::statuses::Audience;

/// Who the phone says may see statuses, as far as it has told this computer.
/// Nothing means the user has to choose; it is never guessed.
pub(super) async fn audience(shared: &Shared, client: &Client) -> Option<(Audience, Vec<String>)> {
    let action = client.status().audience()?;
    let contacts = shared.store(|store| store.saved_contacts()).await.ok()?;
    let mut listed = Vec::new();
    for jid in &action.user_jid {
        let jid = jid.clone();
        listed.push(shared.store(move |store| store.person(&jid)).await.ok()?.jid);
    }
    choose(action.mode?.as_known()?, contacts, listed)
}

fn choose(mode: StatusDistributionMode, contacts: Vec<Person>, listed: Vec<String>) -> Option<(Audience, Vec<String>)> {
    let contacts = contacts.into_iter().map(|person| person.jid);
    match mode {
        StatusDistributionMode::CONTACTS => Some((Audience::Contacts, contacts.collect())),
        StatusDistributionMode::DENY_LIST => {
            Some((Audience::ContactsExcept, contacts.filter(|jid| !listed.contains(jid)).collect()))
        }
        StatusDistributionMode::ALLOW_LIST => Some((Audience::Only, listed)),
        _ => None,
    }
}

fn options(audience: Audience) -> StatusSendOptions {
    StatusSendOptions::default().with_privacy(match audience {
        Audience::Contacts => StatusPrivacySetting::Contacts,
        Audience::ContactsExcept => StatusPrivacySetting::DenyList,
        Audience::Only => StatusPrivacySetting::AllowList,
    })
}

fn addresses(people: &[String]) -> Vec<Jid> {
    people.iter().filter_map(|person| person.parse().ok()).collect()
}

/// Returns whether trying again could help.
pub(super) async fn post(
    client: &Client,
    message: wa::Message,
    remote_id: MessageId,
    (audience, people): (Audience, Vec<String>),
) -> Result<(), bool> {
    let options = options(audience).with_message_id(remote_id);
    match client.status().send_raw(message, &addresses(&people), options).await {
        Ok(_) => Ok(()),
        Err(SendError::InvalidRequest(_) | SendError::NoRecipientDevice(_)) => Err(false),
        Err(_) => Err(true),
    }
}

pub(super) async fn revoke(client: &Client, remote_id: MessageId, to: (Audience, Vec<String>)) -> Result<(), String> {
    let sent = client.status().revoke(remote_id, &addresses(&to.1), options(to.0)).await;
    sent.map(drop).map_err(|_| "The status was not deleted.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_goes_only_where_the_phone_allows() {
        let people = |jids: &[&str]| -> Vec<Person> {
            jids.iter().map(|jid| Person { jid: jid.to_string(), ..Default::default() }).collect()
        };
        let list = |jids: &[&str]| -> Vec<String> { jids.iter().map(|jid| jid.to_string()).collect() };
        let ask = |mode, listed: &[&str]| choose(mode, people(&["a", "b", "c"]), list(listed));
        use StatusDistributionMode::*;
        assert_eq!(ask(CONTACTS, &["b"]), Some((Audience::Contacts, list(&["a", "b", "c"]))));
        assert_eq!(ask(DENY_LIST, &["b"]), Some((Audience::ContactsExcept, list(&["a", "c"]))));
        assert_eq!(ask(ALLOW_LIST, &["b"]), Some((Audience::Only, list(&["b"]))));
        assert_eq!((ask(CLOSE_FRIENDS, &["b"]), ask(CUSTOM_LIST, &["b"])), (None, None), "the user is asked");
    }
}

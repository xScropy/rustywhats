//! Clearing and deleting chats, and what a group says about itself.

use rustywhats::store::chats::ChatChange;
use rustywhats::store::groups::{Rule, Rules};
use rustywhats::store::{Kind, NewMessage, Store};
use rustywhats::text::links::invite_code;

const SARA: &str = "966500000001@s.whatsapp.net";
const OMAR: &str = "966500000002@s.whatsapp.net";

fn say(chat_id: i64, id: &str, file: Option<&str>) -> NewMessage {
    NewMessage {
        chat_id,
        sender: SARA.into(),
        remote_id: id.into(),
        time: 5,
        kind: if file.is_some() { Kind::Photo } else { Kind::Text },
        text: "findable".into(),
        file: file.map(str::to_owned),
        ..Default::default()
    }
}

#[test]
fn clearing_keeps_stars_other_chats_and_files_still_shown_elsewhere() {
    let mut store = Store::in_memory().unwrap();
    let (one, two) = (store.upsert_chat(SARA, "s", false).unwrap(), store.upsert_chat(OMAR, "o", false).unwrap());
    let batch = [say(one, "1", None), say(one, "2", Some("own.jpg")), say(one, "3", Some("both.jpg")), say(two, "4", Some("both.jpg"))];
    store.insert_messages(&batch).unwrap();
    store.star(SARA, "1", true).unwrap();
    assert_eq!(store.newest_target(one).unwrap().unwrap().remote_id, "3");

    assert_eq!(store.empty_chat(one, false).unwrap(), ["own.jpg"]);
    let left: Vec<_> = store.page(one, None, 9).unwrap().into_iter().map(|message| message.remote_id).collect();
    assert_eq!((left, store.page(two, None, 9).unwrap().len()), (vec!["1".to_owned()], 1));
    assert_eq!((store.chats().unwrap().len(), store.search("findable", 9).unwrap().len()), (2, 2));

    store.change_chat(one, ChatChange::Delete).unwrap();
    assert_eq!(store.chats().unwrap().iter().map(|chat| chat.id).collect::<Vec<_>>(), [two]);
    assert_eq!(store.search("findable", 9).unwrap().len(), 1);
    assert!(store.newest_target(one).unwrap().is_none());
    assert_eq!(store.empty_chat(two, true).unwrap(), ["both.jpg"], "now nobody shows it");
}

#[test]
fn new_chats_take_the_time_chosen_for_all_and_old_ones_keep_theirs() {
    let mut store = Store::in_memory().unwrap();
    let before = store.open_person(SARA).unwrap();
    store.set_setting("account.lasts", "604800").unwrap();
    let after = store.open_person(OMAR).unwrap();
    assert_eq!((store.lasts(before).unwrap(), store.lasts(after).unwrap()), (0, 604_800));
    store.change_chat(before, ChatChange::Lasts(86_400)).unwrap();
    assert_eq!((store.lasts(before).unwrap(), store.open_person(SARA).unwrap()), (86_400, before));
}

#[test]
fn a_group_keeps_its_description_and_each_rule_by_itself() {
    let mut store = Store::in_memory().unwrap();
    let id = store.upsert_chat("1@g.us", "g", true).unwrap();
    let mut rules = Rules::default();
    for rule in Rule::ALL {
        rules.set(rule, true);
    }
    rules.set(Rule::Locked, false);
    store.set_about("1@g.us", "أهلا\nبيكم", rules).unwrap();
    let group = store.group(id).unwrap();
    assert_eq!(group.description, "أهلا\nبيكم");
    assert!(Rule::ALL.iter().all(|rule| group.rules.has(*rule) == (*rule != Rule::Locked)));
}

#[test]
fn only_a_real_invite_link_gives_a_code() {
    for link in ["https://chat.whatsapp.com/AbCdEf123456xyz", "chat.whatsapp.com/invite/AbCdEf123456xyz?mode=x"] {
        assert_eq!(invite_code(link).as_deref(), Some("AbCdEf123456xyz"), "{link}");
    }
    for link in ["https://example.com/AbCdEf123456xyz", "https://chat.whatsapp.com/", "https://chat.whatsapp.com/ab"] {
        assert_eq!(invite_code(link), None, "{link}");
    }
}

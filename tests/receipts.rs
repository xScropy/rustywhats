//! Who has seen a message, and forwarding.

use rustywhats::store::receipts::{Info, Times};
use rustywhats::store::sync::Incoming;
use rustywhats::store::{Kind, Media, NewMessage, Status, Store};

const GROUP: &str = "999@g.us";
const OWN: &str = "966599999999@s.whatsapp.net";
const SARA: &str = "966500000001@s.whatsapp.net";
const OMAR: &str = "966500000002@s.whatsapp.net";
const OMAR_PRIVATE: &str = "222@lid";
const NOURA: &str = "966500000003@s.whatsapp.net";

fn sent(store: &mut Store, chat: &str) -> i64 {
    let chat_id = store.upsert_chat(chat, chat, chat.ends_with("@g.us")).unwrap();
    let message = NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: "1".into(),
        time: 1,
        outgoing: true,
        text: "a".into(),
        ..Default::default()
    };
    let id = store.queue_outgoing(&message).unwrap().unwrap();
    store.advance_status(id, Status::Sent).unwrap();
    id
}

fn status(store: &Store, id: i64) -> Status {
    let chat_id = store.chats().unwrap()[0].id;
    store.page(chat_id, None, 10).unwrap().iter().find(|m| m.id == id).unwrap().status
}

fn names(info: &Info) -> (Vec<&str>, Vec<&str>, Vec<&str>) {
    let mut waiting: Vec<_> = info.waiting.iter().map(|p| p.jid.as_str()).collect();
    waiting.sort();
    (
        info.read.iter().map(|r| r.person.jid.as_str()).collect(),
        info.delivered.iter().map(|r| r.person.jid.as_str()).collect(),
        waiting,
    )
}

fn at(delivered: i64, read: i64) -> Times {
    Times { delivered, read, played: 0 }
}

#[test]
fn group_members_are_split_into_read_received_and_waiting() {
    let mut store = Store::in_memory().unwrap();
    let id = sent(&mut store, GROUP);
    let ids = ["1".to_owned()];
    assert!(!store.info(id).unwrap().complete, "members are not known yet");
    let everyone = [OWN, SARA, OMAR, NOURA].map(String::from);
    store.set_members(GROUP, &everyone, &[OWN.into()]).unwrap();
    store.note_receipts(GROUP, &ids, SARA, at(5, 0)).unwrap();
    store.note_receipts(GROUP, &ids, SARA, at(9, 9)).unwrap();
    store.note_receipts(GROUP, &ids, OMAR, at(7, 0)).unwrap();
    let info = store.info(id).unwrap();
    assert!(info.complete);
    assert_eq!(names(&info), (vec![SARA], vec![OMAR], vec![NOURA]));
    assert_eq!(info.read[0].times, at(5, 9), "the first delivery time is kept");
}

#[test]
fn reactions_say_who_made_them_on_anyones_message() {
    let mut store = Store::in_memory().unwrap();
    store.use_account(OWN).unwrap();
    let mine = sent(&mut store, GROUP);
    let chat_id = store.chat_id(GROUP).unwrap().unwrap();
    let theirs = NewMessage { chat_id, sender: SARA.into(), remote_id: "2".into(), time: 2, text: "b".into(), ..Default::default() };
    store.insert_messages(&[theirs]).unwrap();
    let theirs = store.page(chat_id, None, 9).unwrap().iter().find(|message| message.id != mine).unwrap().id;
    for (id, who, emoji, time) in [("1", SARA, "👍", 5), ("1", OMAR, "😂", 6), ("1", NOURA, "👍", 7), ("1", NOURA, "", 8), ("2", "me", "🙏", 9)] {
        store.react(GROUP, id, who, emoji, time).unwrap();
    }
    let shown = |id| -> Vec<(String, String)> {
        store.info(id).unwrap().reactions.into_iter().map(|one| (one.person.jid, one.text)).collect()
    };
    assert_eq!(shown(mine), [(OMAR.into(), "😂".into()), (SARA.into(), "👍".into())], "the latest first, without those taken back");
    assert_eq!(shown(theirs), [(OWN.to_owned(), "🙏".to_owned())]);
    let info = store.info(theirs).unwrap();
    assert!(!info.mine && info.reactions[0].person.name() == "You");
}

#[test]
fn a_group_message_is_read_only_when_everyone_has_read_it() {
    let mut store = Store::in_memory().unwrap();
    let id = sent(&mut store, GROUP);
    let ids = ["1".to_owned()];
    store.set_members(GROUP, &[SARA.into(), OMAR.into()], &[OWN.into()]).unwrap();
    store.note_receipts(GROUP, &ids, SARA, at(5, 5)).unwrap();
    assert_eq!(status(&store, id), Status::Sent);
    store.note_receipts(GROUP, &ids, OMAR, at(6, 6)).unwrap();
    assert_eq!(status(&store, id), Status::Read);
}

#[test]
fn both_addresses_of_a_reader_count_as_one() {
    let mut store = Store::in_memory().unwrap();
    let id = sent(&mut store, GROUP);
    let ids = ["1".to_owned()];
    store.set_members(GROUP, &[OMAR_PRIVATE.into(), OMAR.into()], &[]).unwrap();
    store.note_receipts(GROUP, &ids, OMAR_PRIVATE, at(5, 5)).unwrap();
    store.learn_aliases(&[(OMAR_PRIVATE.into(), OMAR.into())]).unwrap();
    assert_eq!(names(&store.info(id).unwrap()), (vec![OMAR], vec![], vec![]));
}

#[test]
fn mentions_are_shown_by_name_and_know_which_is_you() {
    let mut store = Store::in_memory().unwrap();
    store.use_account(OWN).unwrap();
    store.set_contact(OMAR, Some("Omar"), None).unwrap();
    store.learn_aliases(&[(OMAR_PRIVATE.into(), OMAR.into())]).unwrap();
    let chat_id = store.upsert_chat(GROUP, "g", true).unwrap();
    let message = NewMessage {
        chat_id,
        sender: SARA.into(),
        remote_id: "1".into(),
        text: "@222 @966599999999".into(),
        mentions: vec![OMAR_PRIVATE.into(), OWN.into()],
        ..Default::default()
    };
    store.insert_messages(&[message]).unwrap();
    let found = store.page(chat_id, None, 1).unwrap().remove(0).mentions;
    let shown: Vec<_> = found.iter().map(|m| (m.number.as_str(), m.jid.as_str(), m.name.as_str(), m.is_me)).collect();
    assert_eq!(shown, [("222", OMAR, "Omar", false), ("966599999999", OWN, "966599999999", true)]);
    store.set_members(GROUP, &[NOURA.into(), OMAR_PRIVATE.into(), OWN.into()], &[OWN.into()]).unwrap();
    let members: Vec<_> = store.members(chat_id).unwrap().into_iter().map(|person| person.jid).collect();
    assert_eq!(members, [OMAR, NOURA], "named people first, without you");
}

#[test]
fn a_person_chat_waits_for_that_person_only() {
    let mut store = Store::in_memory().unwrap();
    let id = sent(&mut store, SARA);
    assert_eq!(names(&store.info(id).unwrap()), (vec![], vec![], vec![SARA]));
    store.note_receipts(SARA, &["1".into()], SARA, at(5, 6)).unwrap();
    assert_eq!(names(&store.info(id).unwrap()), (vec![SARA], vec![], vec![]));
}

#[test]
fn receipts_for_messages_that_are_not_yours_are_ignored() {
    let mut store = Store::in_memory().unwrap();
    let theirs = Incoming {
        chat: GROUP.into(),
        is_group: true,
        sender: SARA.into(),
        push_name: String::new(),
        remote_id: "7".into(),
        time: 1,
        outgoing: false,
        status: Status::Delivered,
        kind: Kind::Text,
        text: "a".into(),
        payload: None,
        thumb: None,
        media: Media::default(),
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: false,
    };
    store.save_incoming(&[theirs]).unwrap();
    store.note_receipts(GROUP, &["7".into(), "8".into()], OMAR, at(5, 5)).unwrap();
    let chat_id = store.chats().unwrap()[0].id;
    let id = store.page(chat_id, None, 1).unwrap()[0].id;
    assert_eq!(names(&store.info(id).unwrap()), (vec![], vec![], vec![]));
}

#[test]
fn forwarding_queues_a_marked_copy_for_every_chat() {
    let mut store = Store::in_memory().unwrap();
    let from = store.upsert_chat(SARA, "Sara", false).unwrap();
    let photo = NewMessage {
        chat_id: from,
        sender: SARA.into(),
        remote_id: "1".into(),
        time: 1,
        text: "هنا".into(),
        kind: Kind::Photo,
        payload: Some(vec![1]),
        thumb: Some(vec![2]),
        media: Media { width: 4, height: 3, ..Default::default() },
        file: Some("a.jpg".into()),
        ..Default::default()
    };
    store.insert_messages(&[photo]).unwrap();
    let id = store.page(from, None, 1).unwrap()[0].id;
    let to: Vec<(i64, String)> = [OMAR, NOURA]
        .iter()
        .enumerate()
        .map(|(at, jid)| (store.upsert_chat(jid, jid, false).unwrap(), format!("copy-{at}")))
        .collect();
    assert_eq!(store.forward(id, &to, 50, Some(vec![9]), true).unwrap().len(), 2);
    assert_eq!(store.forward(id, &to, 50, None, true).unwrap().len(), 0, "the same copies are not queued twice");
    assert_eq!(store.due_outgoing(100, 10).unwrap().len(), 2);
    let copy = store.page(to[0].0, None, 1).unwrap().remove(0);
    assert!(copy.forwarded && copy.outgoing && copy.has_thumb);
    assert_eq!((copy.text.as_str(), copy.kind, copy.media.width, copy.time), ("هنا", Kind::Photo, 4, 50));
    assert_eq!(store.target(copy.id).unwrap().payload, Some(vec![9]));
    assert!(!store.page(from, None, 1).unwrap()[0].forwarded, "the original is untouched");
}

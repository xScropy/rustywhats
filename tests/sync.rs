//! Storing what WhatsApp sends: aliases, history, repeats and receipts.

use rustywhats::store::sync::{ChatState, Incoming, Unread};
use rustywhats::store::{Kind, NewMessage, Status, Store};

const PHONE: &str = "966500000000@s.whatsapp.net";
const PRIVATE: &str = "123456@lid";
const GROUP: &str = "999@g.us";

fn incoming(chat: &str, sender: &str, id: &str, time: i64, text: &str) -> Incoming {
    Incoming {
        chat: chat.into(),
        is_group: chat.ends_with("@g.us"),
        sender: sender.into(),
        push_name: String::new(),
        remote_id: id.into(),
        time,
        outgoing: false,
        status: Status::Delivered,
        kind: Kind::Text,
        text: text.into(),
        payload: None,
        thumb: None,
        media: Default::default(),
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: true,
    }
}

fn alias() -> Vec<(String, String)> {
    vec![(PRIVATE.into(), PHONE.into())]
}

#[test]
fn both_addresses_of_a_person_share_one_chat() {
    let mut store = Store::in_memory().unwrap();
    store.learn_aliases(&alias()).unwrap();
    store.save_incoming(&[incoming(PRIVATE, PRIVATE, "1", 1, "a"), incoming(PHONE, PHONE, "2", 2, "b")]).unwrap();
    let chats = store.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!((chats[0].jid.as_str(), chats[0].unread), (PHONE, 2));
}

#[test]
fn learning_an_alias_later_joins_the_chats_without_repeats() {
    let mut store = Store::in_memory().unwrap();
    store
        .save_incoming(&[
            incoming(PRIVATE, PRIVATE, "1", 1, "first"),
            incoming(PRIVATE, PRIVATE, "2", 2, "repeated"),
            incoming(PHONE, PHONE, "2", 2, "repeated"),
            incoming(PRIVATE, PRIVATE, "3", 3, "latest"),
        ])
        .unwrap();
    assert_eq!(store.chats().unwrap().len(), 2);
    store.learn_aliases(&alias()).unwrap();
    let chats = store.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].last_text, "latest");
    let texts: Vec<_> =
        store.page(chats[0].id, None, 10).unwrap().into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["first", "repeated", "latest"]);
    // The dropped repeat must leave the search index too.
    assert_eq!(store.search("repeated", 10).unwrap().len(), 1);
}

#[test]
fn a_private_chat_is_renamed_when_its_number_becomes_known() {
    let mut store = Store::in_memory().unwrap();
    store.save_incoming(&[incoming(PRIVATE, PRIVATE, "1", 1, "a")]).unwrap();
    assert_eq!(store.chats().unwrap()[0].name, "Unknown contact");
    store.learn_aliases(&alias()).unwrap();
    assert_eq!(store.chats().unwrap()[0].name, "+966500000000");
}

#[test]
fn a_saved_name_wins_over_the_name_they_chose() {
    let mut store = Store::in_memory().unwrap();
    let hello = Incoming { push_name: "Sara 🌸".into(), ..incoming(PHONE, PHONE, "1", 1, "a") };
    store.save_incoming(std::slice::from_ref(&hello)).unwrap();
    assert_eq!(store.chats().unwrap()[0].name, "Sara 🌸");
    store.set_contact(PHONE, Some("سارة أحمد"), None).unwrap();
    store.save_incoming(&[Incoming { remote_id: "2".into(), ..hello }]).unwrap();
    assert_eq!(store.chats().unwrap()[0].name, "سارة أحمد");
}

#[test]
fn group_messages_carry_the_sender_name_and_keep_the_group_name() {
    let mut store = Store::in_memory().unwrap();
    let state = ChatState { name: Some("العائلة".into()), unread: Some(3), ..Default::default() };
    let message = Incoming { push_name: "Omar".into(), ..incoming(GROUP, PRIVATE, "1", 1, "a") };
    store.save_history(GROUP, true, &state, &[message]).unwrap();
    store.learn_aliases(&alias()).unwrap();
    let chat = &store.chats().unwrap()[0];
    assert_eq!((chat.name.as_str(), chat.unread), ("العائلة", 3));
    let message = &store.page(chat.id, None, 1).unwrap()[0];
    assert_eq!((message.sender.as_str(), message.sender_name.as_str()), (PHONE, "Omar"));
}

#[test]
fn history_received_twice_is_stored_once() {
    let mut store = Store::in_memory().unwrap();
    let state = ChatState { unread: Some(0), ..Default::default() };
    let messages = [incoming(PHONE, PHONE, "1", 1, "a"), incoming(PHONE, PHONE, "2", 2, "b")];
    assert_eq!(store.save_history(PHONE, false, &state, &messages), Ok(2));
    assert_eq!(store.save_history(PRIVATE, false, &state, &[]), Ok(0));
    assert_eq!(store.save_history(PHONE, false, &state, &messages), Ok(0));
}

#[test]
fn receipts_move_only_your_own_messages_and_empty_the_queue() {
    let mut store = Store::in_memory().unwrap();
    store.save_incoming(&[incoming(PHONE, PHONE, "in", 1, "a")]).unwrap();
    store.learn_aliases(&alias()).unwrap();
    let chat_id = store.chats().unwrap()[0].id;
    let mine = NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: "out".into(),
        time: 2,
        outgoing: true,
        ..Default::default()
    };
    let id = store.queue_outgoing(&mine).unwrap().unwrap();
    let ids = ["in".to_owned(), "out".to_owned(), "unknown".to_owned()];
    // Receipts may use the private address of a chat filed under a number.
    assert_eq!(store.advance_remote(PRIVATE, &ids, Status::Read), Ok(vec![id]));
    assert_eq!(store.advance_remote(PRIVATE, &ids, Status::Delivered), Ok(vec![]));
    assert!(store.due_outgoing(i64::MAX, 10).unwrap().is_empty());
}

#[test]
fn unread_messages_are_handed_over_once() {
    let mut store = Store::in_memory().unwrap();
    let old = Incoming { unread: false, ..incoming(PHONE, PHONE, "0", 0, "old") };
    store.save_incoming(&[old, incoming(PHONE, PHONE, "1", 1, "a"), incoming(PHONE, PHONE, "2", 2, "b")]).unwrap();
    let chat_id = store.chats().unwrap()[0].id;
    let unread = |id: &str| Unread { sender: PHONE.into(), remote_id: id.into() };
    assert_eq!(store.take_unread(chat_id), Ok(vec![unread("2"), unread("1")]));
    assert_eq!(store.take_unread(chat_id), Ok(vec![]));
}

#[test]
fn a_refused_message_is_marked_and_not_retried() {
    let mut store = Store::in_memory().unwrap();
    let chat_id = store.upsert_chat(PHONE, "a", false).unwrap();
    let mine = NewMessage { chat_id, sender: "me".into(), outgoing: true, ..Default::default() };
    let id = store.queue_outgoing(&mine).unwrap().unwrap();
    store.mark_failed(id).unwrap();
    assert_eq!(store.page(chat_id, None, 1).unwrap()[0].status, Status::Failed);
    assert!(store.due_outgoing(i64::MAX, 10).unwrap().is_empty());
}

#[test]
fn media_shows_a_label_in_the_chat_list() {
    let mut store = Store::in_memory().unwrap();
    let photo = Incoming { kind: Kind::Photo, ..incoming(PHONE, PHONE, "1", 1, "الشاطئ") };
    store.save_incoming(&[photo]).unwrap();
    assert_eq!(store.chats().unwrap()[0].last_text, "Photo: الشاطئ");
}

#[test]
fn clearing_removes_chats_and_search_matches() {
    let mut store = Store::in_memory().unwrap();
    store.save_incoming(&[incoming(PHONE, PHONE, "1", 1, "secret")]).unwrap();
    store.clear().unwrap();
    assert!(store.chats().unwrap().is_empty() && store.search("secret", 10).unwrap().is_empty());
}

#[test]
fn the_server_answer_settles_a_queued_message() {
    let mut store = Store::in_memory().unwrap();
    let chat_id = store.upsert_chat(PHONE, "a", false).unwrap();
    let mine = |id: &str| NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: id.into(),
        outgoing: true,
        ..Default::default()
    };
    let accepted = store.queue_outgoing(&mine("1")).unwrap();
    let refused = store.queue_outgoing(&mine("2")).unwrap();
    assert_eq!(store.acknowledge("1", true), Ok(accepted));
    assert_eq!(store.acknowledge("2", false), Ok(refused));
    assert_eq!(store.acknowledge("2", true), Ok(None), "a late answer changes nothing");
    let statuses: Vec<_> = store.page(chat_id, None, 9).unwrap().iter().map(|m| m.status).collect();
    assert_eq!(statuses, [Status::Sent, Status::Failed]);
    assert!(store.due_outgoing(i64::MAX, 10).unwrap().is_empty());
}

#[test]
fn history_parts_wait_in_order_until_finished() {
    let mut store = Store::in_memory().unwrap();
    store.keep_history_part(b"one").unwrap();
    store.keep_history_part(b"two").unwrap();
    let (id, data) = store.next_history_part().unwrap().unwrap();
    assert_eq!(data, b"one");
    store.finish_history_part(id).unwrap();
    assert_eq!(store.next_history_part().unwrap().unwrap().1, b"two");
}

#[test]
fn linking_another_account_removes_the_first_ones_chats() {
    let mut store = Store::in_memory().unwrap();
    assert_eq!(store.use_account("first"), Ok(false));
    store.save_incoming(&[incoming(PHONE, PHONE, "1", 1, "a")]).unwrap();
    assert_eq!(store.use_account("first"), Ok(false));
    assert_eq!(store.chats().unwrap().len(), 1);
    assert_eq!(store.use_account("second"), Ok(true));
    assert!(store.chats().unwrap().is_empty());
}

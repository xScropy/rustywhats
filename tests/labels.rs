//! Labels, answers kept ready, colours of single chats, quizzes and events.

use rustywhats::store::labels::{LabelChange, Labelled, QuickReply};
use rustywhats::store::{Kind, Media, NewMessage, Store};
use rustywhats::text::parts;

fn chat() -> (Store, i64, i64) {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat("5@lid", "سارة", false).unwrap();
    store.insert_messages(&[NewMessage { chat_id: chat, sender: "5@lid".into(), remote_id: "a".into(), time: 10, text: "الفاتورة".into(), ..Default::default() }]).unwrap();
    let message = store.page(chat, None, 1).unwrap()[0].id;
    (store, chat, message)
}

#[test]
fn a_label_goes_on_chats_and_messages_and_leaves_with_them() {
    let (mut store, chat, message) = chat();
    let id = store.free_label_id().unwrap().to_string();
    store.change_label(&LabelChange::New { name: "شغل".into(), on: Labelled::Chat(chat) }, &id).unwrap();
    store.change_label(&LabelChange::Put { id: id.clone(), what: Labelled::Message(message), on: true }, "").unwrap();
    let names = |store: &Store| {
        let of_chat: Vec<_> = store.chats().unwrap()[0].labels.iter().map(|label| label.name.clone()).collect();
        let of_message: Vec<_> = store.page(chat, None, 1).unwrap()[0].labels.iter().map(|label| label.name.clone()).collect();
        (of_chat, of_message)
    };
    assert_eq!(names(&store), (vec!["شغل".to_owned()], vec!["شغل".to_owned()]));
    // The same person under their number keeps the label.
    store.learn_aliases(&[("5@lid".into(), "966500000001@s.whatsapp.net".into())]).unwrap();
    store.change_label(&LabelChange::Rename { id: id.clone(), name: "مهم".into() }, "").unwrap();
    assert_eq!(names(&store), (vec!["مهم".to_owned()], vec!["مهم".to_owned()]));
    store.change_label(&LabelChange::Delete { id }, "").unwrap();
    assert_eq!(names(&store), (vec![], vec![]));
}

#[test]
fn the_phones_labels_replace_those_here_but_not_on_messages() {
    let (mut store, chat, message) = chat();
    store.put_label("1", "Old", 0).unwrap();
    store.put_label("2", "Kept", 0).unwrap();
    store.change_label(&LabelChange::Put { id: "2".into(), what: Labelled::Message(message), on: true }, "").unwrap();
    store.set_labels(&[("2".into(), "Kept".into(), 3), ("7".into(), "New".into(), 1)], &[("7".into(), "5@lid".into())]).unwrap();
    let names: Vec<_> = store.labels().unwrap().into_iter().map(|label| label.name).collect();
    assert_eq!(names, ["Kept", "New"]);
    assert_eq!(store.chats().unwrap()[0].labels[0].name, "New");
    assert_eq!(store.page(chat, None, 1).unwrap()[0].labels[0].name, "Kept");
    assert_eq!(store.free_label_id().unwrap(), 8);
}

#[test]
fn answers_are_kept_once_for_each_shortcut() {
    let mut store = Store::in_memory().unwrap();
    for (id, text) in [("a", "Hello"), ("b", "Good morning")] {
        store.keep_quick_reply(&QuickReply { id: id.into(), shortcut: "hi".into(), text: text.into() }).unwrap();
    }
    let replies = store.quick_replies().unwrap();
    assert_eq!((replies.len(), replies[0].text.as_str()), (1, "Good morning"));
    store.delete_quick_reply("b").unwrap();
    assert!(store.quick_replies().unwrap().is_empty());
}

#[test]
fn a_chat_has_a_colour_until_it_is_taken_away() {
    let (mut store, chat, _) = chat();
    store.set_look("5@lid", Some(0x2060C0)).unwrap();
    assert_eq!(store.looks().unwrap().get(&chat), Some(&0x2060C0));
    store.set_look("5@lid", None).unwrap();
    assert!(store.looks().unwrap().is_empty());
}

#[test]
fn a_quiz_knows_its_right_answer_and_an_event_who_comes() {
    let (mut store, chat, _) = chat();
    let options = vec!["ليبيا".to_owned(), "مصر".to_owned()];
    let message = |remote_id: &str, kind, extra: String| NewMessage {
        chat_id: chat, sender: "5@lid".into(), remote_id: remote_id.into(), time: 20, kind, text: "x".into(),
        media: Media { extra, ..Default::default() }, ..Default::default()
    };
    store.insert_messages(&[
        message("quiz", Kind::Poll, parts::quiz_text(1, &options)),
        message("poll", Kind::Poll, parts::poll_text(1, &options)),
        message("event", Kind::Event, parts::event_text(5_000, 0, false)),
    ]).unwrap();
    store.vote("5@lid", "event", "5@lid", &[0], 30).unwrap();
    store.vote("5@lid", "event", "me", &[2], 30).unwrap();
    let page = store.page(chat, None, 10).unwrap();
    let poll = |id: &str| page.iter().find(|message| message.remote_id == id).unwrap().poll.clone().unwrap();
    assert_eq!((poll("quiz").right, poll("poll").right), (Some(1), None));
    let event = poll("event");
    assert_eq!((event.options[0].votes, event.options[2].mine, event.voters), (1, true, 2));
}

#[test]
fn what_a_comment_is_about_is_shown_with_it() {
    let (store, ..) = chat();
    let quote = store.quote_remote("5@lid", "a").unwrap().unwrap();
    assert_eq!((quote.sender.as_str(), quote.text.as_str()), ("5@lid", "الفاتورة"));
    assert!(store.quote_remote("5@lid", "b").unwrap().is_none());
}

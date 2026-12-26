//! Which new messages the user is told about, and deleting an account's chats.

use rustywhats::store::sync::{ChatState, Incoming};
use rustywhats::store::{Kind, Media, Status, Store};

const NOW: i64 = 1_000;

fn incoming(chat: &str, id: &str, outgoing: bool) -> Incoming {
    Incoming {
        chat: chat.into(),
        is_group: chat.ends_with("@g.us"),
        sender: "966500000001@s.whatsapp.net".into(),
        push_name: "سارة".into(),
        remote_id: id.into(),
        time: 1,
        outgoing,
        status: Status::Read,
        kind: Kind::Text,
        text: "مرحبا".into(),
        payload: None,
        thumb: None,
        media: Media::default(),
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: !outgoing,
    }
}

#[test]
fn only_new_messages_from_chats_that_are_not_muted_are_told() {
    let (one, two) = ("966500000001@s.whatsapp.net", "7@g.us");
    let mut store = Store::in_memory().unwrap();
    let news = store.save_with_news(&[incoming(one, "1", false), incoming(two, "2", false)], NOW).unwrap();
    let told: Vec<_> = news.iter().map(|item| (item.jid.as_str(), item.sender.as_deref())).collect();
    assert_eq!(told, [(one, None), (two, Some("سارة"))]);
    assert_eq!((news[0].title.as_str(), news[0].text.as_str()), ("سارة", "مرحبا"));

    // WhatsApp may deliver a message twice, and yours come back from the phone.
    assert!(store.save_with_news(&[incoming(one, "1", false), incoming(one, "3", true)], NOW).unwrap().is_empty());

    let muted = |until| ChatState { muted_until: Some(until), ..Default::default() };
    store.set_chat_state(one, &muted(NOW + 5)).unwrap();
    store.set_chat_state(two, &ChatState { archived: Some(true), ..Default::default() }).unwrap();
    assert!(store.save_with_news(&[incoming(one, "4", false), incoming(two, "5", false)], NOW).unwrap().is_empty());
    assert_eq!(store.save_with_news(&[incoming(one, "6", false)], NOW + 5).unwrap().len(), 1, "muting has ended");
}

#[test]
fn wiping_leaves_no_words_in_the_file() {
    let folder = std::env::temp_dir().join(format!("rustywhats-wipe-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("chats.db");
    let has = |word: &str| {
        let files = std::fs::read_dir(&folder).unwrap().flatten();
        files.into_iter().any(|file| {
            std::fs::read(file.path()).unwrap().windows(word.len()).any(|part| part == word.as_bytes())
        })
    };
    let mut store = Store::open(&path).unwrap();
    let mut secret = incoming("966500000001@s.whatsapp.net", "1", false);
    secret.text = "findable-secret-words".into();
    store.use_account("966500000009@s.whatsapp.net").unwrap();
    store.set_setting("look", "dark").unwrap();
    store.save_incoming(&[secret]).unwrap();
    assert!(has("findable-secret-words"));
    store.wipe().unwrap();
    assert!(store.chats().unwrap().is_empty() && store.account().unwrap().is_none());
    assert_eq!(store.setting("look").unwrap().as_deref(), Some("dark"));
    drop(store);
    assert!(!has("findable-secret-words") && !has("966500000001"));
    std::fs::remove_dir_all(folder).unwrap();
}

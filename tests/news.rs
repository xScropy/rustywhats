//! Which new messages the user is told about, and deleting an account's chats.

use rustywhats::store::statuses::CHAT;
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
fn a_new_reaction_to_something_of_yours_is_told_once() {
    let (one, group, own) = ("966500000001@s.whatsapp.net", "7@g.us", "me");
    let mut store = Store::in_memory().unwrap();
    let mine = |chat, id| Incoming { sender: own.into(), ..incoming(chat, id, true) };
    store.save_incoming(&[incoming(one, "0", false), mine(one, "1"), mine(group, "2"), mine(CHAT, "3")]).unwrap();
    let ask = |store: &Store, chat, id, who, emoji, time| store.reaction_news(chat, id, who, emoji, time, NOW).unwrap();

    let told = ask(&store, one, "1", one, "👍", 5).unwrap();
    assert_eq!((told.title.as_str(), told.sender, told.text.as_str(), told.reaction), ("سارة", None, "Reacted 👍 to: مرحبا", true));
    assert_eq!(ask(&store, group, "2", one, "👍", 5).unwrap().sender.as_deref(), Some("سارة"));
    let told = ask(&store, CHAT, "3", one, "💚", 5).unwrap();
    assert_eq!((told.title.as_str(), told.text.as_str()), ("سارة", "Reacted 💚 to your status"));

    assert!(ask(&store, one, "0", one, "👍", 5).is_none(), "not to theirs");
    assert!(ask(&store, one, "1", own, "👍", 5).is_none() && ask(&store, one, "1", one, "", 5).is_none());
    store.react(one, "1", one, "👍", 5).unwrap();
    assert!(ask(&store, one, "1", one, "👍", 5).is_none(), "WhatsApp may deliver it twice");
    assert!(ask(&store, one, "1", one, "😂", 6).is_some());
    store.set_chat_state(one, &ChatState { muted_until: Some(NOW + 5), ..Default::default() }).unwrap();
    assert!(ask(&store, one, "1", one, "😂", 6).is_none(), "muted");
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

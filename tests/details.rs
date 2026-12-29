//! What the column beside a chat tells.

use rustywhats::store::{Kind, NewMessage, Store};

const SARA: &str = "966500000001@s.whatsapp.net";

#[test]
fn each_type_is_counted_as_its_page_shows_it() {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat(SARA, "Sara", false).unwrap();
    let group = store.upsert_chat("1@g.us", "Friends", true).unwrap();
    store.upsert_chat("2@g.us", "Others", true).unwrap();
    let mut at = 0;
    let mut say = |chat_id, kind, text: &str| {
        at += 1;
        NewMessage { chat_id, sender: SARA.into(), remote_id: at.to_string(), time: at, kind, text: text.into(), ..Default::default() }
    };
    let batch = [
        say(chat, Kind::Photo, ""),
        say(chat, Kind::Photo, "see https://a.example"),
        say(chat, Kind::Video, ""),
        say(chat, Kind::Voice, ""),
        say(chat, Kind::Audio, ""),
        say(chat, Kind::File, ""),
        say(chat, Kind::Text, "https://example.com/a"),
        say(chat, Kind::Text, "Well... no link."),
        say(group, Kind::Photo, ""),
    ];
    store.insert_messages(&batch).unwrap();
    store.set_members("1@g.us", &[SARA.into()], &[]).unwrap();
    store.star(SARA, "8", true).unwrap();
    store.revoke(SARA, "1", SARA).unwrap();

    let found = store.details(chat).unwrap();
    assert_eq!((found.photos, found.videos, found.voice, found.sounds, found.files), (1, 1, 1, 1, 1));
    assert_eq!((found.links, found.starred, found.stickers), (1, 1, 0));
    assert_eq!(found.groups, [(group, "Friends".to_owned())]);
    assert_eq!(found.person.jid, SARA);
}

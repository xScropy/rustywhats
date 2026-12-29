//! Narrowed searches, folders that fill themselves, notes, and going back to
//! where reading stopped.

use rustywhats::store::folders::{Folder, Reason, Rules};
use rustywhats::store::search::{Type, Wanted};
use rustywhats::store::{Chat, Cursor, Kind, NewMessage, Store};

const SARA: &str = "966500000001@s.whatsapp.net";
const OMAR: &str = "966500000002@s.whatsapp.net";

fn filled() -> (Store, i64) {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat("1@g.us", "g", true).unwrap();
    let say = |at: i64, sender: &str, kind, text: &str| NewMessage {
        chat_id: chat,
        sender: sender.into(),
        remote_id: at.to_string(),
        time: at * 100,
        outgoing: sender == "me",
        kind,
        text: text.into(),
        ..Default::default()
    };
    store
        .insert_messages(&[
            say(1, SARA, Kind::Text, "contract draft"),
            say(2, OMAR, Kind::Photo, "contract page"),
            say(3, "me", Kind::Text, "see https://example.com/contract"),
            say(4, SARA, Kind::File, "contract final"),
            say(5, SARA, Kind::Photo, ""),
            say(6, OMAR, Kind::Text, "no link here. really"),
        ])
        .unwrap();
    (store, chat)
}

fn found(store: &Store, query: &str, wanted: Wanted) -> Vec<String> {
    store.search_for(query, &wanted, 50).unwrap().into_iter().map(|message| message.remote_id).collect()
}

#[test]
fn a_search_can_be_narrowed_with_and_without_words() {
    let (store, _) = filled();
    let by = |kind, sender: Option<&str>, since| Wanted { kind, sender: sender.map(str::to_owned), since };
    assert_eq!(found(&store, "contract", Wanted::default()), ["4", "3", "2", "1"]);
    assert_eq!(found(&store, "contract", by(Type::Any, Some(SARA), 0)), ["4", "1"]);
    assert_eq!(found(&store, "contract", by(Type::Any, Some(SARA), 200)), ["4"]);
    assert_eq!(found(&store, "", by(Type::Photos, None, 0)), ["5", "2"]);
    assert_eq!(found(&store, "", by(Type::Links, None, 0)), ["3"], "a full stop is no link");
    assert_eq!(found(&store, "", by(Type::Any, Some("me"), 0)), ["3"]);
    assert_eq!(found(&store, "absent", by(Type::Photos, None, 0)), Vec::<String>::new());
    assert_eq!(found(&store, "...", by(Type::Photos, None, 0)), Vec::<String>::new());
}

#[test]
fn the_photos_beside_one_are_found_in_both_directions() {
    let (store, chat) = filled();
    let first = store.photo_beside(chat, Cursor { time: 500, id: i64::MAX }, true).unwrap().unwrap();
    assert_eq!(first.remote_id, "5");
    let older = store.photo_beside(chat, first.cursor(), true).unwrap().unwrap();
    assert_eq!(older.remote_id, "2");
    assert!(store.photo_beside(chat, older.cursor(), true).unwrap().is_none());
    assert_eq!(store.photo_beside(chat, older.cursor(), false).unwrap().unwrap().remote_id, "5");
}

#[test]
fn reading_goes_on_where_it_stopped() {
    let (mut store, chat) = filled();
    assert!(store.reading_place(chat).unwrap().is_none());
    let at = store.page(chat, None, 9).unwrap()[2].cursor();
    store.set_reading_place(chat, Some(at)).unwrap();
    assert_eq!(store.reading_place(chat).unwrap(), Some(at));
    store.delete_message(at.id).unwrap();
    assert!(store.reading_place(chat).unwrap().is_none(), "not to a message that is gone");
    store.set_reading_place(chat, None).unwrap();
}

#[test]
fn a_note_stays_with_the_person_whatever_their_address() {
    let mut store = Store::in_memory().unwrap();
    store.set_note("5@lid", "Likes tea").unwrap();
    store.learn_aliases(&[("5@lid".into(), SARA.into())]).unwrap();
    assert_eq!((store.note(SARA).unwrap(), store.note("5@lid").unwrap()), ("Likes tea".to_owned(), "Likes tea".to_owned()));
    store.set_note(SARA, "").unwrap();
    assert_eq!(store.note(SARA).unwrap(), "");
}

#[test]
fn folders_keep_their_order_symbol_and_what_fills_them() {
    let mut store = Store::in_memory().unwrap();
    let ids: Vec<i64> = ["a", "b", "c"].iter().map(|name| store.add_folder(name).unwrap()).collect();
    store.order_folders(&[ids[2], ids[0], ids[1]]).unwrap();
    store.set_folder_icon(ids[0], "X").unwrap();
    store.set_folder_rules(ids[0], Rules::default().turned(Reason::Unread), "شغل").unwrap();
    let fourth = store.add_folder("d").unwrap();
    let folders = store.folders().unwrap();
    assert_eq!(folders.iter().map(|folder| folder.id).collect::<Vec<_>>(), [ids[2], ids[0], ids[1], fourth]);
    let folder: &Folder = &folders[1];
    assert_eq!((folder.icon.as_str(), folder.rules.has(Reason::Unread), folder.rules.has(Reason::Groups)), ("X", true, false));
    let chat = |name: &str, unread, archived| Chat { id: 9, name: name.into(), unread, archived, ..Default::default() };
    assert!(folder.holds(&chat("x", 1, false)) && folder.holds(&chat("فريق الشّغل", 0, false)));
    assert!(!folder.holds(&chat("x", 0, false)) && !folder.holds(&chat("شغل", 1, true)), "what was put away stays away");
}

//! Reactions, edits, deletions, people and pictures.

use rustywhats::store::people::Picture;
use rustywhats::store::shelves::Shelf;
use rustywhats::store::stickers::Section;
use rustywhats::store::sync::Incoming;
use rustywhats::store::{Kind, Message, Quote, Status, Store};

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
        unread: false,
    }
}

fn store_with(messages: &[Incoming]) -> Store {
    let mut store = Store::in_memory().unwrap();
    store.save_incoming(messages).unwrap();
    store
}

fn all(store: &Store) -> Vec<Message> {
    store.page(store.chats().unwrap()[0].id, None, 100).unwrap()
}

fn shown(message: &Message) -> Vec<(&str, u32, bool)> {
    message.reactions.iter().map(|r| (r.emoji.as_str(), r.count, r.mine)).collect()
}

#[test]
fn reactions_are_counted_replaced_and_taken_back() {
    let mut store = store_with(&[incoming(GROUP, PHONE, "1", 1, "a")]);
    store.react(GROUP, "1", PHONE, "👍", 10).unwrap();
    store.react(GROUP, "1", "other@lid", "👍", 11).unwrap();
    store.react(GROUP, "1", "me", "😂", 12).unwrap();
    assert_eq!(shown(&all(&store)[0]), [("👍", 2, false), ("😂", 1, true)]);
    store.react(GROUP, "1", PHONE, "😂", 13).unwrap();
    assert_eq!(shown(&all(&store)[0]), [("😂", 2, true), ("👍", 1, false)]);
    store.react(GROUP, "1", "me", "", 14).unwrap();
    store.react(GROUP, "1", "me", "😂", 12).unwrap();
    assert_eq!(shown(&all(&store)[0]), [("👍", 1, false), ("😂", 1, false)], "a late one stays removed");
}

#[test]
fn only_the_writer_can_edit_and_search_follows() {
    let mut store = store_with(&[incoming(GROUP, PHONE, "1", 1, "قديم")]);
    assert_eq!(store.edit(GROUP, "1", "other@lid", "x"), Ok(false));
    assert_eq!(store.edit(GROUP, "1", PHONE, "جديد"), Ok(true));
    let message = &all(&store)[0];
    assert_eq!((message.text.as_str(), message.edited), ("جديد", true));
    assert_eq!(store.chats().unwrap()[0].last_text, "جديد");
    assert_eq!(store.search("قديم", 5).unwrap().len(), 0);
    assert_eq!(store.search("جديد", 5).unwrap().len(), 1);
}

#[test]
fn a_deleted_message_keeps_its_place_but_not_its_content() {
    let mut photo = incoming(PHONE, PHONE, "1", 1, "سر");
    (photo.kind, photo.payload, photo.thumb) = (Kind::Photo, Some(vec![1]), Some(vec![2]));
    let mut store = store_with(&[photo]);
    assert_eq!(store.revoke(PHONE, "1", "stranger@lid"), Ok(false));
    assert_eq!(store.revoke(PHONE, "1", PHONE), Ok(true));
    let message = &all(&store)[0];
    assert!(message.deleted && message.text.is_empty() && !message.has_thumb);
    assert_eq!(store.target(message.id).unwrap().payload, None);
    assert!(store.search("سر", 5).unwrap().is_empty());
    assert_eq!(store.edit(PHONE, "1", PHONE, "back"), Ok(false));
}

#[test]
fn deleting_here_shows_the_message_before_it() {
    let mut store = store_with(&[incoming(PHONE, PHONE, "1", 1, "a"), incoming(PHONE, PHONE, "2", 2, "b")]);
    store.delete_message(all(&store)[1].id).unwrap();
    assert_eq!(store.chats().unwrap()[0].last_text, "a");
    assert_eq!(all(&store).len(), 1);
}

#[test]
fn replies_name_the_person_quoted() {
    let quote = |sender: &str| Some(Quote { remote_id: "0".into(), sender: sender.into(), sender_name: String::new(), text: "سؤال".into() });
    let mut store = store_with(&[
        Incoming { quote: quote(PRIVATE), push_name: "Omar".into(), ..incoming(GROUP, PRIVATE, "1", 1, "a") },
        Incoming { quote: quote("me"), ..incoming(GROUP, PRIVATE, "2", 2, "b") },
    ]);
    store.learn_aliases(&[(PRIVATE.into(), PHONE.into())]).unwrap();
    let quotes: Vec<_> = all(&store).into_iter().filter_map(|m| m.quote).collect();
    assert_eq!((quotes[0].sender.as_str(), quotes[0].sender_name.as_str()), (PHONE, "Omar"));
    assert_eq!((quotes[1].sender_name.as_str(), quotes[1].text.as_str()), ("You", "سؤال"));
}

#[test]
fn stickers_are_offered_as_favourites_just_used_and_saved() {
    let sticker = |id: &str, time: i64, hash: &str, outgoing: bool| {
        let mut message = incoming(PHONE, PHONE, id, time, "");
        message.kind = Kind::Sticker;
        message.media.hash = hash.into();
        message.outgoing = outgoing;
        message
    };
    let mut store = store_with(&[
        sticker("1", 1, "aa", false),
        sticker("2", 2, "bb", true),
        sticker("3", 3, "aa", false),
        sticker("4", 4, "cc", true),
        sticker("5", 5, "not-here", false),
    ]);
    let first = all(&store)[0].id;
    store.set_file(first, "a.webp").unwrap();
    let offered = |store: &Store| -> Vec<(Section, String)> {
        store.stickers(10).unwrap().into_iter().map(|s| (s.section, s.hash)).collect()
    };
    let of = |section, hash: &str| (section, hash.to_owned());
    use Section::*;
    assert_eq!(offered(&store), [of(Recent, "cc"), of(Recent, "bb"), of(Saved, "aa")]);
    assert_eq!(store.stickers(10).unwrap()[2].message_id, first, "the copy that is already here");
    assert_eq!(store.toggle_favorite("bb", 9), Ok(true));
    assert_eq!(offered(&store), [of(Favorites, "bb"), of(Recent, "cc"), of(Recent, "bb"), of(Saved, "aa")]);
    assert!(store.stickers(10).unwrap()[2].favorite);
    assert_eq!(store.toggle_favorite("bb", 9), Ok(false));

    // Chosen on the phone, one of them never seen in a chat.
    store.sync_favorite("aa", 20, Some(&[1])).unwrap();
    store.sync_favorite("dd", 30, Some(&[2])).unwrap();
    store.sync_favorite("dd", 30, Some(&[2])).unwrap();
    assert_eq!(offered(&store)[..2], [of(Favorites, "dd"), of(Favorites, "aa")]);
    let new = store.stickers(10).unwrap()[0].message_id;
    assert_eq!(store.target(new).unwrap().payload, Some(vec![2]));
    assert_eq!(store.chats().unwrap().len(), 1, "their hidden place is not a chat");
    // Your own order stays, even when the phone renews its dates.
    store.move_favorite("aa", None).unwrap();
    store.sync_favorite("dd", 99, Some(&[2])).unwrap();
    assert_eq!(offered(&store)[..2], [of(Favorites, "aa"), of(Favorites, "dd")]);
    store.move_favorite("aa", Some(1)).unwrap();
    store.move_favorite("aa", Some(5)).unwrap();
    assert_eq!(offered(&store)[..2], [of(Favorites, "dd"), of(Favorites, "aa")]);
    store.sync_favorite("new", 100, Some(&[3])).unwrap();
    assert_eq!(offered(&store)[2], of(Favorites, "new"), "a new one waits after those you placed");
    assert_eq!(store.favorites_to_fetch().unwrap().len(), 2);
    store.sync_favorite("new", 101, None).unwrap();
    store.sync_favorite("dd", 40, None).unwrap();
    assert_eq!(offered(&store)[0], of(Favorites, "aa"));
}

#[test]
fn the_reactions_you_use_most_are_offered_first() {
    let mut store = store_with(&[incoming(PHONE, PHONE, "1", 1, "a")]);
    assert!(store.favorite_emoji(6).unwrap().is_empty());
    let own = ["😭", "👍", "😭", "\u{2764}", "😭", "\u{2764}\u{FE0F}", "👍", "\u{2764}", "\u{2764}"];
    for (at, emoji) in own.into_iter().enumerate() {
        store.react(PHONE, &at.to_string(), "me", emoji, at as i64).unwrap();
        store.react(PHONE, &at.to_string(), PHONE, "🙏", at as i64).unwrap();
    }
    assert_eq!(store.favorite_emoji(6).unwrap(), ["\u{2764}\u{FE0F}", "😭", "👍"], "yours only, one heart");
}

#[test]
fn shared_things_are_sorted_and_read_in_parts() {
    let of = |id: i64, kind: Kind, text: &str| {
        let mut message = incoming(PHONE, PHONE, &id.to_string(), id, text);
        message.kind = kind;
        message
    };
    let mut batch = vec![
        of(1, Kind::Photo, ""),
        of(2, Kind::Text, "شوف https://a.co/x"),
        of(3, Kind::Text, "no link. here"),
        of(4, Kind::File, ""),
        of(5, Kind::Voice, ""),
        of(6, Kind::Sticker, ""),
        of(7, Kind::Video, ""),
    ];
    batch.extend((10..40).map(|id| of(id, Kind::Photo, "")));
    let store = store_with(&batch);
    let chat = store.chats().unwrap()[0].id;
    let times = |shelf, before, limit| -> Vec<i64> {
        store.shelf(chat, shelf, before, limit).unwrap().iter().map(|message| message.time).collect()
    };
    assert_eq!(times(Shelf::Links, None, 9), [2]);
    assert_eq!((times(Shelf::Files, None, 9), times(Shelf::Voice, None, 9)), (vec![4], vec![5]));
    assert_eq!(times(Shelf::Stickers, None, 9), [6]);
    let first = store.shelf(chat, Shelf::Pictures, None, 30).unwrap();
    assert_eq!((first.len(), first[0].time), (30, 39));
    assert_eq!(times(Shelf::Pictures, first.last().map(|message| message.cursor()), 30), [7, 1]);
}

#[test]
fn people_are_found_by_name_username_or_number() {
    let mut store = Store::in_memory().unwrap();
    store.set_contact(PHONE, Some("سارة أحمد"), Some("Sara")).unwrap();
    store.set_profile(PHONE, Some("sara.a"), Some("busy")).unwrap();
    for query in ["ساره", "sara", "@Sara.A", "+966 5000", "احمد"] {
        let found = store.find_people(query, 5).unwrap();
        assert_eq!(found.len(), 1, "{query}");
        assert_eq!(found[0].number().as_deref(), Some("+966500000000"));
    }
    for query in ["", "@", "omar", "966"] {
        assert!(store.find_people(query, 5).unwrap().is_empty(), "{query}");
    }
    let chat = store.open_person(PHONE).unwrap();
    assert_eq!(store.open_person(PHONE), Ok(chat));
    assert_eq!(store.chats().unwrap()[0].name, "سارة أحمد");
}

#[test]
fn pictures_follow_a_person_to_their_number() {
    let mut store = Store::in_memory().unwrap();
    let picture = Picture { picture_id: "7".into(), checked: 100, data: Some(vec![1, 2]) };
    store.set_picture(PRIVATE, &picture).unwrap();
    store.learn_aliases(&[(PRIVATE.into(), PHONE.into())]).unwrap();
    assert_eq!(store.picture(PHONE), Ok(Some(picture.clone())));
    store.confirm_picture(PRIVATE, 200).unwrap();
    assert_eq!(store.picture(PHONE).unwrap().unwrap().checked, 200);
    store.expire_picture(PHONE).unwrap();
    let expired = store.picture(PHONE).unwrap().unwrap();
    assert_eq!((expired.checked, expired.data), (0, picture.data), "shown until the new one arrives");
}

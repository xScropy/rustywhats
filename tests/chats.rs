//! What you decide about a chat.

use rustywhats::store::chats::ChatChange::*;
use rustywhats::store::{Chat, NewMessage, Status, Store};

fn store_with_chat() -> (Store, i64) {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat("a@s", "سارة", false).unwrap();
    (store, chat)
}

fn chat(store: &Store) -> Chat {
    store.chats().unwrap().into_iter().find(|chat| chat.jid == "a@s").unwrap()
}

#[test]
fn each_choice_can_be_made_and_taken_back() {
    let (mut store, id) = store_with_chat();
    let before = chat(&store);
    for change in [Pinned(true), MutedUntil(i64::MAX), Favorite(true), Unread(true), Blocked(true)] {
        store.change_chat(id, change).unwrap();
    }
    let found = chat(&store);
    assert!(found.pinned && found.favorite && found.blocked && !found.archived);
    assert_eq!((found.unread, found.muted_until), (1, i64::MAX));
    for change in [Pinned(false), MutedUntil(0), Favorite(false), Unread(false), Blocked(false)] {
        store.change_chat(id, change).unwrap();
    }
    assert_eq!(chat(&store), before);
}

#[test]
fn archived_chats_come_last_and_are_no_longer_pinned() {
    let (mut store, id) = store_with_chat();
    store.upsert_chat("b@s", "Omar", false).unwrap();
    store.change_chat(id, Pinned(true)).unwrap();
    store.change_chat(id, Archived(true)).unwrap();
    let chats = store.chats().unwrap();
    assert_eq!(chats.iter().map(|chat| chat.jid.as_str()).collect::<Vec<_>>(), ["b@s", "a@s"]);
    assert!(chats[1].archived && !chats[1].pinned);
}

#[test]
fn marking_unread_keeps_the_real_count() {
    let (mut store, id) = store_with_chat();
    let message = |remote_id: &str| NewMessage {
        chat_id: id,
        sender: "a@s".into(),
        remote_id: remote_id.into(),
        time: 1,
        status: Status::Delivered,
        unread: true,
        ..Default::default()
    };
    store.insert_messages(&[message("1"), message("2")]).unwrap();
    store.change_chat(id, Unread(true)).unwrap();
    assert_eq!(chat(&store).unread, 2);
}

#[test]
fn favourites_and_blocks_follow_a_person_with_two_addresses() {
    let (mut store, _) = store_with_chat();
    // The phone may name them by the other address, even before it is known.
    store.set_favorite_chats(&["z@s".into(), "a@lid".into()]).unwrap();
    store.set_all_blocked(&["a@lid".into()]).unwrap();
    assert!(!chat(&store).favorite);
    store.learn_aliases(&[("a@lid".into(), "a@s".into())]).unwrap();
    let found = chat(&store);
    assert!(found.favorite && found.blocked);
    store.set_all_blocked(&["a@lid".into()]).unwrap();
    assert!(store.is_blocked("a@lid").unwrap() && store.is_blocked("a@s").unwrap());
    store.set_all_blocked(&[]).unwrap();
    assert!(!chat(&store).blocked);
}

#[test]
fn a_star_finds_its_message() {
    let (mut store, id) = store_with_chat();
    store.insert_messages(&[NewMessage { chat_id: id, remote_id: "1".into(), sender: "a@s".into(), ..Default::default() }]).unwrap();
    store.star("a@s", "1", true).unwrap();
    store.star("a@s", "unknown", true).unwrap();
    store.star("nobody@s", "1", true).unwrap();
    assert!(store.page(id, None, 1).unwrap()[0].starred);
    store.star("a@s", "1", false).unwrap();
    assert!(!store.page(id, None, 1).unwrap()[0].starred);
}

fn say(store: &mut Store, chat_id: i64, remote_id: &str, time: i64, text: &str) {
    let message = NewMessage { chat_id, sender: "a@s".into(), remote_id: remote_id.into(), time, text: text.into(), ..Default::default() };
    store.insert_messages(&[message]).unwrap();
}

#[test]
fn a_chat_is_searched_alone_newest_first() {
    let (mut store, id) = store_with_chat();
    let other = store.upsert_chat("b@s", "Omar", false).unwrap();
    say(&mut store, id, "1", 10, "موعد الاجتماع بكرة");
    say(&mut store, id, "2", 20, "تمام");
    say(&mut store, id, "3", 30, "الاجتماع اتأجل");
    say(&mut store, other, "4", 40, "الاجتماع التاني");
    let times: Vec<_> = store.search_in(id, "الاجتماع", 10).unwrap().iter().map(|at| at.time).collect();
    assert_eq!(times, [30, 10]);
    assert_eq!(store.search_in(id, "الاجتماع", 1).unwrap().len(), 1);
    assert!(store.search_in(id, " ", 10).unwrap().is_empty() && store.search_in(id, "التاني", 10).unwrap().is_empty());
}

#[test]
fn a_day_leads_to_its_first_message_or_the_nearest_before() {
    let (mut store, id) = store_with_chat();
    assert_eq!(store.first_since(id, 0), Ok(None));
    say(&mut store, id, "1", 100, "a");
    say(&mut store, id, "2", 200, "b");
    let time = |store: &Store, since| store.first_since(id, since).unwrap().unwrap().time;
    assert_eq!((time(&store, 0), time(&store, 101), time(&store, 200), time(&store, 999)), (100, 200, 200, 200));
}

#[test]
fn pins_end_by_themselves_or_when_taken_off() {
    let (mut store, id) = store_with_chat();
    say(&mut store, id, "1", 10, "a");
    say(&mut store, id, "2", 20, "b");
    store.pin_message("a@s", "1", true, 1_000).unwrap();
    store.pin_message("a@s", "2", true, 2_000).unwrap();
    store.pin_message("a@s", "not here", true, 2_000).unwrap();
    let texts = |store: &Store, now| store.pinned(id, now).unwrap().into_iter().map(|m| m.text).collect::<Vec<_>>();
    assert_eq!(texts(&store, 500), ["b", "a"]);
    assert_eq!(texts(&store, 1_500), ["b"]);
    store.pin_message("a@s", "2", false, 0).unwrap();
    assert!(texts(&store, 1_500).is_empty());
}

#[test]
fn starred_messages_are_listed_by_chat_or_all_together() {
    let (mut store, id) = store_with_chat();
    let other = store.upsert_chat("b@s", "Omar", false).unwrap();
    say(&mut store, id, "1", 10, "a");
    say(&mut store, other, "2", 20, "b");
    say(&mut store, id, "3", 30, "c");
    for (chat, remote_id) in [("a@s", "1"), ("b@s", "2")] {
        store.star(chat, remote_id, true).unwrap();
    }
    let texts = |chat_id| {
        let found = store.shelf(chat_id, rustywhats::store::shelves::Shelf::Starred, None, 10).unwrap();
        found.into_iter().map(|m| m.text).collect::<Vec<_>>()
    };
    assert_eq!((texts(id), texts(0)), (vec!["a".to_owned()], vec!["b".to_owned(), "a".to_owned()]));
}

#[test]
fn a_group_lists_its_admins_first_and_what_you_may_do() {
    use rustywhats::store::groups::Rights;
    let mut store = Store::in_memory().unwrap();
    let id = store.upsert_chat("1@g.us", "فريق", true).unwrap();
    for (jid, name) in [("a@s", "أحمد"), ("b@s", "Basma"), ("c@s", "Cairo")] {
        store.set_contact(jid, Some(name), None).unwrap();
    }
    assert_eq!(store.group(id).unwrap().rights, Rights::default());
    let everyone: Vec<String> = ["a@s", "b@s", "c@s", "me@s"].map(str::to_owned).to_vec();
    store.set_members("1@g.us", &everyone, &["me@s".into()]).unwrap();
    let rights = Rights { known: true, admin: false, rename: true, add: false };
    store.learn_aliases(&[("c@lid".into(), "c@s".into())]).unwrap();
    store.set_admins("1@g.us", &["c@lid".into(), "me@s".into()], rights).unwrap();
    let group = store.group(id).unwrap();
    let names: Vec<_> = group.members.iter().map(|member| (member.person.name(), member.admin)).collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[0], ("Cairo".to_owned(), true));
    assert!(names[1..].iter().all(|(_, admin)| !admin));
    assert_eq!(group.rights, rights);
    store.set_admins("1@g.us", &[], Rights::default()).unwrap();
    assert!(store.group(id).unwrap().members.iter().all(|member| !member.admin));
}

#[test]
fn folders_hold_chats_until_either_is_gone() {
    let (mut store, id) = store_with_chat();
    let other = store.upsert_chat("b@s", "Omar", false).unwrap();
    let work = store.add_folder("شغل").unwrap();
    for chat in [id, other, id] {
        store.put_in_folder(work, chat, true).unwrap();
    }
    assert_eq!(store.folders().unwrap()[0].chats.len(), 2);
    store.put_in_folder(work, other, false).unwrap();
    store.rename_folder(work, "الشغل").unwrap();
    let folders = store.folders().unwrap();
    assert_eq!((folders[0].name.as_str(), &folders[0].chats[..]), ("الشغل", &[id][..]));
    store.delete_folder(work).unwrap();
    assert!(store.folders().unwrap().is_empty());
    assert_eq!(store.chats().unwrap().len(), 2, "the chats stay");
}

#[test]
fn a_folder_keeps_a_chat_that_turns_out_to_have_two_addresses() {
    let (mut store, id) = store_with_chat();
    let private = store.upsert_chat("a@lid", "+20", false).unwrap();
    let folder = store.add_folder("x").unwrap();
    store.put_in_folder(folder, private, true).unwrap();
    store.learn_aliases(&[("a@lid".into(), "a@s".into())]).unwrap();
    assert_eq!(store.folders().unwrap()[0].chats, [id]);
}

#[test]
fn a_reminder_comes_once_at_its_time() {
    let (mut store, id) = store_with_chat();
    say(&mut store, id, "1", 10, "ادفع الفاتورة");
    say(&mut store, id, "2", 20, "b");
    let ids: Vec<i64> = store.page(id, None, 9).unwrap().iter().map(|message| message.id).collect();
    store.remind(ids[0], 100).unwrap();
    store.remind(ids[1], 100).unwrap();
    store.remind(ids[1], 0).unwrap();
    assert_eq!(store.page(id, None, 9).unwrap()[0].remind_at, 100);
    assert!(store.due_reminders(99).unwrap().is_empty());
    let due = store.due_reminders(100).unwrap();
    assert_eq!((due.len(), due[0].text.as_str(), due[0].chat.as_str(), due[0].at.id), (1, "ادفع الفاتورة", "سارة", ids[0]));
    assert!(store.due_reminders(100).unwrap().is_empty());
    store.remind(ids[0], 500).unwrap();
    store.delete_message(ids[0]).unwrap();
    assert!(store.due_reminders(900).unwrap().is_empty(), "it went with its message");
}

#[test]
fn the_answered_message_is_found_by_its_id() {
    let (mut store, id) = store_with_chat();
    say(&mut store, id, "old", 10, "a");
    assert_eq!(store.place_of(id, "old").unwrap().map(|at| at.time), Some(10));
    assert_eq!(store.place_of(id, "unknown"), Ok(None));
}

//! Messages that disappear, those to be seen once, drafts and polls.

use rustywhats::store::passing::{ONCE, ONCE_SEEN};
use rustywhats::store::{Kind, Media, NewMessage, Status, Store};

fn message(chat_id: i64, remote_id: &str, time: i64, media: Media) -> NewMessage {
    NewMessage {
        chat_id,
        sender: "friend@s".into(),
        remote_id: remote_id.into(),
        time,
        status: Status::Delivered,
        text: remote_id.into(),
        media,
        ..Default::default()
    }
}

fn store_with_chat() -> (Store, i64) {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat("a@s", "سارة", false).unwrap();
    (store, chat)
}

#[test]
fn messages_disappear_when_their_time_is_over() {
    let (mut store, chat) = store_with_chat();
    let lasting = |lasts| Media { lasts, ..Default::default() };
    store
        .insert_messages(&[
            message(chat, "stays", 100, lasting(0)),
            message(chat, "day", 100, lasting(86_400)),
            message(chat, "week", 100, lasting(604_800)),
        ])
        .unwrap();
    assert_eq!(store.purge(100 + 86_399).unwrap().count, 0);
    assert_eq!(store.purge(100 + 86_400).unwrap().count, 1);
    let left = |store: &Store| store.page(chat, None, 9).unwrap().into_iter().map(|m| m.text).collect::<Vec<_>>();
    assert_eq!(left(&store), ["stays", "week"]);
    assert!(store.search("day", 9).unwrap().is_empty(), "nothing is left to be found");
    assert_eq!(store.purge(i64::MAX).unwrap().count, 1);
    assert_eq!(left(&store), ["stays"]);
}

#[test]
fn a_file_in_use_elsewhere_is_not_given_up() {
    let (mut store, chat) = store_with_chat();
    let lasting = |lasts| Media { lasts, ..Default::default() };
    let batch = [message(chat, "1", 1, lasting(5)), message(chat, "2", 1, lasting(5)), message(chat, "3", 1, lasting(0))];
    store.insert_messages(&batch).unwrap();
    let ids: Vec<i64> = store.page(chat, None, 9).unwrap().iter().map(|m| m.id).collect();
    for (id, file) in ids.iter().zip(["shared", "own", "shared"]) {
        store.set_file(*id, file).unwrap();
    }
    assert_eq!(store.purge(10).unwrap().files, ["own"]);
}

#[test]
fn a_chat_remembers_how_long_messages_stay() {
    let (mut store, chat) = store_with_chat();
    assert_eq!(store.lasts(chat), Ok(0));
    store.set_lasts("a@s", 604_800).unwrap();
    assert_eq!(store.lasts(chat), Ok(604_800));
    store.set_lasts("a@s", 0).unwrap();
    assert_eq!(store.lasts(chat), Ok(0));
}

#[test]
fn nothing_is_kept_of_what_was_seen_once() {
    let (mut store, chat) = store_with_chat();
    let mut once = message(chat, "1", 1, Media { once: ONCE, ..Default::default() });
    (once.kind, once.text, once.payload) = (Kind::Photo, "secret".into(), Some(vec![1]));
    store.insert_messages(&[once]).unwrap();
    let id = store.page(chat, None, 1).unwrap()[0].id;
    store.set_file(id, "file").unwrap();
    store.seen_once(id).unwrap();
    let left = &store.page(chat, None, 1).unwrap()[0];
    assert_eq!((left.media.once, left.text.as_str(), &left.file, left.has_thumb), (ONCE_SEEN, "", &None, false));
    assert!(store.target(id).unwrap().payload.is_none() && store.search("secret", 9).unwrap().is_empty());
}

#[test]
fn a_draft_stays_with_its_chat() {
    let (mut store, chat) = store_with_chat();
    let other = store.upsert_chat("b@s", "Omar", false).unwrap();
    store.set_draft(chat, "كنت هقول").unwrap();
    let drafts = |store: &Store| {
        let mut all: Vec<_> = store.chats().unwrap().into_iter().map(|chat| (chat.id, chat.draft)).collect();
        all.sort();
        all
    };
    assert_eq!(drafts(&store), [(chat, "كنت هقول".to_owned()), (other, String::new())]);
    store.set_draft(chat, "").unwrap();
    assert!(drafts(&store).iter().all(|(_, draft)| draft.is_empty()));
}

#[test]
fn each_person_has_one_vote_and_may_change_it() {
    let (mut store, chat) = store_with_chat();
    let mut poll = message(chat, "poll", 1, Media { extra: "1\nبيتزا\nكشري".into(), ..Default::default() });
    poll.kind = Kind::Poll;
    store.insert_messages(&[poll]).unwrap();
    store.vote("a@s", "poll", "x@s", &[0], 10).unwrap();
    store.vote("a@s", "poll", "me", &[0], 10).unwrap();
    store.vote("a@s", "poll", "x@s", &[1], 20).unwrap();
    store.vote("a@s", "poll", "x@s", &[0], 15).unwrap();
    store.vote("nowhere@s", "poll", "x@s", &[0], 15).unwrap();
    let read = |store: &Store| store.page(chat, None, 1).unwrap().remove(0).poll.unwrap();
    let poll = read(&store);
    let votes: Vec<_> = poll.options.iter().map(|option| (option.votes, option.mine)).collect();
    assert_eq!((votes, poll.voters, poll.most), (vec![(1, true), (1, false)], 2, 1));
    store.vote("a@s", "poll", "me", &[], 30).unwrap();
    assert_eq!(read(&store).voters, 1, "a vote taken back does not count");
    store.vote("a@s", "poll", "x@s", &[9], 40).unwrap();
    assert!(read(&store).options.iter().all(|option| option.votes == 0));
}

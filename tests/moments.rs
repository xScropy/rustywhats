//! Statuses that last a day, and messages sent later.

use rustywhats::store::calls::{NewCall, Outcome};
use rustywhats::store::later::Plan;
use rustywhats::store::receipts::{Response, Times};
use rustywhats::store::statuses::{Audience, CHAT, LASTS};
use rustywhats::store::sync::Incoming;
use rustywhats::store::{Kind, Media, NewMessage, Quote, Status, Store};

const SARA: &str = "966500000001@s.whatsapp.net";
const OMAR: &str = "966500000002@s.whatsapp.net";
const NOW: i64 = 1_000_000;

fn incoming(chat: &str, sender: &str, id: &str, time: i64, text: &str) -> Incoming {
    Incoming {
        chat: chat.into(),
        is_group: false,
        sender: sender.into(),
        push_name: "سارة".into(),
        remote_id: id.into(),
        time,
        outgoing: false,
        status: Status::Delivered,
        kind: Kind::Text,
        text: text.into(),
        payload: Some(vec![1, 2]),
        thumb: None,
        media: Media::default(),
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: false,
    }
}

#[test]
fn statuses_stay_out_of_the_chats_and_end_after_a_day() {
    let mut store = Store::in_memory().unwrap();
    let old = NOW - LASTS;
    let batch = [
        incoming(CHAT, OMAR, "1", NOW - 50, "findable"),
        incoming(CHAT, SARA, "2", NOW - 40, "a"),
        incoming(CHAT, SARA, "3", NOW - 90, "b"),
        incoming(CHAT, SARA, "4", old, "gone"),
    ];
    assert!(store.save_with_news(&batch, NOW).unwrap().is_empty(), "no notice for a status");
    assert!(store.chats().unwrap().is_empty() && store.search("findable", 9).unwrap().is_empty());
    assert!(store.unnamed_groups().unwrap().is_empty());

    let authors = store.statuses(NOW).unwrap();
    let ids = |at: usize| -> Vec<&str> { authors[at].items.iter().map(|item| item.remote_id.as_str()).collect() };
    assert_eq!((authors.len(), ids(0), ids(1)), (2, vec!["3", "2"], vec!["1"]), "the latest person first");

    store.mark_seen(authors[0].items[0].id).unwrap();
    let authors = store.statuses(NOW).unwrap();
    assert_eq!((authors[0].first_new(), authors[0].has_new()), (1, true));
    store.mark_seen(authors[0].items[1].id).unwrap();
    assert_eq!(store.statuses(NOW).unwrap()[1].person.jid, SARA, "seen ones go below");
    store.mute_statuses(OMAR, true).unwrap();
    assert_eq!(store.statuses(NOW).unwrap()[1].person.jid, OMAR, "muted ones go last");

    let gone = store.statuses(NOW - LASTS + 1).unwrap();
    assert!(gone.iter().any(|author| author.items.iter().any(|item| item.remote_id == "4")));
    store.set_file(gone[0].items[0].id, "x.jpg").unwrap();
    assert_eq!(store.expire_statuses(NOW).unwrap(), ["x.jpg"]);
    assert_eq!(store.expire_statuses(NOW + LASTS).unwrap().len(), 0);
    assert!(store.statuses(NOW).unwrap().is_empty());
}

#[test]
fn your_status_keeps_who_it_was_for_and_who_saw_it() {
    let mut store = Store::in_memory().unwrap();
    let chat_id = store.status_chat().unwrap();
    let message = NewMessage {
        chat_id,
        sender: "me".into(),
        remote_id: "9".into(),
        time: NOW,
        outgoing: true,
        text: "نص".into(),
        media: Media { tint: 0xFF8A_4B2A, ..Default::default() },
        ..Default::default()
    };
    let id = store.queue_status(&message, Audience::Only, &[SARA.into(), OMAR.into()]).unwrap().unwrap();
    assert_eq!(store.due_outgoing(NOW, 5).unwrap()[0].media.tint, 0xFF8A_4B2A);
    assert_eq!(store.status_audience(id).unwrap(), Some((Audience::Only, vec![SARA.into(), OMAR.into()])));
    assert!(store.is_status("9").unwrap() && !store.is_status("8").unwrap());
    store.note_receipts(CHAT, &["9".into()], SARA, Times { delivered: NOW, read: NOW, played: 0 }).unwrap();
    let info = store.info(id).unwrap();
    assert_eq!((info.read.len(), info.waiting.len(), info.complete), (1, 0, true));
    store.expire_statuses(NOW + LASTS).unwrap();
    assert!(store.due_outgoing(NOW, 5).unwrap().is_empty() && store.status_audience(id).unwrap().is_none());
}

#[test]
fn your_status_tells_who_reacted_answered_and_shared_it() {
    let mut store = Store::in_memory().unwrap();
    let chat_id = store.status_chat().unwrap();
    let of = |id: &str, outgoing| NewMessage {
        chat_id,
        sender: if outgoing { "me" } else { SARA }.into(),
        remote_id: id.into(),
        time: NOW,
        outgoing,
        text: "نص".into(),
        ..Default::default()
    };
    store.insert_messages(&[of("9", true), of("8", false)]).unwrap();
    let id = store.statuses(NOW).unwrap()[0].items[0].id;
    store.set_contact(OMAR, Some("Omar"), None).unwrap();
    store.react(CHAT, "9", "5@lid", "💚", NOW + 1).unwrap();
    store.note_reshare("9", "5@lid", NOW + 2).unwrap();
    store.note_reshare("9", "5@lid", NOW + 3).unwrap();
    store.note_reshare("8", OMAR, NOW).unwrap();
    let quote = |id: &str| Some(Quote { remote_id: id.into(), sender: "me".into(), sender_name: String::new(), text: "نص".into() });
    let answer = Incoming { quote: quote("9"), ..incoming(SARA, SARA, "a", NOW + 4, "جميل") };
    let other = Incoming { quote: quote("7"), ..incoming(SARA, SARA, "b", NOW + 5, "x") };
    store.save_incoming(&[answer, other]).unwrap();
    // The number behind the private address becomes known later.
    store.learn_aliases(&[("5@lid".into(), OMAR.into())]).unwrap();

    let info = store.info(id).unwrap();
    let shown = |all: &[Response]| -> Vec<(String, String, i64)> {
        all.iter().map(|one| (one.person.jid.clone(), one.text.clone(), one.time)).collect()
    };
    assert_eq!(shown(&info.reactions), [(OMAR.into(), "💚".into(), NOW + 1)]);
    assert_eq!(shown(&info.replies), [(SARA.into(), "جميل".into(), NOW + 4)]);
    assert_eq!(shown(&info.reshares), [(OMAR.into(), String::new(), NOW + 2)]);
    let theirs = store.statuses(NOW).unwrap()[1].items[0].id;
    assert!(store.info(theirs).unwrap().reshares.is_empty(), "only yours");
}

#[test]
fn only_saved_people_with_a_number_can_see_a_status() {
    let mut store = Store::in_memory().unwrap();
    store.use_account(OMAR).unwrap();
    for (jid, saved, push) in [(SARA, Some("سارة"), None), (OMAR, Some("Me"), None), ("5@lid", Some("ب"), None), ("6@s.whatsapp.net", None, Some("غريب"))] {
        store.set_contact(jid, saved, push).unwrap();
    }
    let people: Vec<String> = store.saved_contacts().unwrap().into_iter().map(|person| person.jid).collect();
    assert_eq!(people, [SARA]);
}

#[test]
fn a_message_for_later_is_sent_once_or_asked_about() {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat(SARA, "سارة", false).unwrap();
    let soon = store.schedule(chat, "قريب", NOW + 60).unwrap();
    let far = store.schedule(chat, "بعيد", NOW + 9_000).unwrap();
    store.set_plan(soon, Plan::Here).unwrap();
    assert!(store.due_here(NOW + 59).unwrap().is_empty() && !store.find_missed(NOW + 60).unwrap());
    assert_eq!(store.due_here(NOW + 60).unwrap()[0].id, soon);
    assert!(store.release(soon, "A1", NOW + 60).unwrap());
    assert!(!store.release(soon, "A2", NOW + 61).unwrap(), "never twice");
    let queued = store.due_outgoing(NOW + 61, 9).unwrap();
    assert_eq!((queued.len(), queued[0].text.as_str(), queued[0].time), (1, "قريب", NOW + 60));

    // The computer was off at the time: the user decides.
    assert!(store.find_missed(NOW + 9_000 + 301).unwrap());
    assert!(store.due_here(NOW + 99_999).unwrap().is_empty());
    assert_eq!(store.scheduled().unwrap()[0].plan, Plan::Missed);
    assert!(!store.find_missed(NOW + 99_999).unwrap(), "told once");
    store.unschedule(far).unwrap();
    assert!(store.scheduled().unwrap().is_empty());
}

#[test]
fn a_repeated_message_goes_every_day_and_skips_missed_ones() {
    const DAY: i64 = 86_400;
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat(SARA, "سارة", false).unwrap();
    // On a full minute, as they are chosen.
    let first = NOW / 60 * 60 + 60;
    let id = store.schedule_again(chat, "صباح الخير", first, 1).unwrap();
    assert_eq!(store.due_here(first).unwrap()[0].id, id, "never handed to WhatsApp");
    assert!(store.release(id, "A1", first).unwrap());
    let next = store.scheduled().unwrap()[0].send_at;
    assert!((next - first - DAY).abs() <= 3_600, "the same hour, whatever the clock did");
    assert!(store.due_here(first + 60).unwrap().is_empty());
    // The computer was off for three days.
    assert!(!store.find_missed(next + 3 * DAY + 4_000).unwrap(), "nothing is asked");
    let later = store.scheduled().unwrap()[0].clone();
    assert!(later.send_at > next + 3 * DAY + 4_000 && later.plan == Plan::Here);
    assert_eq!(store.page(chat, None, 9).unwrap().len(), 1);
}

#[test]
fn a_message_whatsapp_holds_is_never_sent_from_here_as_well() {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat(SARA, "سارة", false).unwrap();
    let id = store.schedule(chat, "أهلا", NOW + 60).unwrap();
    store.hand_over(id, "REMOTE", "KEY").unwrap();
    // As after a crash between asking and the answer.
    assert_eq!(store.scheduled().unwrap()[0].plan, Plan::Unsure);
    assert!(!store.find_missed(NOW + 99_999).unwrap() && store.due_here(NOW + 99_999).unwrap().is_empty());
    assert!(!store.was_posted("").unwrap() && !store.was_posted("OTHER").unwrap());
    assert!(store.was_posted("KEY").unwrap());
    assert!(!store.was_posted("KEY").unwrap(), "WhatsApp may say it twice");
    let page = store.page(chat, None, 9).unwrap();
    assert_eq!((page.len(), page[0].remote_id.as_str(), page[0].status), (1, "REMOTE", Status::Sent));
    assert!(store.due_outgoing(NOW + 99_999, 9).unwrap().is_empty());
}

#[test]
fn a_locked_message_waits_for_its_key() {
    let mut store = Store::in_memory().unwrap();
    store.keep_sealed("K", &incoming(SARA, SARA, "7", 0, ""), Some(&[5; 32])).unwrap();
    let (kept, key) = store.sealed("K").unwrap().unwrap();
    assert_eq!((kept.remote_id.as_str(), kept.payload, key), ("7", Some(vec![1, 2]), Some(vec![5; 32])));
    assert!(store.chats().unwrap().is_empty(), "nothing is shown before its time");
    store.drop_sealed("K").unwrap();
    assert!(store.sealed("K").unwrap().is_none());
}

#[test]
fn an_answered_call_never_becomes_a_missed_one() {
    let mut store = Store::in_memory().unwrap();
    store.learn_aliases(&[("5@lid".into(), SARA.into())]).unwrap();
    store.set_contact(SARA, Some("سارة"), None).unwrap();
    let call = |id: &str, time, seconds, outcome| NewCall {
        id: id.into(),
        jid: "5@lid".into(),
        incoming: true,
        video: false,
        time,
        seconds,
        outcome,
    };
    store.log_call(&call("a", 5, 60, Outcome::Answered)).unwrap();
    store.log_call(&call("a", 6, 0, Outcome::Missed)).unwrap();
    store.log_call(&call("b", 9, 0, Outcome::Missed)).unwrap();
    store.log_call(&call("b", 9, 0, Outcome::Elsewhere)).unwrap();
    let calls = store.calls(9).unwrap();
    let shown: Vec<_> = calls.iter().map(|call| (call.person.name(), call.time, call.seconds, call.outcome)).collect();
    assert_eq!(shown, [("سارة".into(), 9, 0, Outcome::Elsewhere), ("سارة".into(), 5, 60, Outcome::Answered)]);
    store.wipe().unwrap();
    assert!(store.calls(9).unwrap().is_empty());
}

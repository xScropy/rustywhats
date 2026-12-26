use rustywhats::store::{Cursor, NewMessage, Status, Store, demo, worker::Worker};

fn message(chat_id: i64, remote_id: &str, time: i64, text: &str) -> NewMessage {
    NewMessage {
        chat_id,
        sender: "friend".into(),
        remote_id: remote_id.into(),
        time,
        outgoing: false,
        status: Status::Delivered,
        text: text.into(),
        unread: true,
        ..Default::default()
    }
}

fn store_with_chat() -> (Store, i64) {
    let mut store = Store::in_memory().unwrap();
    let chat = store.upsert_chat("a@s", "سارة", false).unwrap();
    (store, chat)
}

fn texts(messages: Vec<rustywhats::store::Message>) -> Vec<String> {
    messages.into_iter().map(|m| m.text).collect()
}

#[test]
fn a_repeated_message_is_stored_once() {
    let (mut store, chat) = store_with_chat();
    let batch = [message(chat, "1", 10, "مرحبا"), message(chat, "1", 10, "مرحبا")];
    assert_eq!(store.insert_messages(&batch), Ok(1));
    assert_eq!(store.insert_messages(&batch), Ok(0));
    assert_eq!(store.page(chat, None, 10).unwrap().len(), 1);
    assert_eq!(store.chats().unwrap()[0].unread, 1);
}

#[test]
fn a_failing_batch_saves_nothing() {
    let (mut store, chat) = store_with_chat();
    let missing_chat = 999;
    let batch = [message(chat, "1", 10, "a"), message(missing_chat, "2", 11, "b")];
    assert!(store.insert_messages(&batch).is_err());
    assert!(store.page(chat, None, 10).unwrap().is_empty());
}

#[test]
fn pages_cover_every_message_once_even_with_equal_times() {
    let (mut store, chat) = store_with_chat();
    let batch: Vec<_> =
        (0..25).map(|i| message(chat, &i.to_string(), 100 + i / 10, &i.to_string())).collect();
    store.insert_messages(&batch).unwrap();
    let mut seen: Vec<String> = Vec::new();
    let mut before: Option<Cursor> = None;
    loop {
        let page = store.page(chat, before, 7).unwrap();
        let Some(first) = page.first() else { break };
        before = Some(first.cursor());
        seen.splice(0..0, texts(page));
    }
    assert_eq!(seen, (0..25).map(|i| i.to_string()).collect::<Vec<_>>());
}

#[test]
fn older_history_does_not_replace_the_preview() {
    let (mut store, chat) = store_with_chat();
    store.insert_messages(&[message(chat, "2", 20, "new\nline")]).unwrap();
    store.insert_messages(&[message(chat, "1", 10, "old")]).unwrap();
    let chat = &store.chats().unwrap()[0];
    assert_eq!((chat.last_text.as_str(), chat.last_time), ("new line", 20));
}

#[test]
fn chats_are_pinned_first_then_newest() {
    let mut store = Store::in_memory().unwrap();
    let ids: Vec<_> =
        ["a", "b", "c"].iter().map(|jid| store.upsert_chat(jid, jid, false).unwrap()).collect();
    for (time, id) in ids.iter().enumerate() {
        store.insert_messages(&[message(*id, "1", time as i64, "x")]).unwrap();
    }
    store.set_pinned(ids[0], true).unwrap();
    let order: Vec<_> = store.chats().unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(order, ["a", "c", "b"]);
}

#[test]
fn search_ignores_arabic_spelling_variants() {
    let (mut store, chat) = store_with_chat();
    store
        .insert_messages(&[
            message(chat, "1", 1, "ذهبتُ إلى المدرسة مع أحمد"),
            message(chat, "2", 2, "Meeting at the office"),
        ])
        .unwrap();
    assert_eq!(store.search("المدرسه احمد", 10).unwrap().len(), 1);
    assert_eq!(store.search("مدر", 10).unwrap().len(), 0, "matches start at a word's start");
    assert_eq!(store.search("المدر", 10).unwrap().len(), 1, "the last word may be unfinished");
    assert_eq!(store.search("MEET", 10).unwrap().len(), 1);
}

#[test]
fn search_input_is_never_treated_as_syntax() {
    let (store, _) = store_with_chat();
    for query in ["\"", "a OR", "NEAR(", "*", "", "text:x", "-", "'; DROP TABLE chats"] {
        assert!(store.search(query, 10).unwrap().is_empty(), "{query}");
    }
}

#[test]
fn queued_messages_survive_a_restart_and_are_sent_once() {
    let folder = std::env::temp_dir().join(format!("rustywhats-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("queue.db");
    let id = {
        let mut store = Store::open(&path).unwrap();
        let chat = store.upsert_chat("a@s", "a", false).unwrap();
        let outgoing = NewMessage {
            outgoing: true,
            status: Status::Waiting,
            unread: false,
            ..message(chat, "fixed-id", 5, "hi")
        };
        let id = store.queue_outgoing(&outgoing).unwrap().unwrap();
        assert_eq!(store.queue_outgoing(&outgoing), Ok(None), "same id is queued once");
        id
    };
    {
        let mut store = Store::open(&path).unwrap();
        let due = store.due_outgoing(100, 10).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].remote_id, "fixed-id");
        store.retry_later(id, 100).unwrap();
        assert!(store.due_outgoing(100, 10).unwrap().is_empty());
        assert_eq!(store.due_outgoing(115, 10).unwrap().len(), 1);
        store.advance_status(id, Status::Sent).unwrap();
        assert!(store.due_outgoing(i64::MAX, 10).unwrap().is_empty());
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn late_receipts_do_not_move_status_back() {
    let (mut store, chat) = store_with_chat();
    store.insert_messages(&[message(chat, "1", 1, "x")]).unwrap();
    let id = store.page(chat, None, 1).unwrap()[0].id;
    store.advance_status(id, Status::Read).unwrap();
    store.advance_status(id, Status::Delivered).unwrap();
    assert_eq!(store.page(chat, None, 1).unwrap()[0].status, Status::Read);
}

#[test]
fn worker_finishes_queued_jobs_before_closing() {
    let (send, receive) = std::sync::mpsc::channel();
    let worker = Worker::start(Store::in_memory().unwrap()).unwrap();
    for index in 0..50 {
        let send = send.clone();
        worker.run(move |_| send.send(index).unwrap());
    }
    drop(worker);
    drop(send);
    assert_eq!(receive.iter().collect::<Vec<_>>(), (0..50).collect::<Vec<_>>());
}

#[test]
fn demo_data_has_the_requested_size() {
    let mut store = Store::in_memory().unwrap();
    demo::fill(&mut store, 30, 2_000, 1_000_000).unwrap();
    let chats = store.chats().unwrap();
    let total: usize = chats.iter().map(|c| store.page(c.id, None, 5_000).unwrap().len()).sum();
    assert_eq!((chats.len(), total), (30, 2_000));
}

#[test]
fn newer_pages_continue_from_a_position() {
    let (mut store, chat) = store_with_chat();
    let batch: Vec<_> = (0..10).map(|i| message(chat, &i.to_string(), 5, &i.to_string())).collect();
    store.insert_messages(&batch).unwrap();
    let all = store.page(chat, None, 100).unwrap();
    let after = store.page_after(chat, all[3].cursor(), 4).unwrap();
    assert_eq!(texts(after), ["4", "5", "6", "7"]);
}

//! A window with a few made-up chats, for checking how things look. Recording
//! uses a generated tone and nothing is sent anywhere.
//!
//!     cargo run --no-default-features --example chat_check

use std::time::{Instant, SystemTime};

use rustywhats::store::chats::ChatChange;
use rustywhats::store::later::Plan;
use rustywhats::store::people::Picture;
use rustywhats::store::receipts::Times;
use rustywhats::store::sync::{ChatState, Incoming};
use rustywhats::store::{Kind, Media, Quote, Status, Store};
use rustywhats::ui::app::{Options, run};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const GROUP: &str = "1@g.us";
const PEOPLE: [(&str, &str); 4] = [
    ("966500000001@s.whatsapp.net", "سارة أحمد"),
    ("966500000002@s.whatsapp.net", "Omar Khalid"),
    ("966500000003@s.whatsapp.net", "نورة"),
    ("966500000004@s.whatsapp.net", "Yusuf"),
];

/// A drawn face on a coloured ground, as an uncompressed picture.
fn face(ground: [u8; 3]) -> Vec<u8> {
    const SIDE: i32 = 96;
    let mut file = b"BM".to_vec();
    file.extend((54 + SIDE * SIDE * 3).to_le_bytes());
    file.extend([0; 4]);
    file.extend(54i32.to_le_bytes());
    file.extend(40i32.to_le_bytes());
    file.extend(SIDE.to_le_bytes());
    file.extend(SIDE.to_le_bytes());
    file.extend([1, 0, 24, 0]);
    file.extend([0; 24]);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let inside = |cx: i32, cy: i32, r: i32| (x - cx).pow(2) + (y - cy).pow(2) < r * r;
            let skin = inside(48, 56, 22) || inside(48, 2, 34);
            file.extend(if skin { [180, 205, 235] } else { ground });
        }
    }
    file
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs() as i64;
    let mut store = Store::in_memory()?;
    let mut count = 0;
    let mut message = |who: usize, text: &str| {
        count += 1;
        let outgoing = who == 9;
        let (jid, name) = PEOPLE[who % PEOPLE.len()];
        Incoming {
            chat: GROUP.into(),
            is_group: true,
            sender: jid.into(),
            push_name: if outgoing { String::new() } else { name.into() },
            remote_id: count.to_string(),
            time: now - 3_600 + count * 60,
            outgoing,
            status: Status::Read,
            kind: Kind::Text,
            text: text.into(),
            payload: None,
            thumb: None,
            media: Media::default(),
            quote: None,
            forwarded: false,
            mentions: Vec::new(),
            unread: false,
        }
    };
    let voice = |seconds: u32, base: Incoming| Incoming {
        kind: Kind::Voice,
        media: Media {
            seconds,
            waveform: (0..64).map(|at| ((at as f32 * 0.7).sin().abs() * 70.0 + (at % 7) as f32 * 4.0) as u8).collect(),
            ..Default::default()
        },
        ..base
    };
    let mut messages = vec![
        message(0, "السلام عليكم، متى نجتمع؟"),
        message(1, "I'm free after 5 pm"),
        message(1, "أو بكرة الصباح"),
        message(2, "تمام، نلتقي في office الساعة 5:30"),
        message(9, "Good, see you there 👍 😂 ❤️ تمام 🌹 يا جماعة 🇪🇬 🤍 ✓ ♪ ❤"),
    ];
    messages.push(voice(17, message(3, "")));
    messages.push(voice(5, message(9, "")));
    let mut reply = message(0, "ممتاز، وصلت الرسالة");
    reply.quote = Some(Quote {
        remote_id: "2".into(),
        sender: PEOPLE[1].0.into(),
        sender_name: String::new(),
        text: "I'm free after 5 pm".into(),
    });
    messages.push(reply);
    let folder = std::env::temp_dir().join("rustywhats-chat-check");
    std::fs::create_dir_all(&folder)?;
    let photo = folder.join("photo.bmp");
    std::fs::write(&photo, face([200, 160, 60]))?;
    let mut picture = message(2, "الصورة من المكتب");
    (picture.kind, picture.thumb) = (Kind::Photo, Some(face([200, 160, 60])));
    (picture.media.width, picture.media.height) = (1200, 900);
    messages.push(picture);
    let mut report = message(1, "للمراجعة قبل الاجتماع");
    report.kind = Kind::File;
    (report.media.name, report.media.size) = ("تقرير المشروع النهائي 2026.pdf".into(), 2_340_000);
    messages.push(report);
    let mut program = message(3, "");
    program.kind = Kind::File;
    (program.media.name, program.media.size) = ("setup.exe".into(), 48_000_000);
    messages.push(program);
    let mut called = message(0, "يا @966500000002 و @966500000004 شوفوا الملف ده");
    called.mentions = vec![PEOPLE[1].0.into(), PEOPLE[3].0.into()];
    messages.push(called);
    let mut linked = message(9, "شوف https://example.com/plan وقول لي رأيك");
    linked.media.title = "خطة المشروع – Example".into();
    linked.media.detail = "كل المواعيد والمهام في صفحة واحدة".into();
    messages.push(linked);
    let clip = folder.join("clip.mp4");
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let session = rustywhats::video::Session::start()?;
    rustywhats::video::write_sample(&clip, 640, 360, 150)?;
    drop(session);
    let mut film = message(2, "الفيديو جاهز");
    (film.kind, film.thumb) = (Kind::Video, Some(face([60, 160, 120])));
    (film.media.seconds, film.media.width, film.media.height) = (5, 640, 360);
    messages.push(film);
    // Coloured discs as stickers; the last one changes colour.
    let disc = |ground: [u8; 3]| {
        let data = (0..512 * 512)
            .flat_map(|at: i32| {
                let (x, y) = (at % 512 - 256, at / 512 - 256);
                let inside = x * x + y * y < 230 * 230;
                let eye = (x.abs() - 80).pow(2) + (y + 60).pow(2) < 900;
                let mouth = x * x + y * y < 150 * 150 && x * x + y * y > 120 * 120 && y > 40;
                match (inside, eye || mouth) {
                    (true, true) => [40, 30, 30, 255],
                    (true, false) => [ground[0], ground[1], ground[2], 255],
                    _ => [0; 4],
                }
            })
            .collect();
        rustywhats::sticker::make(rustywhats::sticker::Picture { width: 512, height: 512, data }).expect("sticker")
    };
    let discs = [disc([70, 200, 250]), disc([200, 160, 90]), disc([120, 200, 120])];
    let mut stickers: Vec<Vec<u8>> = discs.to_vec();
    stickers.push(rustywhats::sticker::animate(&discs, 300));
    for (at, file) in stickers.iter().enumerate() {
        std::fs::write(folder.join(format!("sticker-{at}.webp")), file)?;
        let mut sticker = message(at, "");
        sticker.kind = Kind::Sticker;
        sticker.media.hash = at.to_string();
        (sticker.media.width, sticker.media.height, sticker.media.seconds) = (512, 512, u32::from(at % 2 == 1) * 2);
        messages.push(sticker);
    }
    let mut place = message(1, "");
    place.kind = Kind::Location;
    place.media.extra = "30.044400,31.235700".into();
    (place.media.title, place.media.detail) = ("ميدان التحرير".into(), "وسط البلد، القاهرة".into());
    messages.push(place);
    let mut card = message(2, "");
    card.kind = Kind::Contact;
    card.media.extra = format!("عمر خالد\t+966 50 000 0002\t{}", PEOPLE[1].0);
    messages.push(card);
    let mut once = message(0, "");
    (once.kind, once.media.once) = (Kind::Photo, 1);
    messages.push(once);
    let mut poll = message(3, "نتغدى فين بكرة؟");
    poll.kind = Kind::Poll;
    poll.remote_id = "poll".into();
    poll.media.extra = "1\nبيتزا\nكشري\nSushi".into();
    messages.push(poll);
    messages.push(message(1, "*مهم:* الاجتماع _بكرة_ مش ~النهاردة~، والملف اسمه `plan.pdf`"));
    let state = ChatState { name: Some("فريق المشروع".into()), ..Default::default() };
    store.save_history(GROUP, true, &state, &messages)?;
    for (jid, name) in PEOPLE {
        let hello = Incoming { chat: jid.into(), is_group: false, ..message(0, "أهلا") };
        store.save_incoming(&[Incoming { sender: jid.into(), push_name: name.into(), time: now - 86_400, ..hello }])?;
    }
    for (who, choice) in [(PEOPLE[0].0, 1), (PEOPLE[1].0, 1), (PEOPLE[2].0, 0), ("me", 1)] {
        store.vote(GROUP, "poll", who, &[choice], now)?;
    }
    let chats = store.chats()?;
    let of = |who: usize| chats.iter().find(|chat| chat.jid == PEOPLE[who].0).map(|chat| chat.id).unwrap_or_default();
    store.change_chat(of(0), ChatChange::Pinned(true))?;
    store.change_chat(of(1), ChatChange::MutedUntil(i64::MAX))?;
    store.change_chat(of(1), ChatChange::Favorite(true))?;
    store.change_chat(of(2), ChatChange::Archived(true))?;
    let work = store.add_folder("شغل")?;
    store.put_in_folder(work, of(1), true)?;
    store.add_folder("Family")?;
    store.set_draft(of(3), "كنت هقول لك إن")?;
    let chat = chats.into_iter().find(|chat| chat.is_group).ok_or("no group")?;
    let newest = store.page(chat.id, None, 60)?.into_iter().find(|m| m.kind == Kind::Photo).ok_or("no photo")?;
    store.set_file(newest.id, &photo.to_string_lossy())?;
    let page = store.page(chat.id, None, 60)?;
    for sticker in page.iter().filter(|m| m.kind == Kind::Sticker) {
        let file = folder.join(format!("sticker-{}.webp", sticker.media.hash));
        store.set_file(sticker.id, &file.to_string_lossy())?;
    }
    store.toggle_favorite("1", now)?;
    let film = page.into_iter().find(|m| m.kind == Kind::Video).ok_or("no video")?;
    store.set_file(film.id, &clip.to_string_lossy())?;
    store.edit(GROUP, "3", PEOPLE[1].0, "أو بكرة الصباح، أفضل")?;
    store.revoke(GROUP, "1", PEOPLE[0].0)?;
    store.react(GROUP, "4", PEOPLE[0].0, "👍", now)?;
    store.react(GROUP, "4", PEOPLE[1].0, "👍", now)?;
    store.react(GROUP, "4", "me", "❤️", now)?;
    store.use_account(PEOPLE[3].0)?;
    let statuses = store.status_chat()?;
    let status = |sender: usize, id: &str, ago: i64, text: &str, tint: u32| rustywhats::store::NewMessage {
        chat_id: statuses,
        sender: if sender == 9 { "me".into() } else { PEOPLE[sender].0.into() },
        outgoing: sender == 9,
        remote_id: id.into(),
        time: now - ago,
        text: text.into(),
        media: Media { tint, ..Default::default() },
        ..Default::default()
    };
    let mut pictured = status(1, "s3", 7_000, "View from the office اليوم", 0);
    (pictured.kind, pictured.thumb) = (Kind::Photo, Some(face([60, 120, 160])));
    store.insert_messages(&[
        status(0, "s1", 5_000, "صباح الخير، أول يوم في المشروع الجديد 🌹", 0xFF8A_4B2A),
        status(0, "s2", 900, "Office move is done, شكرا لكل الفريق", 0xFF24_696A),
        pictured,
        status(2, "s4", 60_000, "تم", 0xFF6E_4478),
        status(9, "s5", 3_000, "إجازة سعيدة للجميع", 0xFF4F_6B34),
    ])?;
    let seen: Vec<i64> = store.statuses(now)?.iter().flat_map(|a| &a.items).filter(|i| i.remote_id == "s4").map(|i| i.id).collect();
    store.mark_seen(seen[0])?;
    store.note_receipts("status@broadcast", &["s5".into()], PEOPLE[0].0, Times { delivered: now, read: now, played: 0 })?;
    store.react("status@broadcast", "s5", PEOPLE[1].0, "❤️", now)?;
    for (at, (jid, name)) in PEOPLE.iter().enumerate().take(3) {
        store.set_contact(jid, Some(name), None)?;
        let id = store.schedule(chat.id, ["نأكد موعد الاجتماع بكرة", "Send the report", "تمام"][at], now + [3_600, 90_000, -900][at])?;
        store.set_plan(id, [Plan::WhatsApp, Plan::Here, Plan::Missed][at])?;
    }
    if let Some(look) = std::env::args().nth(1) {
        store.set_setting("look", &look)?;
    }
    store.set_profile(PEOPLE[0].0, Some("sara.a"), Some("الحمد لله دائما"))?;
    let members: Vec<String> = PEOPLE.iter().map(|(jid, _)| jid.to_string()).collect();
    store.set_members(GROUP, &members, &[])?;
    store.set_admins(GROUP, &[PEOPLE[1].0.into()], Default::default())?;
    let seen = |read| Times { delivered: now - 3_000, read, played: 0 };
    store.note_receipts(GROUP, &["7".into()], PEOPLE[0].0, seen(now - 2_000))?;
    store.note_receipts(GROUP, &["7".into()], PEOPLE[1].0, seen(now - 900))?;
    store.note_receipts(GROUP, &["7".into()], PEOPLE[2].0, seen(0))?;
    for (who, ground) in [(0, [150, 90, 40]), (1, [60, 120, 60])] {
        let picture = Picture { picture_id: "1".into(), checked: now, data: Some(face(ground)) };
        store.set_picture(PEOPLE[who].0, &picture)?;
    }
    run(
        store,
        Options {
            connect: None,
            folder,
            tone: true,
            demo: false,
            measure: false,
            tray: false,
            accounts: None,
            place: None,
            started: Instant::now(),
        },
    )?;
    Ok(())
}

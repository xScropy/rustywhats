//! The window with made-up people and chats, for the pictures in the README.
//! Nothing is sent anywhere, and nobody in it is real.
//!
//!     cargo run --no-default-features --example showcase -- light

use std::time::{Instant, SystemTime};

use rustywhats::store::chats::ChatChange;
use rustywhats::store::labels::QuickReply;
use rustywhats::store::people::Picture;
use rustywhats::store::sync::{ChatState, Incoming};
use rustywhats::store::{Kind, Media, NewMessage, Quote, Status, Store};
use rustywhats::ui::app::{Options, run};

const HIKERS: &str = "1@g.us";
const DESIGN: &str = "2@g.us";
/// Numbers from the range kept for fiction.
const PEOPLE: [(&str, &str); 7] = [
    ("15555550101@s.whatsapp.net", "Maya Chen"),
    ("15555550102@s.whatsapp.net", "Leo Martins"),
    ("15555550103@s.whatsapp.net", "Nora Lindqvist"),
    ("15555550104@s.whatsapp.net", "Omar Haddad"),
    ("15555550105@s.whatsapp.net", "Priya Raman"),
    ("15555550106@s.whatsapp.net", "Dad"),
    ("15555550107@s.whatsapp.net", "Sam Okafor"),
];
/// You, wherever the examples below say who wrote something.
const ME: usize = 9;

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    let part = part.clamp(0.0, 1.0);
    std::array::from_fn(|at| a[at] + (b[at] - a[at]) * part)
}

/// An uncompressed picture from a colour for each point, with smooth edges.
fn picture(width: i32, height: i32, color: impl Fn(f32, f32) -> Rgb) -> Vec<u8> {
    let row = (width * 3 + 3) / 4 * 4;
    let mut file = b"BM".to_vec();
    for number in [54 + row * height, 0, 54, 40, width, height] {
        file.extend(number.to_le_bytes());
    }
    file.extend([1, 0, 24, 0]);
    file.extend([0; 24]);
    for y in (0..height).rev() {
        let mut line = Vec::with_capacity(row as usize);
        for x in 0..width {
            let mut sum = [0.0; 3];
            for step in 0..9 {
                let at = |pixel: i32, step: i32, side: i32| (pixel as f32 + (step as f32 + 0.5) / 3.0) / side as f32;
                let part = color(at(x, step % 3, width), at(y, step / 3, height));
                sum = std::array::from_fn(|at| sum[at] + part[at] / 9.0);
            }
            line.extend([sum[2], sum[1], sum[0]].map(|part| part.clamp(0.0, 255.0) as u8));
        }
        line.resize(row as usize, 0);
        file.extend(line);
    }
    file
}

/// A simple drawn face: ground, skin, hair and shirt, and whether the hair is
/// long.
fn face([ground, skin, hair, shirt]: [Rgb; 4], long: bool) -> Vec<u8> {
    picture(192, 192, |x, y| {
        let oval = |cx: f32, cy: f32, rx: f32, ry: f32| ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) < 1.0;
        let eye = oval(0.43, 0.45, 0.018, 0.026) || oval(0.57, 0.45, 0.018, 0.026);
        let smile = oval(0.5, 0.54, 0.075, 0.055) && y > 0.555;
        if eye {
            return [45.0, 35.0, 35.0];
        }
        if smile {
            return [178.0, 72.0, 66.0];
        }
        if oval(0.5, 0.46, 0.155, 0.195) && !(oval(0.44, 0.27, 0.20, 0.10) || oval(0.60, 0.27, 0.14, 0.09)) {
            return skin;
        }
        if oval(0.5, 0.40, 0.205, 0.215) && y < 0.47 || long && oval(0.5, 0.52, 0.225, 0.29) && y < 0.74 {
            return hair;
        }
        if (0.44..0.56).contains(&x) && (0.6..0.75).contains(&y) {
            return mix(skin, [90.0, 50.0, 40.0], 0.18);
        }
        if oval(0.5, 1.02, 0.36, 0.30) {
            return shirt;
        }
        mix(ground, [255.0; 3], 0.28 - y * 0.35)
    })
}

/// Hills under an evening sky.
fn view(x: f32, y: f32) -> Rgb {
    let sun = ((x - 0.66).powi(2) * 2.2 + (y - 0.40).powi(2)).sqrt();
    let sky = mix([38.0, 52.0, 104.0], [255.0, 168.0, 112.0], y * 1.75);
    let mut color = if sun < 0.066 { [255.0, 238.0, 200.0] } else { mix([255.0, 214.0, 160.0], sky, sun * 2.6) };
    let ridge = |base: f32, height: f32, wide: f32, shift: f32| {
        let at = x * wide + shift;
        base - height * ((at).sin().abs() * 0.7 + (at * 2.3 + 1.0).sin().abs() * 0.3)
    };
    for (base, height, wide, shift, tone) in [
        (0.66, 0.20, 4.2, 0.4, [146.0, 104.0, 128.0]),
        (0.76, 0.20, 5.6, 2.2, [92.0, 72.0, 110.0]),
        (0.88, 0.17, 7.4, 0.9, [48.0, 50.0, 84.0]),
        (1.00, 0.13, 9.5, 2.9, [22.0, 28.0, 48.0]),
    ] {
        if y > ridge(base, height, wide, shift) {
            color = mix(tone, [255.0, 170.0, 120.0], (0.95 - y) * 0.32);
        }
    }
    color
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs() as i64;
    let folder = std::env::temp_dir().join("rustywhats-showcase");
    std::fs::create_dir_all(&folder)?;
    let mut store = Store::in_memory()?;
    let mut count = 0;
    let mut say = |chat: &str, who: usize, ago: i64, text: &str| {
        count += 1;
        let (jid, name) = if who == ME { ("me", "") } else { PEOPLE[who] };
        Incoming {
            chat: chat.into(),
            is_group: chat.ends_with("@g.us"),
            sender: jid.into(),
            push_name: name.into(),
            remote_id: format!("m{count}"),
            time: now - ago * 60,
            outgoing: who == ME,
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
    let voice = |seconds: u32, base: Incoming| {
        let wave = |at: i32| ((at as f32 * 0.55).sin().abs() * 60.0 + (at * 37 % 29) as f32 + 6.0) as u8;
        Incoming { kind: Kind::Voice, media: Media { seconds, waveform: (0..64).map(wave).collect(), ..Default::default() }, ..base }
    };

    let mut photo = say(HIKERS, 0, 52, "Sunrise from the ridge last time. Worth the 4 am alarm 🌄");
    (photo.kind, photo.thumb) = (Kind::Photo, Some(picture(160, 100, view)));
    (photo.media.width, photo.media.height) = (1280, 800);
    let photo_id = photo.remote_id.clone();
    let mut reply = say(HIKERS, ME, 44, "I'm in! Bringing coffee for everyone ☕");
    reply.quote = Some(Quote {
        remote_id: photo_id.clone(),
        sender: PEOPLE[0].0.into(),
        sender_name: String::new(),
        text: photo.text.clone(),
    });
    let mut named = say(HIKERS, 1, 31, "@15555550103 can you share the route? *Meet at 6:00*, _not_ 6:30 😄");
    named.mentions = vec![PEOPLE[2].0.into()];
    let mut poll = say(HIKERS, 2, 12, "Which trail on Saturday?");
    poll.kind = Kind::Poll;
    poll.media.extra = "1\nPine Ridge, 9 km\nLakeside loop, 6 km\nEagle Peak, 14 km".into();
    let poll_id = poll.remote_id.clone();
    let hikers = [photo, reply, named, voice(14, say(HIKERS, 2, 26, "")), poll];
    let named = |name: &str| ChatState { name: Some(name.into()), ..Default::default() };
    store.save_history(HIKERS, true, &named("Weekend Hikers"), &hikers)?;
    for (who, choice) in [(0, 0), (1, 0), (3, 1), (4, 0), (6, 2)] {
        store.vote(HIKERS, &poll_id, PEOPLE[who].0, &[choice], now)?;
    }
    store.vote(HIKERS, &poll_id, "me", &[0], now)?;
    for (who, emoji) in [(1, "❤️"), (2, "❤️"), (4, "🔥")] {
        store.react(HIKERS, &photo_id, PEOPLE[who].0, emoji, now)?;
    }

    let mut file = say(DESIGN, 4, 190, "Final version, ready for review");
    file.kind = Kind::File;
    (file.media.name, file.media.size) = ("Brand guidelines v3.pdf".into(), 4_820_000);
    let mut link = say(DESIGN, ME, 130, "Notes from today: https://example.com/notes");
    (link.media.title, link.media.detail) = ("Design review, week 52".into(), "Decisions, owners and open questions".into());
    let mut quiz = say(DESIGN, 1, 110, "Which font is in the new logo?");
    quiz.kind = Kind::Poll;
    quiz.media.extra = "1 2\nInter\nSource Sans\nOutfit".into();
    let quiz_id = quiz.remote_id.clone();
    let mut event = say(DESIGN, 4, 90, "Launch party\n📍 Rooftop, 5th floor\nBring a friend");
    event.kind = Kind::Event;
    let evening = now / 86_400 * 86_400 + 4 * 86_400 + 17 * 3_600;
    event.media.extra = format!("{evening}\n{}\n0", evening + 3 * 3_600);
    let event_id = event.remote_id.clone();
    let link_id = link.remote_id.clone();
    let design = [file, say(DESIGN, 3, 160, "Looks *great*. The new palette is so much calmer."), link, quiz, event];
    store.save_history(DESIGN, true, &named("Design Team"), &design)?;

    for (who, choice) in [("me", 0), (PEOPLE[3].0, 2), (PEOPLE[4].0, 2)] {
        store.vote(DESIGN, &quiz_id, who, &[choice], now)?;
    }
    for (who, choice) in [("me", 0), (PEOPLE[1].0, 0), (PEOPLE[3].0, 1)] {
        store.vote(DESIGN, &event_id, who, &[choice], now)?;
    }
    store.put_label("1", "Clients", 4)?;
    store.put_label("2", "To do", 2)?;
    store.set_labelled("1", DESIGN, "", true)?;
    store.set_labelled("2", DESIGN, "", true)?;
    store.set_labelled("2", DESIGN, &link_id, true)?;
    store.keep_quick_reply(&QuickReply { id: "1".into(), shortcut: "address".into(), text: "12 River Street, second floor".into() })?;
    store.keep_quick_reply(&QuickReply { id: "2".into(), shortcut: "thanks".into(), text: "Thank you! I will get back to you today.".into() })?;

    let last: [(usize, i64, &str, bool); 6] = [
        (0, 7, "See you at the station at 6 👋", true),
        (3, 95, "The contract is signed, sending it over now", true),
        (4, 240, "Thank you so much for today!", false),
        (5, 330, "Call me when you get home", false),
        (6, 1_500, "New personal best: 42:18 🏃", false),
        (1, 2_900, "Found your charger, it was in my bag", false),
    ];
    for (who, ago, text, unread) in last {
        let (jid, name) = PEOPLE[who];
        store.save_incoming(&[Incoming { unread, ..say(jid, who, ago, text) }])?;
        store.set_contact(jid, Some(name), None)?;
    }
    store.set_contact(PEOPLE[2].0, Some(PEOPLE[2].1), None)?;

    let looks: [([Rgb; 4], bool); 7] = [
        ([[242.0, 153.0, 102.0], [244.0, 208.0, 177.0], [38.0, 30.0, 32.0], [62.0, 98.0, 140.0]], true),
        ([[92.0, 148.0, 190.0], [224.0, 172.0, 130.0], [74.0, 48.0, 34.0], [240.0, 236.0, 228.0]], false),
        ([[126.0, 172.0, 138.0], [250.0, 220.0, 198.0], [222.0, 176.0, 104.0], [150.0, 72.0, 82.0]], true),
        ([[206.0, 178.0, 128.0], [206.0, 154.0, 114.0], [30.0, 26.0, 26.0], [44.0, 66.0, 62.0]], false),
        ([[176.0, 122.0, 168.0], [186.0, 130.0, 94.0], [28.0, 22.0, 26.0], [228.0, 168.0, 62.0]], true),
        ([[120.0, 136.0, 150.0], [238.0, 200.0, 172.0], [196.0, 196.0, 200.0], [82.0, 104.0, 86.0]], false),
        ([[232.0, 128.0, 118.0], [118.0, 78.0, 58.0], [24.0, 18.0, 18.0], [52.0, 122.0, 160.0]], false),
    ];
    for ((jid, _), (colors, long)) in PEOPLE.iter().zip(looks) {
        store.set_picture(jid, &Picture { picture_id: "1".into(), checked: now, data: Some(face(colors, long)) })?;
    }
    store.set_picture(HIKERS, &Picture { picture_id: "1".into(), checked: now, data: Some(picture(160, 160, view)) })?;

    let chats = store.chats()?;
    let of = |jid: &str| chats.iter().find(|chat| chat.jid == jid).map(|chat| chat.id).unwrap_or_default();
    store.change_chat(of(HIKERS), ChatChange::Pinned(true))?;
    store.change_chat(of(PEOPLE[6].0), ChatChange::MutedUntil(i64::MAX))?;
    store.set_draft(of(PEOPLE[5].0), "Just got home, calling you in")?;
    let work = store.add_folder("Work")?;
    for jid in [DESIGN, PEOPLE[3].0] {
        store.put_in_folder(work, of(jid), true)?;
    }
    let family = store.add_folder("Family")?;
    store.put_in_folder(family, of(PEOPLE[5].0), true)?;
    let large = folder.join("view.bmp");
    std::fs::write(&large, picture(960, 600, view))?;
    let page = store.page(of(HIKERS), None, 20)?;
    let shown = page.iter().find(|message| message.kind == Kind::Photo).ok_or("no photo")?;
    store.set_file(shown.id, &large.to_string_lossy())?;
    // Only so that it can be shown as downloaded.
    let note = page.iter().find(|message| message.kind == Kind::Voice).ok_or("no voice note")?;
    store.set_file(note.id, &folder.join("note.ogg").to_string_lossy())?;
    let everyone: Vec<String> = PEOPLE.iter().map(|(jid, _)| jid.to_string()).collect();
    store.set_members(HIKERS, &everyone, &[])?;
    store.set_admins(HIKERS, &[PEOPLE[2].0.into()], Default::default())?;
    store.set_about(HIKERS, "Every other Saturday, rain or shine.\nBring water, a jacket and something to share.", Default::default())?;

    let statuses = store.status_chat()?;
    let status = |who: usize, id: &str, ago: i64, text: &str, tint: u32| NewMessage {
        chat_id: statuses,
        sender: PEOPLE[who].0.into(),
        remote_id: id.into(),
        time: now - ago * 60,
        text: text.into(),
        media: Media { tint, ..Default::default() },
        ..Default::default()
    };
    store.insert_messages(&[
        status(0, "s1", 40, "First day of the holidays 🎉", 0xFF8A_4B2A),
        status(4, "s2", 95, "Office move is done!", 0xFF24_696A),
        NewMessage {
            kind: Kind::Voice,
            media: Media { seconds: 14, tint: 0xFF6E_4478, ..Default::default() },
            ..status(1, "s3", 20, "", 0)
        },
    ])?;
    if let Some(look) = std::env::args().nth(1) {
        store.set_setting("look", &look)?;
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

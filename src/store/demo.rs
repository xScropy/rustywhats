//! Made-up chats for trying the app without an account.

use super::{NewMessage, Result, Status, Store};

const NAMES: &[&str] = &[
    "سارة أحمد", "Omar Khalid", "فريق التصميم", "محمد العلي", "Lina (Work)", "العائلة", "Book Club",
    "نورة", "Yusuf", "مجموعة الجامعة", "Dr. Hana", "خالد 2",
];

const TEXTS: &[&str] = &[
    "صباح الخير، كيف حالك اليوم؟",
    "Good morning! All fine here.",
    "عندنا meeting مع فريق design الساعة 3:30 مساءً",
    "تمام، ارسل لي الـ PDF على email.",
    "https://example.com/report شوف هذا الرابط قبل الاجتماع",
    "The Arabic word for book is كتاب, right?",
    "اشتريت iPhone جديد (256 GB) بسعر 3,500 ريال 😂👍",
    "الموعد:\nMonday, 5 pm\nلا تتأخر!",
    "رقم المكتب +966 50 000 0000 اتصل قبل الخامسة",
    "مُحَمَّدٌ قال: \"see you later\" ثم خرج",
    "ok",
    "👍",
    "ان شاء الله",
    "راجعت الملف كامل وعندي ملاحظات بسيطة على الصفحة الثانية، خصوصا جزء الـ budget لأن الأرقام ما تطابق الجدول. ممكن نراجعها سوا بكرة؟",
    "Can you send me the address again? I lost the message.",
    "وصلت البيت الحمد لله",
];

/// Fills an empty store with `messages` spread unevenly over `chats` chats.
/// The same numbers always give the same data.
pub fn fill(store: &mut Store, chats: usize, messages: usize, now: i64) -> Result<()> {
    let mut ids = Vec::with_capacity(chats);
    for index in 0..chats {
        let name = NAMES[index % NAMES.len()];
        let round = index / NAMES.len();
        let name = if round == 0 { name.to_owned() } else { format!("{name} {}", round + 1) };
        let is_group = matches!(index % NAMES.len(), 2 | 5 | 6 | 9);
        ids.push(store.upsert_chat(&format!("demo-{index}"), &name, is_group)?);
    }
    let mut random = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |bound: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % bound as u64) as usize
    };
    let mut batch = Vec::with_capacity(5_000);
    for index in 0..messages {
        // Multiplying two picks favours the first chats, as in real use.
        let chat = next(chats) * next(chats) / chats;
        let outgoing = next(5) < 2;
        batch.push(NewMessage {
            chat_id: ids[chat],
            sender: if outgoing { "me".into() } else { format!("demo-{chat}") },
            remote_id: format!("demo-{index}"),
            time: now - (messages - index) as i64 * 97,
            outgoing,
            status: Status::Read,
            text: TEXTS[next(TEXTS.len())].into(),
            unread: !outgoing && messages - index < 40,
            ..Default::default()
        });
        if batch.len() == batch.capacity() {
            store.insert_messages(&batch)?;
            batch.clear();
        }
    }
    store.insert_messages(&batch)?;
    for id in ids.iter().take(2) {
        store.set_pinned(*id, true)?;
    }
    Ok(())
}

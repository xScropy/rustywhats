use rustywhats::text::direction::{
    Direction::{self, Ltr, Rtl},
    isolate, normalize_for_search, paragraph_direction, paragraphs,
};
use unicode_bidi::{BidiInfo, Level};

fn directions(text: &str) -> Vec<Direction> {
    paragraphs(text).into_iter().map(|p| p.direction).collect()
}

/// What the reader sees, left to right, for the direction we choose.
fn visual(text: &str) -> String {
    let level = match paragraph_direction(text) {
        Some(Rtl) => Level::rtl(),
        _ => Level::ltr(),
    };
    let info = BidiInfo::new(text, Some(level));
    let para = &info.paragraphs[0];
    info.reorder_line(para, para.range.clone()).into_owned()
}

#[test]
fn single_language() {
    assert_eq!(paragraph_direction("مرحبا كيف حالك"), Some(Rtl));
    assert_eq!(paragraph_direction("Hello there"), Some(Ltr));
}

#[test]
fn first_letter_decides_mixed_sentences() {
    assert_eq!(paragraph_direction("شفت الـ meeting اليوم؟"), Some(Rtl));
    assert_eq!(paragraph_direction("The word is مرحبا"), Some(Ltr));
}

#[test]
fn leading_neutral_content_is_skipped() {
    for text in [
        "https://example.com/a شوف الرابط",
        "(www.example.com) شوف الرابط",
        "me@example.com هذا بريدي",
        "@Sara تعالي",
        "123 ريال",
        "😂😂 والله",
        "\"مرحبا\" قالها",
    ] {
        assert_eq!(paragraph_direction(text), Some(Rtl), "{text}");
    }
}

#[test]
fn isolated_multiword_mention_is_skipped() {
    let text = format!("{} وصلت الرسالة", isolate("@Sara Ahmed"));
    assert_eq!(paragraph_direction(&text), Some(Rtl));
}

#[test]
fn skipped_content_counts_when_alone() {
    assert_eq!(paragraph_direction("https://example.com"), Some(Ltr));
    assert_eq!(paragraph_direction("@سارة"), Some(Rtl));
    assert_eq!(paragraph_direction(&isolate("سارة")), Some(Rtl));
    assert_eq!(paragraph_direction("123 😂"), None);
    assert_eq!(paragraph_direction(""), None);
}

#[test]
fn each_line_has_its_own_direction() {
    assert_eq!(directions("مرحبا\nHello\nتمام"), [Rtl, Ltr, Rtl]);
}

#[test]
fn lines_without_letters_follow_their_neighbours() {
    assert_eq!(directions("مرحبا\n123\n\nHello\n😂"), [Rtl, Rtl, Rtl, Ltr, Ltr]);
    assert_eq!(directions("123\nمرحبا"), [Rtl, Rtl]);
    assert_eq!(directions("123"), [Ltr]);
}

#[test]
fn ranges_exclude_line_breaks() {
    let text = "مرحبا\r\nHello\n";
    let parts: Vec<_> = paragraphs(text).into_iter().map(|p| &text[p.range]).collect();
    assert_eq!(parts, ["مرحبا", "Hello", ""]);
}

#[test]
fn english_word_stays_between_its_arabic_neighbours() {
    // Right to left the reader meets: first, meeting, last.
    let seen = visual("اول meeting اخر");
    let position = |needle: &str| seen.find(needle).unwrap();
    let reversed = |word: &str| word.chars().rev().collect::<String>();
    assert!(position(&reversed("اخر")) < position("meeting"));
    assert!(position("meeting") < position(&reversed("اول")));
}

#[test]
fn trailing_english_ends_an_arabic_line_on_the_left() {
    assert!(visual("ارسل الملف على email").starts_with("email"));
    assert!(visual("تمام ok.").starts_with(".ok"));
}

#[test]
fn isolate_neutralises_embedded_controls() {
    assert_eq!(isolate("a\u{202E}b\u{2069}"), "\u{2068}ab\u{2069}");
}

#[test]
fn search_folding() {
    assert_eq!(normalize_for_search("مُحَمَّد"), "محمد");
    assert_eq!(normalize_for_search("أحمد إلى آخر"), "احمد الي اخر");
    assert_eq!(normalize_for_search("جمـــيل"), "جميل");
    assert_eq!(normalize_for_search("مدرسة"), normalize_for_search("مدرسه"));
    assert_eq!(normalize_for_search("Meeting ٣٠"), "meeting 30");
}

#[test]
fn display_form_leaves_plain_text_alone() {
    use rustywhats::text::direction::for_display;
    for (text, direction) in [
        ("Call +966 50 123 4567 or https://a.co/", Ltr),
        ("مرحبا كيف حالك", Rtl),
        ("السعر 3,500 ريال الساعة 3:30", Rtl),
        ("عندي 10 20 30", Rtl),
    ] {
        assert_eq!(for_display(text, direction), text);
    }
}

#[test]
fn display_form_only_adds_invisible_marks() {
    use rustywhats::text::direction::for_display;
    let text = "رقمه +966 50 123 4567، والرابط https://a.co/x.";
    let visible: String = for_display(text, Rtl)
        .chars()
        .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202C}'))
        .map(|c| if c == '\u{A0}' { ' ' } else { c })
        .collect();
    assert_eq!(visible, text);
}

#[test]
fn unbalanced_isolates_do_not_leak() {
    use rustywhats::text::direction::for_display;
    assert_eq!(for_display("\u{2068}مرحبا", Rtl), "مرحبا");
    assert_eq!(for_display("مرحبا\u{2069}", Rtl), "مرحبا");
}

#[test]
fn excerpts_show_the_matching_word() {
    use rustywhats::text::direction::excerpt;
    let text = "شوف هذا الرابط\nقبل الإجتماع يوم الاحد";
    assert_eq!(excerpt(text, "الاجتماع"), "…قبل الإجتماع يوم الاحد");
    assert_eq!(excerpt(text, "شوف"), "شوف هذا الرابط قبل الإجتماع يوم الاحد");
    assert_eq!(excerpt("one two three (four) five", "FOUR"), "…three (four) five");
    assert_eq!(excerpt("one two", "missing"), "one two");
}

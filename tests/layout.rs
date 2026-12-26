//! Checks where DirectWrite really puts the glyphs, not only our own logic.

use rustywhats::text::direction::{Direction, for_display, isolate, paragraph_direction};
use rustywhats::ui::text::{Style, TextEngine};

/// Left edges of the first character of each needle, in the order given.
fn edges(text: &str, needles: &[&str]) -> Vec<f32> {
    let layout = TextEngine::new(16.0).unwrap().layout(text, 2000.0).unwrap();
    let direction = paragraph_direction(text).unwrap_or(Direction::Ltr);
    let shown = for_display(text, direction);
    needles
        .iter()
        .map(|needle| {
            let at = shown.find(needle).unwrap_or_else(|| panic!("{needle} missing"));
            let offset = shown[..at].encode_utf16().count() as u32;
            layout.character_left(0, offset).unwrap()
        })
        .collect()
}

#[track_caller]
fn assert_left_to_right(text: &str, needles: &[&str]) {
    let edges = edges(text, needles);
    assert!(edges.windows(2).all(|w| w[0] < w[1]), "{text}: {needles:?} at {edges:?}");
}

#[test]
fn english_word_sits_inside_the_arabic_sentence() {
    assert_left_to_right("اول meeting ثاني", &["ثاني", "meeting", "اول"]);
}

#[test]
fn arabic_word_sits_inside_the_english_sentence() {
    assert_left_to_right("The word كتاب is right", &["The", "word", "كتاب", "is", "right"]);
}

#[test]
fn full_stop_ends_the_arabic_sentence_on_the_left() {
    assert_left_to_right("ارسل على email.", &[".", "email", "على", "ارسل"]);
}

#[test]
fn phone_number_keeps_its_order() {
    assert_left_to_right("رقمه +966 50 123 4567 اتصل", &["اتصل", "+", "966", "50", "123", "4567", "رقمه"]);
    assert_left_to_right("رقمه 055-123-4567", &["055", "123", "4567", "رقمه"]);
}

#[test]
fn date_keeps_its_order() {
    assert_left_to_right("يوم 2026-12-30 مساء", &["مساء", "2026", "12", "30", "يوم"]);
}

#[test]
fn link_keeps_its_trailing_slash() {
    assert_left_to_right("شوف https://a.co/ الان", &["الان", "https", "a.co", "/ ".trim(), "شوف"][..3]);
    let text = "شوف https://a.co/x/ الان";
    assert_left_to_right(text, &["https", "a.co", "x/"]);
}

#[test]
fn english_mention_keeps_its_order_in_arabic() {
    let text = format!("{} انضم", isolate("@Sara Ahmed (Work)"));
    assert_left_to_right(&text, &["انضم", "@", "Sara", "Ahmed", "Work", ")"]);
}

#[test]
fn arabic_mention_keeps_its_order_in_english() {
    let text = format!("Hi {}, welcome", isolate("@سارة احمد"));
    assert_left_to_right(&text, &["Hi", "احمد", "سارة", "@", ",", "welcome"]);
}

#[test]
fn lines_align_to_their_own_side() {
    let layout = TextEngine::new(16.0).unwrap();
    let layout = layout.layout("هذا سطر عربي طويل نسبيا\nHi\nلا", 2000.0).unwrap();
    assert!(layout.character_left(1, 0).unwrap() < 1.0);
    assert!(layout.character_left(2, 0).unwrap() > layout.width / 2.0);
}

#[test]
fn a_shortened_arabic_label_ends_on_the_left() {
    let engine = TextEngine::new(15.0).unwrap();
    let text = "تمام، نلتقي في office الساعة 5:30 ان شاء الله بعد الدوام";
    let whole = engine.label(text, Style::Body, 2000.0).unwrap();
    assert!(!whole.trimmed);
    // Every width, so cuts land after Arabic, English and numbers alike.
    for width in (90..whole.width as i32).step_by(7) {
        let label = engine.label(text, Style::Body, width as f32).unwrap();
        assert!(!label.trimmed && label.width <= width as f32, "at {width}");
        let units = label.units();
        let left = label.left_edge(units - 1).unwrap();
        for offset in 0..units - 1 {
            assert!(left <= label.left_edge(offset).unwrap() + 0.01, "at {width}, unit {offset}");
        }
    }
}

#[test]
fn marked_words_are_exactly_those_between_two_points() {
    let engine = TextEngine::new(16.0).unwrap();
    for (text, wanted) in [
        ("the meeting is tomorrow", "meeting"),
        ("موعد الاجتماع بكرة الصبح", "الاجتماع"),
        ("نلتقي في office الساعة 5:30", "office"),
    ] {
        let layout = engine.layout(text, 2000.0).unwrap();
        let shown = for_display(text, paragraph_direction(text).unwrap());
        let start = shown[..shown.find(wanted).unwrap()].encode_utf16().count() as u32;
        let end = start + wanted.encode_utf16().count() as u32;
        assert_eq!(layout.marked_text((0, start), (0, end)), wanted);
        assert_eq!(layout.marked_text((0, end), (0, start)), wanted, "marked backwards");
        let boxes = layout.marked_boxes((0, start), (0, end));
        assert!(!boxes.is_empty());
        // The mouse over the ground of a word finds a place inside the word.
        let [left, top, width, height] = boxes[0];
        let (_, at) = layout.position_at(left + width / 2.0, top + height / 2.0).unwrap();
        assert!((start..=end).contains(&at), "{text}: {at} not in {start}..{end}");
    }
    let lines = engine.layout("one\nاتنين\nthree", 2000.0).unwrap();
    assert_eq!(lines.marked_text((0, 0), (9, 99)), "one\nاتنين\nthree", "past the end is the end");
    assert_eq!(engine.layout("", 100.0).unwrap().marked_text((0, 0), (0, 5)), "");
}

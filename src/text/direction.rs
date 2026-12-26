//! Paragraph direction for mixed Arabic/English messages.
//!
//! DirectWrite applies the Unicode bidirectional algorithm inside a paragraph,
//! but the caller must state the paragraph's base direction. Getting that wrong
//! is what throws English words to the wrong end of an Arabic sentence, so the
//! choice is made here, once, and tested.

use std::borrow::Cow;
use std::ops::Range;

use unicode_bidi::{BidiClass, bidi_class};

const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
}

/// One line-break-delimited paragraph; `range` is in bytes, without the break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub range: Range<usize>,
    pub direction: Direction,
}

/// Direction of the first strong letter, or `None` if there is none.
///
/// Leading links, email addresses and @mentions are skipped, because they are
/// Latin even in an Arabic sentence. If nothing else is strong, they do count.
pub fn paragraph_direction(text: &str) -> Option<Direction> {
    let mut depth = 0usize;
    let mut fallback = None;
    for token in text.split_whitespace() {
        // Isolates may span tokens, so depth is tracked across the loop.
        let found = first_strong(token, &mut depth);
        if is_direction_neutral_token(token) {
            fallback = fallback.or(found);
        } else if found.is_some() {
            return found;
        }
    }
    // A paragraph that is only an isolated name takes that name's direction.
    fallback.or_else(|| {
        let mut chars = text.chars();
        chars.find_map(strong_direction)
    })
}

/// Splits a message into paragraphs, each with its own direction.
///
/// A paragraph without letters (numbers, emoji) follows the one before it, or
/// the first directional one after it, so "123" under Arabic text stays right.
pub fn paragraphs(text: &str) -> Vec<Paragraph> {
    let mut found = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        let trimmed = line.strip_suffix('\r').unwrap_or(line);
        found.push((start..start + trimmed.len(), paragraph_direction(trimmed)));
        start = end + 1;
    }
    let mut current = found
        .iter()
        .find_map(|(_, direction)| *direction)
        .unwrap_or(Direction::Ltr);
    found
        .into_iter()
        .map(|(range, direction)| {
            current = direction.unwrap_or(current);
            Paragraph { range, direction: current }
        })
        .collect()
}

/// Wraps a name or quoted snippet so it cannot reorder the text around it.
///
/// Direction controls already inside are dropped; an unbalanced one would
/// otherwise escape the wrapper.
pub fn isolate(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 6);
    out.push(FSI);
    out.extend(text.chars().filter(|c| !is_bidi_control(*c)));
    out.push(PDI);
    out
}

/// The part of a message to show for a search match, on one line. Text long
/// enough to be cut off starts just before the first matching word.
pub fn excerpt(text: &str, query: &str) -> String {
    let line = text.replace(['\r', '\n'], " ");
    let wanted = normalize_for_search(query);
    let wanted: Vec<&str> = wanted.split_whitespace().collect();
    let words: Vec<&str> = line.split_whitespace().collect();
    let found = words.iter().position(|word| {
        let word = normalize_for_search(word);
        let word = word.trim_start_matches(|c: char| !c.is_alphanumeric());
        wanted.iter().any(|wanted| word.starts_with(wanted))
    });
    match found {
        Some(at) if at > 2 => format!("…{}", words[at - 1..].join(" ")),
        _ => words.join(" "),
    }
}

/// Folds text so searching ignores diacritics, tatweel and letter variants.
pub fn normalize_for_search(text: &str) -> String {
    text.chars()
        .filter(|c| !is_ignored_in_search(*c) && !is_bidi_control(*c))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            '\u{0660}'..='\u{0669}' => digit(c, 0x0660),
            '\u{06F0}'..='\u{06F9}' => digit(c, 0x06F0),
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn digit(c: char, zero: u32) -> char {
    char::from_digit(c as u32 - zero, 10).unwrap_or(c)
}

fn strong_direction(c: char) -> Option<Direction> {
    match bidi_class(c) {
        BidiClass::L => Some(Direction::Ltr),
        BidiClass::R | BidiClass::AL => Some(Direction::Rtl),
        _ => None,
    }
}

fn first_strong(token: &str, depth: &mut usize) -> Option<Direction> {
    let mut found = None;
    for c in token.chars() {
        match bidi_class(c) {
            BidiClass::FSI | BidiClass::LRI | BidiClass::RLI => *depth += 1,
            BidiClass::PDI => *depth = depth.saturating_sub(1),
            _ if *depth == 0 => found = found.or_else(|| strong_direction(c)),
            _ => {}
        }
    }
    found
}

fn is_direction_neutral_token(token: &str) -> bool {
    let token = token.trim_start_matches(|c: char| {
        is_bidi_control(c) || (c != '@' && c.is_ascii_punctuation())
    });
    token.starts_with('@')
        || token.contains("://")
        || token.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("www."))
        || is_email(token)
}

fn is_email(token: &str) -> bool {
    token.is_ascii()
        && token
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && host.contains('.'))
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn is_ignored_in_search(c: char) -> bool {
    matches!(c, '\u{0640}' | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}' | '\u{06E8}' | '\u{06EA}'..='\u{06ED}')
}

/// Rewrites one paragraph into the form DirectWrite displays correctly.
///
/// DirectWrite ignores Unicode isolates but honours the older embeddings, so
/// isolated spans become embeddings. Links, email addresses, phone numbers and
/// dates are embedded left-to-right; without that, Arabic context reverses
/// "+966 50 000" group by group. For drawing only: never store or copy this.
pub fn for_display(text: &str, paragraph: Direction) -> Cow<'_, str> {
    let has_rtl = text.chars().any(|c| strong_direction(c) == Some(Direction::Rtl));
    if !has_rtl && !text.contains(is_isolate_control) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while !rest.is_empty() {
        if let Some((inner, after)) = leading_isolate(rest) {
            let direction = first_strong_anywhere(inner).unwrap_or(paragraph);
            embed(&mut out, inner, direction, paragraph);
            rest = after;
            continue;
        }
        let at_word_start = out
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '@' && c != '+');
        let run = if at_word_start { ltr_run_length(rest) } else { 0 };
        if run > 0 {
            // No-break spaces keep a phone number whole at a line's end.
            let unbroken = rest[..run].replace(' ', "\u{A0}");
            embed(&mut out, &unbroken, Direction::Ltr, paragraph);
            rest = &rest[run..];
        } else {
            let mut chars = rest.chars();
            out.extend(chars.next().filter(|c| !is_isolate_control(*c)));
            rest = chars.as_str();
        }
    }
    Cow::Owned(out)
}

/// The mark on each side carries the paragraph's own direction, which stops
/// neighbouring punctuation and digits from attaching to the embedded run.
fn embed(out: &mut String, inner: &str, direction: Direction, paragraph: Direction) {
    let boundary = match paragraph {
        Direction::Ltr => '\u{200E}',
        Direction::Rtl => '\u{200F}',
    };
    out.push(boundary);
    out.push(match direction {
        Direction::Ltr => '\u{202A}',
        Direction::Rtl => '\u{202B}',
    });
    out.extend(inner.chars().filter(|c| !is_bidi_control(*c)));
    out.push('\u{202C}');
    out.push(boundary);
}

fn leading_isolate(text: &str) -> Option<(&str, &str)> {
    let first = text.chars().next().filter(|c| matches!(c, '\u{2066}'..='\u{2068}'))?;
    let inner = &text[first.len_utf8()..];
    let mut depth = 1;
    for (at, c) in inner.char_indices() {
        match c {
            '\u{2066}'..='\u{2068}' => depth += 1,
            PDI => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some((&inner[..at], &inner[at + c.len_utf8()..]));
        }
    }
    None
}

/// Bytes at the start of `text` that must read left to right, or 0.
fn ltr_run_length(text: &str) -> usize {
    let token = text.split(char::is_whitespace).next().unwrap_or_default();
    // Arabic glued to the end of a link is not part of it.
    let token = &token[..token
        .find(|c| strong_direction(c) == Some(Direction::Rtl) || is_bidi_control(c))
        .unwrap_or(token.len())];
    let token = token.trim_end_matches(['.', ',', '!', '?', ')', ']', '"', '\'', ':', ';']);
    let is_link = token.starts_with(|c: char| c.is_ascii_alphanumeric())
        && (token.contains("://")
            || token.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("www."))
            || is_email(token));
    if is_link { token.len() } else { number_run_length(text) }
}

/// Phone numbers and dates: seven or more digits in separated groups.
fn number_run_length(text: &str) -> usize {
    let (mut digits, mut end, mut separated) = (0, 0, false);
    for (at, c) in text.char_indices() {
        match c {
            '0'..='9' | '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' => {
                digits += 1;
                end = at + c.len_utf8();
            }
            '+' if at == 0 => separated = true,
            '(' if at == 0 => {}
            ' ' | '\u{A0}' | '-' | '.' | '/' | '(' | ')' if digits > 0 => {
                separated |= end == at;
            }
            _ => break,
        }
    }
    if digits >= 7 && separated { end } else { 0 }
}

fn first_strong_anywhere(text: &str) -> Option<Direction> {
    text.chars().find_map(strong_direction)
}

fn is_isolate_control(c: char) -> bool {
    matches!(c, '\u{2066}'..='\u{2069}')
}

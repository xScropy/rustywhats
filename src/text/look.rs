//! WhatsApp's way to write *bold*, _slanted_, ~struck~ and `plain` letters.

use std::borrow::Cow;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Bold,
    Slanted,
    Struck,
    /// All letters of one width.
    Plain,
}

fn look_of(sign: char) -> Option<Look> {
    match sign {
        '*' => Some(Look::Bold),
        '_' => Some(Look::Slanted),
        '~' => Some(Look::Struck),
        '`' => Some(Look::Plain),
        _ => None,
    }
}

/// Marks that only steer direction do not count as letters.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Takes the signs out of one paragraph, and says what looks how in the rest,
/// in bytes. "2*3*4" and "snake_case_name" stay as they are.
pub fn read(text: &str) -> (Cow<'_, str>, Vec<(Range<usize>, Look)>) {
    if !text.contains(['*', '_', '~', '`']) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let letters: Vec<(usize, char)> = text.char_indices().collect();
    // The nearest thing that is neither a sign nor a mark.
    let before = |at: usize| letters[..at].iter().rev().map(|(_, c)| *c).find(|c| !is_mark(*c) && look_of(*c).is_none());
    let after = |at: usize| letters[at..].iter().map(|(_, c)| *c).find(|c| !is_mark(*c) && look_of(*c).is_none());
    let beside = |at: Option<&(usize, char)>| at.is_some_and(|(_, c)| !c.is_whitespace());
    let mut taken = vec![false; letters.len()];
    let mut found = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let sign = letters[at].1;
        let Some(look) = look_of(sign).filter(|_| !taken[at]) else {
            at += 1;
            continue;
        };
        // Three together are the long form of one.
        let is_run = |at: usize, count: usize| (0..count).all(|step| letters.get(at + step).is_some_and(|(_, c)| *c == sign));
        let size = if look == Look::Plain && is_run(at, 3) { 3 } else { 1 };
        let opens = before(at).is_none_or(|c| !c.is_alphanumeric())
            && beside(letters.get(at + size))
            && letters.get(at + size).is_some_and(|(_, c)| *c != sign);
        let end = (at + size + 1..letters.len()).find(|end| {
            is_run(*end, size) && beside(letters.get(end - 1)) && after(end + size).is_none_or(|c| {
                // A sign inside a word does not end anything.
                let next = letters.get(end + size).map(|(_, c)| *c);
                !c.is_alphanumeric() || next.is_some_and(|next| !is_mark(next) && !next.is_alphanumeric())
            })
        });
        match end.filter(|_| opens) {
            Some(end) => {
                taken[at..at + size].fill(true);
                taken[end..end + size].fill(true);
                found.push((at..end, look));
                // Nothing inside plain letters means anything else.
                at = if look == Look::Plain { end + size } else { at + size };
            }
            None => at += size,
        }
    }
    if found.is_empty() {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut places = Vec::with_capacity(letters.len() + 1);
    for ((_, letter), taken) in letters.iter().zip(&taken) {
        places.push(out.len());
        if !taken {
            out.push(*letter);
        }
    }
    places.push(out.len());
    let found = found.into_iter().map(|(range, look)| (places[range.start]..places[range.end], look)).collect();
    (Cow::Owned(out), found)
}

/// The words alone, for lists and notices.
pub fn words(text: &str) -> Cow<'_, str> {
    read(text).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> (String, Vec<(String, Look)>) {
        let (out, looks) = read(text);
        let looks = looks.into_iter().map(|(range, look)| (out[range].to_owned(), look)).collect();
        (out.into_owned(), looks)
    }

    #[test]
    fn signs_become_looks() {
        use Look::*;
        assert_eq!(seen("*مهم* جدا"), ("مهم جدا".into(), vec![("مهم".into(), Bold)]));
        assert_eq!(seen("say _this_, not ~that~"), ("say this, not that".into(), vec![("this".into(), Slanted), ("that".into(), Struck)]));
        assert_eq!(seen("*_both_*"), ("both".into(), vec![("both".into(), Bold), ("both".into(), Slanted)]));
        assert_eq!(seen("run `a*b*c` now"), ("run a*b*c now".into(), vec![("a*b*c".into(), Plain)]));
        assert_eq!(seen("```x_y```"), ("x_y".into(), vec![("x_y".into(), Plain)]));
        assert_eq!(seen("\u{202A}*Ok*\u{202C} تمام"), ("\u{202A}Ok\u{202C} تمام".into(), vec![("Ok".into(), Bold)]));
    }

    #[test]
    fn other_signs_stay() {
        for text in ["2*3*4", "snake_case_name", "a * b * c", "*", "**", "* no*", "*no *", "~", "https://a.b/x_y_z", "```", "*open"] {
            assert_eq!(seen(text), (text.to_owned(), vec![]), "{text}");
        }
    }
}

//! Better spellings for a word, from Windows' own dictionaries.

use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::core::{HSTRING, PWSTR};

/// As many as a menu can hold with ease.
const MOST: usize = 5;

/// The languages to try for a word, by its letters.
fn languages(word: &str) -> &'static [&'static str] {
    let is_arabic = word.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    if is_arabic { &["ar-EG", "ar-SA", "ar"] } else { &["en-US", "en-GB", "en"] }
}

fn checker(word: &str) -> Option<ISpellChecker> {
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        languages(word).iter().map(|language| HSTRING::from(*language)).find_map(|language| {
            factory.IsSupported(&language).is_ok_and(|yes| yes.as_bool()).then(|| factory.CreateSpellChecker(&language).ok())?
        })
    }
}

/// Whether a word is worth checking: written in Latin letters, and no name
/// for something. The dictionary for Arabic knows the written language only,
/// and would find fault with nearly everything people say to each other.
fn is_checked(word: &str) -> bool {
    word.len() > 1 && word.chars().all(|c| c.is_ascii_alphabetic() || c == '\'') && word.chars().skip(1).any(|c| c.is_ascii_lowercase())
}

/// Where words of a text look wrong, in UTF-16 units. The one still being
/// written is left alone. Belongs on a thread of its own.
pub fn wrong(text: &str) -> Vec<(i32, i32)> {
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    // A link, an address or a name after "@" is one piece without spaces.
    for piece in text.split_inclusive(char::is_whitespace) {
        let (start, is_whole) = (at, piece.ends_with(char::is_whitespace));
        at += piece.len();
        let word = piece.trim_end();
        let bare = word.trim_matches(|c: char| ".,;:!?()\"*_~".contains(c));
        if is_whole && is_checked(bare) {
            words.push((start + word.find(bare).unwrap_or(0), bare));
        }
    }
    let Some(checker) = words.first().and_then(|(_, word)| checker(word)) else { return Vec::new() };
    let units = |text: &str| text.encode_utf16().count() as i32;
    words.retain(|(_, word)| is_wrong(&checker, word));
    words.into_iter().map(|(at, word)| (units(&text[..at]), units(&text[..at]) + units(word))).collect()
}

fn is_wrong(checker: &ISpellChecker, word: &str) -> bool {
    unsafe {
        checker.Check(&HSTRING::from(word)).is_ok_and(|errors| {
            let mut error = None;
            errors.Next(&mut error).is_ok() && error.is_some()
        })
    }
}

/// Nothing when the word is right, or no dictionary knows its language.
pub fn better(word: &str) -> Vec<String> {
    let Some(checker) = checker(word) else { return Vec::new() };
    let mut found = Vec::new();
    unsafe {
        let text = HSTRING::from(word);
        let Some(offers) = is_wrong(&checker, word).then(|| checker.Suggest(&text).ok()).flatten() else { return found };
        let mut one = [PWSTR::null()];
        while found.len() < MOST && offers.Next(&mut one, None).is_ok() && !one[0].is_null() {
            if let Ok(text) = one[0].to_string() {
                found.push(text);
            }
            CoTaskMemFree(Some(one[0].0.cast()));
            one[0] = PWSTR::null();
        }
    }
    found.retain(|other| other != word);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_word_gets_better_ones_and_a_right_one_none() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        if checker("hello").is_none() {
            // This Windows has no English dictionary.
            return;
        }
        assert!(better("hello").is_empty());
        assert_eq!(wrong("مرحبا recieve, teh @teh https://teh.example OK abc12 recie"), [(6, 13), (15, 18)]);
        assert!(better("recieve").iter().any(|word| word == "receive"));
    }
}

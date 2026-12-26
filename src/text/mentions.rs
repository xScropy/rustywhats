//! Naming people with "@". On the wire a mention is "@" and the person's
//! number; on screen it is "@" and their name.

/// Someone named in a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    /// The number as it stands in the text, without the "@".
    pub number: String,
    pub jid: String,
    pub name: String,
    pub is_me: bool,
}

/// Marks around a shown name. They also keep an English name in order inside
/// an Arabic sentence, see `direction::for_display`.
const OPEN: char = '\u{2068}';
const CLOSE: char = '\u{2069}';
const LEFT: char = '\u{200E}';

/// Stands for every member of a group while a message is written.
pub const EVERYONE: &str = "all@rustywhats";

pub fn user_part(jid: &str) -> &str {
    jid.split(['@', ':']).next().unwrap_or_default()
}

/// Puts names in place of numbers, each between direction marks.
pub fn with_names(text: &str, mentions: &[Mention]) -> String {
    replace(text, mentions.iter().map(|mention| (mention.number.as_str(), format!("{OPEN}@{}{CLOSE}", mention.name))))
}

/// The same for places without marks: previews and copied text.
pub fn plain(text: &str, mentions: &[Mention]) -> String {
    replace(text, mentions.iter().map(|mention| (mention.number.as_str(), format!("@{}", mention.name))))
}

/// Replaces "@number" where the number ends there, not inside a longer one.
fn replace<'a>(text: &str, pairs: impl Iterator<Item = (&'a str, String)>) -> String {
    let pairs: Vec<_> = pairs.filter(|(number, _)| !number.is_empty()).collect();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let number = &after[..after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len())];
        match pairs.iter().find(|(known, _)| *known == number) {
            Some((_, name)) => out.push_str(name),
            None => out.push_str(&rest[at..at + 1 + number.len()]),
        }
        rest = &after[number.len()..];
    }
    out.push_str(rest);
    out
}

/// Numbers that follow an "@" in a text, long enough to be a person.
pub fn numbers(text: &str) -> Vec<&str> {
    text.split('@')
        .skip(1)
        .map(|after| &after[..after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len())])
        .filter(|number| number.len() >= 6)
        .collect()
}

/// Turns names picked while writing back into numbers. Returns the text to
/// send and the addresses mentioned. A name edited afterwards stays text.
pub fn to_send(text: &str, picked: &[(String, String)]) -> (String, Vec<String>) {
    // Longer names first: "@Sara Ahmed" before "@Sara".
    let mut picked: Vec<_> = picked.iter().filter(|(name, _)| !name.is_empty()).collect();
    picked.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    let mut out = String::with_capacity(text.len());
    let mut mentioned: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        // The mark was only for the box.
        out.push_str(rest[..at].strip_suffix(LEFT).unwrap_or(&rest[..at]));
        out.push('@');
        rest = &rest[at + 1..];
        let found = picked.iter().find(|(name, _)| {
            let next = rest.strip_prefix(name.as_str()).map(|after| after.chars().next());
            next.is_some_and(|next| next.is_none_or(|c| !c.is_alphanumeric()))
        });
        if let Some((name, jid)) = found {
            out.push_str(user_part(jid));
            rest = &rest[name.len()..];
            if !mentioned.contains(jid) {
                mentioned.push(jid.clone());
            }
        }
    }
    out.push_str(rest);
    (out, mentioned)
}

/// A picked name as put in the message box. The invisible mark keeps the "@"
/// on the left of an English name inside Arabic writing.
pub fn in_box(name: &str) -> String {
    let is_latin = name.chars().find(|c| c.is_alphabetic()).is_none_or(|c| c.is_ascii());
    if is_latin { format!("{LEFT}@{name} ") } else { format!("@{name} ") }
}

/// What is being typed after an "@" just before the caret: where the "@" is,
/// in bytes, and the letters after it.
pub fn being_typed(before_caret: &str) -> Option<(usize, &str)> {
    let at = before_caret.rfind('@')?;
    // "me@example" is an address, not a mention.
    let starts_word = before_caret[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
    let typed = &before_caret[at + 1..];
    let fits = typed.chars().count() <= 24 && !typed.contains('\n') && typed.matches(' ').count() <= 2;
    (starts_word && fits && !typed.starts_with(' ')).then_some((at, typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sara() -> Mention {
        Mention { number: "966500000001".into(), jid: "966500000001@s.whatsapp.net".into(), name: "سارة أحمد".into(), is_me: false }
    }

    #[test]
    fn numbers_become_names_only_when_whole() {
        let text = "يا @966500000001 شوف @9665000000019 و me@966500000001x";
        assert_eq!(plain(text, &[sara()]), "يا @سارة أحمد شوف @9665000000019 و me@سارة أحمدx");
        assert_eq!(with_names("@966500000001", &[sara()]), "\u{2068}@سارة أحمد\u{2069}");
        assert_eq!(numbers("@123 @966500000001, @"), ["966500000001"]);
    }

    #[test]
    fn picked_names_are_sent_as_numbers() {
        let picked = [
            ("Sara".to_owned(), "1@s.whatsapp.net".to_owned()),
            ("Sara Ahmed".to_owned(), "2@lid".to_owned()),
            ("نورة".to_owned(), "3@s.whatsapp.net".to_owned()),
        ];
        let (text, jids) = to_send("@Sara Ahmed و @Sara، و@نورة @Sarah @Sara", &picked);
        assert_eq!(text, "@2 و @1، و@3 @Sarah @1");
        assert_eq!(jids, ["2@lid", "1@s.whatsapp.net", "3@s.whatsapp.net"]);
        let boxed = format!("يا {}تمام", in_box("Sara"));
        assert_eq!(to_send(&boxed, &picked).0, "يا @1 تمام", "no mark is sent");
        assert!(!in_box("نورة").contains('\u{200E}'));
        assert_eq!(to_send("me@Saraland", &picked), ("me@Saraland".into(), Vec::new()));
    }

    #[test]
    fn typing_after_an_at_sign_is_noticed() {
        assert_eq!(being_typed("يا @سا"), Some((5, "سا")));
        assert_eq!(being_typed("@"), Some((0, "")));
        assert_eq!(being_typed("@Omar Kh"), Some((0, "Omar Kh")));
        for text in ["", "hello", "me@example", "@ then", "@a\nb", "@one two three four"] {
            assert_eq!(being_typed(text), None, "{text}");
        }
    }
}

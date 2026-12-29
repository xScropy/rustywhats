//! Finds links and email addresses in messages.

use std::ops::Range;

/// Endings accepted without "https://" in front. Short on purpose: "ok.then"
/// must not become a link.
const ENDINGS: [&str; 22] = [
    "com", "net", "org", "edu", "gov", "io", "dev", "app", "me", "co", "info", "ai", "tv", "eg", "sa", "ae",
    "uk", "de", "fr", "ly", "gl", "be",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Bytes of the text that show the link.
    pub range: Range<usize>,
    /// What to open: always http, https or mailto.
    pub address: String,
}

pub fn find(text: &str) -> Vec<Link> {
    let mut links = Vec::new();
    let mut start = 0;
    // Direction marks surround links in displayed text and never belong to one.
    for word in text.split(|c: char| c.is_whitespace() || is_mark(c)) {
        let next = start + word.len();
        if let Some(link) = link_in(word, start) {
            links.push(link);
        }
        start = next + text[next..].chars().next().map_or(0, char::len_utf8);
    }
    links
}

/// The first web address, which is the one a preview is made for.
pub fn first_web(text: &str) -> Option<Link> {
    find(text).into_iter().find(|link| !link.address.starts_with("mailto:"))
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn link_in(word: &str, offset: usize) -> Option<Link> {
    let lower = word.to_ascii_lowercase();
    let scheme = ["https://", "http://", "www."].iter().filter_map(|start| lower.find(start)).min();
    let from = scheme.unwrap_or_else(|| word.len() - word.trim_start_matches(|c: char| !c.is_alphanumeric()).len());
    let rest = &word[from..];
    // Arabic written straight after a link is a word of its own.
    let rest = &rest[..rest.find(is_arabic).unwrap_or(rest.len())];
    let shown = trim_end(rest);
    if shown.is_empty() || !shown.is_ascii() && scheme.is_none() {
        return None;
    }
    let lower = shown.to_ascii_lowercase();
    let address = if let Some(host) = lower.strip_prefix("https://").or(lower.strip_prefix("http://")) {
        if !host.starts_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        shown.to_owned()
    } else if is_email(&lower) {
        format!("mailto:{shown}")
    } else if (lower.starts_with("www.") && lower.len() > 6) || has_known_ending(&lower) {
        format!("https://{shown}")
    } else {
        return None;
    };
    let start = offset + from;
    Some(Link { range: start..start + shown.len(), address })
}

fn is_arabic(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FEFF}')
}

/// Drops punctuation that ends the sentence, but keeps a bracket that the
/// link itself opened.
fn trim_end(mut text: &str) -> &str {
    loop {
        let Some(last) = text.chars().next_back() else { return text };
        let count = |c: char| text.matches(c).count();
        let drop = match last {
            '.' | ',' | '!' | '?' | ':' | ';' | '"' | '\'' | '»' | '*' | '_' | '~' | '…' => true,
            ')' => count(')') > count('('),
            ']' => count(']') > count('['),
            _ => false,
        };
        if !drop {
            return text;
        }
        text = &text[..text.len() - last.len_utf8()];
    }
}

fn is_email(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
            && is_host(host)
    })
}

fn is_host(host: &str) -> bool {
    host.contains('.')
        && host.split('.').all(|part| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

fn has_known_ending(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let ending = host.rsplit('.').next().unwrap_or_default();
    is_host(host) && ENDINGS.contains(&ending) && host.chars().any(|c| c.is_ascii_alphabetic())
}

/// The code in a link that invites to a group.
pub fn invite_code(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("chat.whatsapp.com/")?;
    let rest = rest.strip_prefix("invite/").unwrap_or(rest);
    let code: String = rest.chars().take_while(char::is_ascii_alphanumeric).collect();
    (code.len() >= 10).then_some(code)
}

/// The address of a call that can be joined, and whether it has video.
pub fn call_link(text: &str) -> Option<(String, bool)> {
    let (_, rest) = text.split_once("call.whatsapp.com/")?;
    let (kind, rest) = rest.split_once('/')?;
    let video = match kind.to_ascii_lowercase().as_str() {
        "video" => true,
        "voice" | "audio" => false,
        _ => return None,
    };
    let token: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    let kind = if video { "video" } else { "voice" };
    (token.len() >= 8).then(|| (format!("https://call.whatsapp.com/{kind}/{token}"), video))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_call_link_is_told_from_others() {
        let link = "https://call.whatsapp.com/video/AbCd1234efGH?x=1";
        assert_eq!(call_link(link), Some(("https://call.whatsapp.com/video/AbCd1234efGH".into(), true)));
        assert_eq!(call_link("call.whatsapp.com/voice/AbCd1234").map(|(_, video)| video), Some(false));
        assert_eq!((call_link("https://call.whatsapp.com/other/AbCd1234"), call_link("https://call.whatsapp.com/video/")), (None, None));
    }

    use super::*;

    fn found(text: &str) -> Vec<(&str, String)> {
        find(text).into_iter().map(|link| (&text[link.range], link.address)).collect()
    }

    #[test]
    fn links_are_found_inside_arabic() {
        for (text, shown, address) in [
            ("شوف https://a.co/x?q=1 الان", "https://a.co/x?q=1", "https://a.co/x?q=1"),
            ("شوف (www.example.com).", "www.example.com", "https://www.example.com"),
            ("الموقع example.com/a، جربه", "example.com/a", "https://example.com/a"),
            ("ابعت على me@example.com.", "me@example.com", "mailto:me@example.com"),
            ("https://a.co/صفحة", "https://a.co/", "https://a.co/"),
            ("HTTPS://A.CO", "HTTPS://A.CO", "HTTPS://A.CO"),
            ("https://en.wiki.org/Rust_(tool)", "https://en.wiki.org/Rust_(tool)", "https://en.wiki.org/Rust_(tool)"),
        ] {
            assert_eq!(found(text), [(shown, address.to_owned())], "{text}");
        }
    }

    #[test]
    fn ordinary_words_are_not_links() {
        for text in ["ok.then", "3.5", "main.rs", "تمام.شكرا", "a@b", "https://", "www.", "1.2.3.4", "..."] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn only_web_and_mail_addresses_can_come_out() {
        for text in ["file:///c:/x.exe", "javascript:alert(1)", "ms-settings:privacy", "\\\\server\\share.com"] {
            for (_, address) in found(text) {
                assert!(["http", "mailto:"].iter().any(|start| address.starts_with(start)), "{text}");
            }
        }
    }

    #[test]
    fn several_links_keep_their_places() {
        let text = "\u{200F}\u{202A}https://a.co\u{202C}\u{200F} و https://b.co";
        assert_eq!(found(text).len(), 2);
        assert_eq!(first_web("me@a.com ثم b.com").unwrap().address, "https://b.com");
    }
}

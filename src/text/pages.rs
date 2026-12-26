//! Reads what a web page says about itself, for the card under a link.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub title: String,
    pub detail: String,
    /// Address of a picture, as written in the page.
    pub picture: Option<String>,
}

pub fn about(page: &str) -> Option<About> {
    let mut found = About::default();
    let (mut plain_title, mut plain_detail) = (String::new(), String::new());
    let mut rest = page;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let lower = rest.get(..6).map(str::to_ascii_lowercase).unwrap_or_default();
        if lower.starts_with("title") && plain_title.is_empty() {
            let inside = rest.split_once('>').map_or("", |(_, after)| after);
            plain_title = tidy(inside.split('<').next().unwrap_or_default(), 200);
        } else if lower.starts_with("meta") {
            let tag = &rest[..end_of_tag(rest)];
            let name = attribute(tag, "property").or_else(|| attribute(tag, "name")).unwrap_or_default();
            let Some(content) = attribute(tag, "content").filter(|content| !content.trim().is_empty()) else { continue };
            match name.to_ascii_lowercase().as_str() {
                "og:title" if found.title.is_empty() => found.title = tidy(&content, 200),
                "og:description" if found.detail.is_empty() => found.detail = tidy(&content, 300),
                "og:image" | "og:image:secure_url" if found.picture.is_none() => {
                    found.picture = Some(tidy(&content, 2_000));
                }
                "twitter:title" if plain_title.is_empty() => plain_title = tidy(&content, 200),
                "description" => plain_detail = tidy(&content, 300),
                _ => {}
            }
        } else if lower.starts_with("body") {
            break;
        }
    }
    if found.title.is_empty() {
        found.title = plain_title;
    }
    if found.detail.is_empty() {
        found.detail = plain_detail;
    }
    (!found.title.is_empty()).then_some(found)
}

/// A ">" inside quotes does not end a tag.
fn end_of_tag(tag: &str) -> usize {
    let mut quote = None;
    for (at, c) in tag.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            (None, '>') => return at,
            _ => {}
        }
    }
    tag.len()
}

fn attribute(tag: &str, wanted: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find('=') {
        let name = rest[..at].trim_end().rsplit(|c: char| c.is_whitespace() || c == '"' || c == '\'').next()?;
        let value = rest[at + 1..].trim_start();
        let (value, after) = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split_once(quote)?,
            _ => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(value.to_owned());
        }
        rest = after;
    }
    None
}

/// One line, entities read, cut to a sensible length.
fn tidy(text: &str, longest: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest[1..].split_once(';').filter(|(name, _)| name.len() <= 8);
        match entity.and_then(|(name, after)| Some((entity_char(name)?, after))) {
            Some((c, after)) => {
                out.push(c);
                rest = after;
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    let words: Vec<&str> = out.split_whitespace().collect();
    let line: String = words.join(" ").chars().filter(|c| !c.is_control()).collect();
    if line.chars().count() <= longest {
        return line;
    }
    line.chars().take(longest - 1).chain(['…']).collect()
}

fn entity_char(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "rsquo" => '’',
        "lsquo" => '‘',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

/// The site's name, as shown on a card.
pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

/// Turns a picture's address in a page into a full one.
pub fn full_address(page: &str, found: &str) -> Option<String> {
    if found.starts_with("https://") {
        return Some(found.to_owned());
    }
    if let Some(rest) = found.strip_prefix("//") {
        return Some(format!("https://{rest}"));
    }
    if found.contains("://") || found.starts_with("data:") {
        return None;
    }
    let start = page.find("://")? + 3;
    let site = &page[..start + page[start..].find(['/', '?', '#']).unwrap_or(page.len() - start)];
    Some(format!("{site}/{}", found.trim_start_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_described_by_its_own_words() {
        let page = r#"<html><head><title>Plain</title>
            <meta property="og:title" content="تقرير &quot;المدينة&quot; &amp; more > less">
            <META name='description' content='second'>
            <meta content="  first
               line " property="og:description"/>
            <meta property="og:image" content="/a.jpg"></head><body><title>no</title>"#;
        let found = about(page).unwrap();
        assert_eq!(found.title, "تقرير \"المدينة\" & more > less");
        assert_eq!((found.detail.as_str(), found.picture.as_deref()), ("first line", Some("/a.jpg")));
        let plain = about("<title>A &#1575; &#x628; &unknown;</title><meta name=description content=short>").unwrap();
        assert_eq!((plain.title.as_str(), plain.detail.as_str()), ("A ا ب &unknown;", "short"));
    }

    #[test]
    fn broken_pages_do_no_harm() {
        for page in ["", "<", "<meta", "<meta content=\"x", "<title>", "<meta content= property=og:title>", "ا<ب>"] {
            assert_eq!(about(page), None, "{page}");
        }
        let long = format!("<title>{}</title>", "ط".repeat(5_000));
        assert_eq!(about(&long).unwrap().title.chars().count(), 200);
    }

    #[test]
    fn addresses_are_completed_safely() {
        let page = "https://www.a.com/news/x?y=1";
        assert_eq!(host(page), "a.com");
        assert_eq!(host("https://paypal.com@evil.com/x"), "evil.com", "what comes before @ is not the site");
        for (found, full) in [
            ("/i.png", Some("https://www.a.com/i.png")),
            ("i.png", Some("https://www.a.com/i.png")),
            ("//cdn.a.com/i.png", Some("https://cdn.a.com/i.png")),
            ("https://b.com/i.png", Some("https://b.com/i.png")),
            ("http://b.com/i.png", None),
            ("file:///c:/x.png", None),
            ("data:image/png;base64,AA", None),
        ] {
            assert_eq!(full_address(page, found).as_deref(), full, "{found}");
        }
    }
}

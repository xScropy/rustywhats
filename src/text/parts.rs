//! Contacts, places and polls, kept as lines of text beside a message.

/// One person of a shared contact.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub number: String,
    /// Their WhatsApp address, if the card has one.
    pub jid: String,
}

fn line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect::<String>().trim().to_owned()
}

/// Reads the name and first number of a vCard.
pub fn vcard(name: &str, card: &str) -> Card {
    let mut found = Card { name: line(name), ..Default::default() };
    for row in card.lines() {
        let Some((key, value)) = row.split_once(':') else { continue };
        let upper = key.to_ascii_uppercase();
        if upper == "FN" && found.name.is_empty() {
            found.name = line(value);
        }
        if upper.contains("TEL") && found.number.is_empty() {
            found.number = line(value);
            let id = key.split(';').find_map(|part| part.strip_prefix("waid="));
            let id = id.filter(|id| (6..=20).contains(&id.len()) && id.bytes().all(|digit| digit.is_ascii_digit()));
            found.jid = id.map(|id| format!("{id}@s.whatsapp.net")).unwrap_or_default();
        }
    }
    found
}

pub fn cards_text(cards: &[Card]) -> String {
    let row = |card: &Card| format!("{}\t{}\t{}", card.name, card.number, card.jid);
    cards.iter().map(row).collect::<Vec<_>>().join("\n")
}

pub fn cards(text: &str) -> Vec<Card> {
    text.lines()
        .filter_map(|row| {
            let mut parts = row.split('\t').map(str::to_owned);
            Some(Card { name: parts.next()?, number: parts.next()?, jid: parts.next()? })
        })
        .collect()
}

pub fn place_text(latitude: f64, longitude: f64) -> String {
    format!("{latitude:.6},{longitude:.6}")
}

/// A contact as phones exchange them.
pub fn to_vcard(card: &Card) -> String {
    let safe = |text: &str| line(text).replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,");
    let digits: String = card.jid.split('@').next().unwrap_or_default().chars().filter(char::is_ascii_digit).collect();
    let name = safe(&card.name);
    format!("BEGIN:VCARD\nVERSION:3.0\nN:;{name};;;\nFN:{name}\nTEL;type=CELL;type=VOICE;waid={digits}:{}\nEND:VCARD", line(&card.number))
}

/// The place a map link or two numbers mean.
pub fn read_place(text: &str) -> Option<(f64, f64)> {
    let number = |text: &str| -> Option<(f64, usize)> {
        let end = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(text.len());
        Some((text[..end].parse().ok()?, end))
    };
    let pair = |text: &str| {
        let text = text.trim_start();
        let (latitude, end) = number(text)?;
        let rest = text[end..].trim_start().strip_prefix(',').or_else(|| text[end..].strip_prefix("%2C"))?;
        let (longitude, _) = number(rest.trim_start_matches([' ', '+']))?;
        let known = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
        known.then_some((latitude, longitude))
    };
    // The pin itself, where a link has both it and the middle of the map.
    if let Some((_, rest)) = text.split_once("!3d")
        && let Some((latitude, end)) = number(rest)
        && let Some((longitude, _)) = rest[end..].strip_prefix("!4d").and_then(number)
    {
        return Some((latitude, longitude)).filter(|(a, b)| a.abs() <= 90.0 && b.abs() <= 180.0);
    }
    ["q=", "query=", "ll=", "@", "geo:"]
        .into_iter()
        .find_map(|mark| text.match_indices(mark).find_map(|(at, _)| pair(&text[at + mark.len()..])))
        .or_else(|| pair(text))
}

/// The web address of a place, only ever made from two numbers.
pub fn map_address(text: &str) -> Option<String> {
    let (latitude, longitude) = text.lines().next()?.split_once(',')?;
    let (latitude, longitude): (f64, f64) = (latitude.parse().ok()?, longitude.parse().ok()?);
    let known = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
    known.then(|| format!("https://www.google.com/maps?q={latitude:.6},{longitude:.6}"))
}

/// How many options one may choose, then the options. 0 means any number.
pub fn poll_text(most: u32, options: &[String]) -> String {
    let mut text = most.to_string();
    for option in options {
        text.push('\n');
        text += &line(option);
    }
    text
}

pub fn poll(text: &str) -> Option<(u32, Vec<String>)> {
    let mut lines = text.lines();
    let most = lines.next()?.split(' ').next()?.parse().ok()?;
    let options: Vec<String> = lines.map(str::to_owned).collect();
    (!options.is_empty()).then_some((most, options))
}

/// A poll with one right answer, by its place.
pub fn quiz_text(right: usize, options: &[String]) -> String {
    let rest = poll_text(1, options);
    format!("1 {right}{}", &rest[1..])
}

/// The place of the right answer, if there is one.
pub fn quiz(text: &str) -> Option<usize> {
    text.lines().next()?.split_once(' ')?.1.parse().ok()
}

/// When an event starts and ends, 0 if that is not said, and whether it was
/// called off.
pub fn event_text(start: i64, end: i64, off: bool) -> String {
    format!("{start}\n{end}\n{}", u8::from(off))
}

pub fn event(text: &str) -> Option<(i64, i64, bool)> {
    let mut lines = text.lines();
    Some((lines.next()?.parse().ok()?, lines.next()?.parse().ok()?, lines.next()? == "1"))
}

/// What an event says, as one text.
pub fn event_words(name: &str, place: &str, about: &str) -> String {
    let mut text = line(name);
    if !place.is_empty() {
        text += &format!("\n📍 {}", line(place));
    }
    if !about.is_empty() {
        text += &format!("\n{about}");
    }
    text
}

/// The answers to an event, kept like those of a poll.
pub fn event_answers() -> String {
    "1\nGoing\nMaybe\nNot going".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_card_gives_name_number_and_address() {
        let text = "BEGIN:VCARD\nVERSION:3.0\nFN:سارة أحمد\nitem1.TEL;waid=201000000001:+20 100 000 0001\nEND:VCARD";
        let card = vcard("", text);
        assert_eq!((card.name.as_str(), card.number.as_str()), ("سارة أحمد", "+20 100 000 0001"));
        assert_eq!(card.jid, "201000000001@s.whatsapp.net");
        assert_eq!(cards(&cards_text(&[card.clone(), card.clone()])), [card.clone(), card]);
        assert_eq!(vcard("A\tB\n", "TEL;waid=12x@g.us:1").jid, "", "only a number makes an address");
        assert_eq!(cards(&cards_text(&[vcard("A\tB", "")]))[0].name, "A B");
    }

    #[test]
    fn a_place_makes_only_a_map_address() {
        let address = map_address(&place_text(30.0444, 31.2357)).unwrap();
        assert_eq!(address, "https://www.google.com/maps?q=30.044400,31.235700");
        for text in ["", "x,y", "1", "91,0", "0,181", "NaN,1", "1&a=2,3"] {
            assert_eq!(map_address(text), None, "{text}");
        }
    }

    #[test]
    fn a_card_written_here_reads_back_the_same() {
        let card = Card { name: "سارة".into(), number: "+201000000001".into(), jid: "201000000001@s.whatsapp.net".into() };
        assert_eq!(vcard("", &to_vcard(&card)), card);
        let odd = to_vcard(&Card { name: "A;B\nEND:VCARD".into(), ..card });
        assert_eq!(odd.lines().count(), 6, "a name cannot add lines");
    }

    #[test]
    fn places_are_read_from_links_and_numbers() {
        for text in [
            "30.0444, 31.2357",
            "https://www.google.com/maps?q=30.0444,31.2357&z=17",
            "https://maps.google.com/?q=30.0444%2C31.2357",
            "https://www.google.com/maps/@30.0444,31.2357,15z",
            "https://www.google.com/maps/place/Cairo/@29.9,31.1,11z/data=!3m1!4b1!3d30.0444!4d31.2357",
        ] {
            assert_eq!(read_place(text), Some((30.0444, 31.2357)), "{text}");
        }
        for text in ["", "Cairo", "https://maps.app.goo.gl/abc123", "95,10", "12"] {
            assert_eq!(read_place(text), None, "{text}");
        }
    }

    #[test]
    fn a_poll_keeps_its_options_in_order() {
        let options = vec!["بيتزا".to_owned(), "Koshari\nx".to_owned()];
        assert_eq!(poll(&poll_text(1, &options)), Some((1, vec!["بيتزا".into(), "Koshari x".into()])));
        assert_eq!((poll(""), poll("2")), (None, None));
    }
}

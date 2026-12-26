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
    let most = lines.next()?.parse().ok()?;
    let options: Vec<String> = lines.map(str::to_owned).collect();
    (!options.is_empty()).then_some((most, options))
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
    fn a_poll_keeps_its_options_in_order() {
        let options = vec!["بيتزا".to_owned(), "Koshari\nx".to_owned()];
        assert_eq!(poll(&poll_text(1, &options)), Some((1, vec!["بيتزا".into(), "Koshari x".into()])));
        assert_eq!((poll(""), poll("2")), (None, None));
    }
}

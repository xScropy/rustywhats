//! Turns WhatsApp's message formats into what the store keeps.

use whatsapp_rust::prelude::InboundMessage;
use whatsapp_rust::protobuf::{Message as _, MessageField};
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::wacore::reporting_token::extract_message_secret;
use whatsapp_rust::{Jid, wacore::types::message::{MessageInfo, MessageSource}};

use crate::store::passing::{ONCE, ONCE_ON_PHONE};
use crate::store::receipts::Times;
use crate::text::parts::{self, Card};
use crate::store::statuses;
use crate::text::files::{mime_type, safe_name};
use crate::text::links::first_web;
use crate::store::sync::{ChatState, Incoming};
use crate::link::{Document, NewEvent, Photo, Video, VideoLook, Voice};
use crate::store::{Kind, Media, Quote, Status};

struct Content {
    kind: Kind,
    text: String,
    payload: Option<Vec<u8>>,
}

/// `None` for stanzas that are not messages of their own: reactions, edits,
/// key exchanges and the like.
fn content(message: &wa::Message) -> Option<Content> {
    let base = message.get_base_message();
    if let Some(text) = base.text_content() {
        return Some(Content { kind: Kind::Text, text: text.to_owned(), payload: None });
    }
    let is_poll = base.poll_creation_message.is_set()
        || base.poll_creation_message_v2.is_set()
        || base.poll_creation_message_v3.is_set()
        || base.poll_creation_message_v5.is_set();
    let kind = if base.image_message.is_set() {
        Kind::Photo
    } else if base.video_message.is_set() || base.ptv_message.is_set() {
        Kind::Video
    } else if let Some(audio) = base.audio_message.as_option() {
        if audio.ptt == Some(true) { Kind::Voice } else { Kind::Audio }
    } else if base.document_message.is_set() {
        Kind::File
    } else if base.sticker_message.is_set() || base.lottie_sticker_message.is_set() {
        Kind::Sticker
    } else if base.contact_message.is_set() || base.contacts_array_message.is_set() {
        Kind::Contact
    } else if base.location_message.is_set() || base.live_location_message.is_set() {
        Kind::Location
    } else if is_poll {
        Kind::Poll
    } else if base.event_message.is_set() {
        Kind::Event
    } else {
        return None;
    };
    let text = match kind {
        Kind::Contact | Kind::Location | Kind::Poll | Kind::Event => words(base),
        _ => base.get_caption().unwrap_or_default().to_owned(),
    };
    let payload = if matches!(kind, Kind::Poll | Kind::Event) { with_secret(message).encode_to_vec() } else { base.encode_to_vec() };
    Some(Content { kind, text, payload: Some(payload) })
}

fn poll_of(base: &wa::Message) -> Option<&wa::message::PollCreationMessage> {
    base.poll_creation_message
        .as_option()
        .or(base.poll_creation_message_v2.as_option())
        .or(base.poll_creation_message_v3.as_option())
        .or(base.poll_creation_message_v5.as_option())
}

/// A poll with the secret its votes are read with, which may lie outside.
fn with_secret(message: &wa::Message) -> wa::Message {
    let mut base = message.get_base_message().clone();
    if extract_message_secret(&base).is_none()
        && let Some(secret) = extract_message_secret(message)
    {
        base.message_context_info.get_or_insert_default().message_secret = Some(secret.to_vec());
    }
    base
}

fn cards_of(base: &wa::Message) -> Vec<Card> {
    let one = base.contact_message.as_option().into_iter();
    let many = base.contacts_array_message.as_option().into_iter().flat_map(|all| &all.contacts);
    one.chain(many)
        .map(|card| parts::vcard(card.display_name.as_deref().unwrap_or_default(), card.vcard.as_deref().unwrap_or_default()))
        .collect()
}

/// A stored message as if it had been written here: no reply, no names, and
/// nothing that says it was passed on.
pub fn as_new(message: &wa::Message) -> wa::Message {
    let mut message = message.get_base_message().prepare_for_forward();
    if let Some(context) = message.context_info() {
        let mut context = context.clone();
        (context.is_forwarded, context.forwarding_score) = (None, None);
        message.set_context_info(context);
    }
    message
}

/// A new poll, with the secret its votes will be locked with.
pub fn poll(question: &str, answers: &[String], most: u32, right: Option<usize>) -> wa::Message {
    let mut poll = wa::message::PollCreationMessage::default();
    poll.name = Some(question.to_owned());
    poll.selectable_options_count = Some(most);
    let option = |answer: &String| {
        let mut option = wa::message::poll_creation_message::Option::default();
        option.option_name = Some(answer.clone());
        option
    };
    poll.options = answers.iter().map(option).collect();
    poll.poll_content_type = Some(wa::message::PollContentType::TEXT);
    if let Some(right) = right.and_then(|right| answers.get(right)) {
        let mut answer = option(right);
        answer.option_hash = Some(hex(&whatsapp_rust::wacore::poll::compute_option_hash(right)));
        poll.poll_type = Some(wa::message::PollType::QUIZ);
        poll.correct_answer = MessageField::some(answer);
    }
    let mut message = wa::Message::default();
    // As WhatsApp itself does: the newer form for a single answer.
    if most == 1 {
        message.poll_creation_message_v3 = MessageField::some(poll);
    } else {
        message.poll_creation_message = MessageField::some(poll);
    }
    new_secret(&mut message);
    message
}

/// A new event, with the secret its answers will be locked with.
pub fn event(event: &NewEvent) -> wa::Message {
    let mut part = wa::message::EventMessage::default();
    part.name = Some(event.name.clone());
    part.description = Some(event.about.clone()).filter(|text| !text.is_empty());
    part.start_time = Some(event.start);
    part.end_time = Some(event.end).filter(|end| *end > 0);
    part.is_canceled = Some(false);
    if !event.place.is_empty() {
        let mut place = wa::message::LocationMessage::default();
        place.name = Some(event.place.clone());
        part.location = MessageField::some(place);
    }
    let mut message = wa::Message::default();
    message.event_message = MessageField::some(part);
    new_secret(&mut message);
    message
}

pub fn new_secret(message: &mut wa::Message) {
    let secret = whatsapp_rust::wacore::reporting_token::generate_message_secret();
    message.message_context_info.get_or_insert_default().message_secret = Some(secret.to_vec());
}

/// What a contact, place or poll says in words.
pub fn words(base: &wa::Message) -> String {
    if let Some(poll) = poll_of(base) {
        return poll.name.clone().unwrap_or_default();
    }
    if let Some(event) = base.event_message.as_option() {
        let place = event.location.as_option().and_then(|place| place.name.clone().or_else(|| place.address.clone()));
        let about = [event.description.as_deref(), event.join_link.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("\n");
        return parts::event_words(event.name.as_deref().unwrap_or("Event"), &place.unwrap_or_default(), &about);
    }
    if let Some(place) = base.location_message.as_option() {
        return place.name.clone().or_else(|| place.address.clone()).unwrap_or_default();
    }
    if let Some(place) = base.live_location_message.as_option() {
        return place.caption.clone().unwrap_or_default();
    }
    cards_of(base).into_iter().map(|card| card.name).collect::<Vec<_>>().join(", ")
}

/// Preview and measurements of the media in a message.
pub fn details(message: &wa::Message) -> (Option<Vec<u8>>, Media) {
    let base = message.get_base_message();
    let mut media = Media::default();
    let mut thumb = None;
    if let Some(image) = base.image_message.as_option() {
        thumb = image.jpeg_thumbnail.clone();
        (media.width, media.height) = (image.width.unwrap_or(0), image.height.unwrap_or(0));
        media.size = image.file_length.unwrap_or(0);
    } else if let Some(video) = base.video_message.as_option().or(base.ptv_message.as_option()) {
        thumb = video.jpeg_thumbnail.clone();
        media.seconds = video.seconds.unwrap_or(0);
        (media.width, media.height) = (video.width.unwrap_or(0), video.height.unwrap_or(0));
        media.size = video.file_length.unwrap_or(0);
    } else if let Some(audio) = base.audio_message.as_option() {
        media.seconds = audio.seconds.unwrap_or(0);
        media.waveform = audio.waveform.clone().unwrap_or_default();
    } else if let Some(file) = base.document_message.as_option() {
        thumb = file.jpeg_thumbnail.clone();
        let name = file.file_name.as_deref().or(file.title.as_deref()).unwrap_or_default();
        media.name = safe_name(name);
        media.size = file.file_length.unwrap_or(0);
    } else if let Some(text) = base.extended_text_message.as_option() {
        media.title = text.title.clone().unwrap_or_default();
        media.detail = text.description.clone().unwrap_or_default();
        media.tint = text.background_argb.unwrap_or(0);
        thumb = text.jpeg_thumbnail.clone().filter(|_| !media.title.is_empty());
    } else if let Some(sticker) = base.sticker_message.as_option() {
        thumb = sticker.png_thumbnail.clone();
        media.hash = sticker.file_sha256.as_deref().map(hex).unwrap_or_default();
        // Some speak: their length is that of the sound.
        media.seconds = sound_of(sticker).map_or(0, |sound| sound.seconds.unwrap_or(1).max(1));
        (media.width, media.height) = (sticker.width.unwrap_or(0), sticker.height.unwrap_or(0));
    }
    if let Some(poll) = poll_of(base) {
        let options: Vec<String> = poll.options.iter().filter_map(|option| option.option_name.clone()).collect();
        let right = poll.correct_answer.as_option().and_then(|answer| answer.option_name.as_ref());
        media.extra = match right.and_then(|right| options.iter().position(|option| option == right)) {
            Some(right) => parts::quiz_text(right, &options),
            None => parts::poll_text(poll.selectable_options_count.unwrap_or(0), &options),
        };
    } else if let Some(event) = base.event_message.as_option() {
        let (start, end) = (event.start_time.unwrap_or(0), event.end_time.unwrap_or(0));
        media.extra = parts::event_text(start, end, event.is_canceled == Some(true));
    } else if let Some(place) = base.location_message.as_option() {
        media.extra = parts::place_text(place.degrees_latitude.unwrap_or(0.0), place.degrees_longitude.unwrap_or(0.0));
        media.title = place.name.clone().unwrap_or_else(|| "Location".into());
        media.detail = place.address.clone().unwrap_or_default();
        thumb = place.jpeg_thumbnail.clone();
    } else if let Some(place) = base.live_location_message.as_option() {
        media.extra = parts::place_text(place.degrees_latitude.unwrap_or(0.0), place.degrees_longitude.unwrap_or(0.0));
        media.title = "Live location".into();
        media.detail = "Where they were when this was sent".into();
        thumb = place.jpeg_thumbnail.clone();
    } else if base.contact_message.is_set() || base.contacts_array_message.is_set() {
        media.extra = parts::cards_text(&cards_of(base));
    }
    media.lasts = message.context_info().and_then(|context| context.expiration).unwrap_or(0);
    if message.is_view_once() && !base.extended_text_message.is_set() {
        // Its preview would show what may be seen only once.
        media.once = ONCE;
        thumb = None;
    }
    (thumb.filter(|data| !data.is_empty()), media)
}

fn sound_of(sticker: &wa::message::StickerMessage) -> Option<&wa::message::AudioMessage> {
    use wa::message::sticker_message::Audio;
    match &sticker.audio {
        Some(Audio::AudioMessage(sound)) => Some(sound),
        _ => None,
    }
}

/// The sound of a sticker as a message of its own, to download it.
pub fn sticker_sound(message: &wa::Message) -> Option<wa::Message> {
    let sound = sound_of(message.get_base_message().sticker_message.as_option()?)?.clone();
    let mut alone = wa::Message::default();
    alone.audio_message = MessageField::some(sound);
    Some(alone)
}

/// When a sticker was uploaded, as far as it says.
pub fn uploaded(message: &wa::Message) -> i64 {
    let part = message.get_base_message().sticker_message.as_option();
    let part = part.filter(|part| part.direct_path.is_some() && part.media_key.is_some());
    part.and_then(|part| part.media_key_timestamp).unwrap_or(0)
}

/// A favourite from the phone as a sticker message, with its hash.
pub fn favorite(filehash: &str, action: &wa::sync_action_value::StickerAction) -> Option<(String, wa::Message)> {
    let hash = from_base64(filehash).filter(|hash| hash.len() == 32)?;
    let mut part = wa::message::StickerMessage::default();
    part.url = action.url.clone();
    part.file_enc_sha256 = action.file_enc_sha256.clone();
    part.media_key = action.media_key.clone();
    part.direct_path = action.direct_path.clone();
    part.file_length = action.file_length;
    part.mimetype = action.mimetype.clone().or(Some("image/webp".into()));
    (part.width, part.height) = (action.width, action.height);
    let name = hex(&hash);
    part.file_sha256 = Some(hash);
    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(part);
    Some((name, message))
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

/// A message to be seen once that WhatsApp gave only to the phone.
pub fn on_phone(info: &MessageInfo) -> Option<Incoming> {
    let source = &info.source;
    Some(Incoming {
        chat: chat_address(&source.chat)?,
        is_group: source.chat.is_group(),
        sender: source.sender.to_non_ad_string(),
        push_name: if source.is_from_me { String::new() } else { info.push_name.to_string() },
        remote_id: info.id.to_string(),
        time: info.timestamp.as_secs(),
        outgoing: source.is_from_me,
        status: if source.is_from_me { Status::Sent } else { Status::Delivered },
        kind: Kind::Photo,
        text: String::new(),
        payload: None,
        thumb: None,
        media: Media { once: ONCE_ON_PHONE, ..Default::default() },
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: !source.is_from_me,
    })
}

pub fn text_status(text: String, tint: u32) -> wa::Message {
    let mut part = wa::message::ExtendedTextMessage::default();
    part.text = Some(text);
    part.background_argb = Some(tint);
    part.text_argb = Some(0xFFFF_FFFF);
    part.font = Some(wa::message::extended_text_message::FontType::SYSTEM);
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(part);
    message
}

/// Text with the card for its first link.
pub fn text_with_card(text: String, media: &Media, thumb: Option<Vec<u8>>) -> wa::Message {
    let link = first_web(&text).map(|link| text[link.range].to_owned());
    let mut part = wa::message::ExtendedTextMessage::default();
    part.matched_text = link;
    part.title = Some(media.title.clone());
    part.description = Some(media.detail.clone()).filter(|detail| !detail.is_empty());
    part.jpeg_thumbnail = thumb;
    part.text = Some(text);
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(part);
    message
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// People of your contacts; one goes in another form than several.
pub fn cards(cards: &[Card]) -> wa::Message {
    let one = |card: &Card| {
        let mut part = wa::message::ContactMessage::default();
        part.display_name = Some(card.name.clone());
        part.vcard = Some(parts::to_vcard(card));
        part
    };
    let mut message = wa::Message::default();
    match cards {
        [card] => message.contact_message = MessageField::some(one(card)),
        cards => {
            let mut all = wa::message::ContactsArrayMessage::default();
            all.display_name = Some(format!("{} contacts", cards.len()));
            all.contacts = cards.iter().map(one).collect();
            message.contacts_array_message = MessageField::some(all);
        }
    }
    message
}

pub fn place(latitude: f64, longitude: f64) -> wa::Message {
    let mut part = wa::message::LocationMessage::default();
    (part.degrees_latitude, part.degrees_longitude) = (Some(latitude), Some(longitude));
    let mut message = wa::Message::default();
    message.location_message = MessageField::some(part);
    message
}

/// A sticker made here, before it is uploaded.
pub fn sticker(moves: bool) -> wa::Message {
    let mut part = wa::message::StickerMessage::default();
    part.mimetype = Some("image/webp".into());
    part.width = Some(crate::sticker::SIDE);
    part.height = Some(crate::sticker::SIDE);
    part.is_animated = Some(moves);
    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(part);
    message
}

/// A received sticker as a message of its own, without its old context.
pub fn sticker_again(message: &wa::Message) -> Option<wa::Message> {
    let mut part = message.get_base_message().sticker_message.as_option()?.clone();
    part.context_info = MessageField::default();
    let mut again = wa::Message::default();
    again.sticker_message = MessageField::some(part);
    Some(again)
}

pub fn decode(payload: &[u8]) -> Option<wa::Message> {
    wa::Message::decode_from_slice(payload).ok()
}

/// A voice note as stored before it is uploaded.
pub fn voice(voice: &Voice) -> wa::Message {
    let mut audio = wa::message::AudioMessage::default();
    audio.mimetype = Some("audio/ogg; codecs=opus".into());
    audio.seconds = Some(voice.seconds);
    audio.ptt = Some(true);
    audio.waveform = Some(voice.waveform.clone());
    let mut message = wa::Message::default();
    message.audio_message = MessageField::some(audio);
    message
}

/// A video as stored before it is uploaded.
pub fn video(video: &Video) -> wa::Message {
    let mut part = wa::message::VideoMessage::default();
    part.mimetype = Some("video/mp4".into());
    part.caption = Some(video.caption.clone()).filter(|caption| !caption.is_empty());
    part.jpeg_thumbnail = Some(video.preview.clone());
    part.seconds = Some(video.seconds);
    part.width = Some(video.width);
    part.height = Some(video.height);
    part.file_length = Some(video.size);
    let mut message = wa::Message::default();
    match video.look {
        VideoLook::Usual => message.video_message = MessageField::some(part),
        VideoLook::Gif => {
            part.gif_playback = Some(true);
            message.video_message = MessageField::some(part);
        }
        VideoLook::Round => message.ptv_message = MessageField::some(part),
    }
    message
}

/// A document as stored before it is uploaded.
pub fn document(document: &Document) -> wa::Message {
    let mut file = wa::message::DocumentMessage::default();
    file.mimetype = Some(mime_type(&document.name).into());
    file.file_name = Some(document.name.clone());
    file.title = Some(document.name.clone());
    file.file_length = Some(document.size);
    file.caption = Some(document.caption.clone()).filter(|caption| !caption.is_empty());
    let mut message = wa::Message::default();
    message.document_message = MessageField::some(file);
    message
}

/// A photo as stored before it is uploaded.
pub fn photo(photo: &Photo) -> wa::Message {
    let mut image = wa::message::ImageMessage::default();
    image.mimetype = Some("image/jpeg".into());
    image.caption = Some(photo.caption.clone()).filter(|caption| !caption.is_empty());
    image.jpeg_thumbnail = Some(photo.preview.clone());
    image.width = Some(photo.width);
    image.height = Some(photo.height);
    let mut message = wa::Message::default();
    message.image_message = MessageField::some(image);
    message
}

/// The addresses a message names, for people only.
fn mentions(message: &wa::Message) -> Vec<String> {
    let context = message.context_info();
    context.into_iter().flat_map(|context| &context.mentioned_jid).filter_map(|jid| parse_address(jid)).collect()
}

/// Makes `message` a reply, given what is quoted and the real address of who
/// wrote it, and notes who it mentions.
pub fn with_context(message: wa::Message, quote: Option<(&Quote, &str)>, mentions: &[String]) -> wa::Message {
    in_context(message, quote, mentions, false)
}

/// The same for a reply to a status, which goes to its author's own chat.
pub fn as_status_reply(message: wa::Message, quote: &Quote, author: &str) -> wa::Message {
    in_context(message, Some((quote, author)), &[], true)
}

fn in_context(
    message: wa::Message,
    quote: Option<(&Quote, &str)>,
    mentions: &[String],
    of_status: bool,
) -> wa::Message {
    if quote.is_none() && mentions.is_empty() {
        return message;
    }
    let mut context = wa::ContextInfo::default();
    if let Some((quote, author)) = quote {
        context.stanza_id = Some(quote.remote_id.clone());
        context.participant = Some(author.to_owned());
        let mut quoted = wa::Message::default();
        quoted.conversation = Some(quote.text.clone());
        context.quoted_message = MessageField::some(quoted);
    }
    context.mentioned_jid = mentions.to_vec();
    if of_status {
        context.remote_jid = Some(statuses::CHAT.into());
    }
    let mut message = message;
    if let Some(text) = message.conversation.take() {
        // Plain text has no place for a quote; this form does.
        let mut extended = wa::message::ExtendedTextMessage::default();
        extended.text = Some(text);
        message.extended_text_message = MessageField::some(extended);
    }
    message.set_context_info(context);
    message
}

/// A change to a message that is already stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    React { chat: String, remote_id: String, sender: String, emoji: String, time: i64 },
    Edit { chat: String, remote_id: String, sender: String, text: String },
    /// Someone put a status of yours into their own.
    Reshare { remote_id: String, sender: String, time: i64 },
    /// Kept at the top of the chat until this moment; 0 for no longer.
    Pin { chat: String, remote_id: String, until: i64 },
    /// Messages in this chat now stay so many seconds, or always.
    Lasts { chat: String, seconds: u32 },
    Revoke { chat: String, remote_id: String, sender: String },
}

pub fn live_change(inbound: &InboundMessage) -> Option<Change> {
    let source = &inbound.info.source;
    let sender = if source.is_from_me { "me".to_owned() } else { source.sender.to_non_ad_string() };
    change(&inbound.message, chat_or_status(&source.chat)?, sender, inbound.info.timestamp.as_secs())
}

fn change(message: &wa::Message, chat: String, sender: String, time: i64) -> Option<Change> {
    use wa::message::protocol_message::Type;
    let base = message.get_base_message();
    if let Some(reaction) = base.reaction_message.as_option() {
        let key = reaction.key.as_option()?;
        let remote_id = key.id.clone()?;
        // One to a status may arrive in the person's own chat.
        let chat = if key.remote_jid.as_deref() == Some(statuses::CHAT) { statuses::CHAT.into() } else { chat };
        let time = reaction.sender_timestamp_ms.map_or(time, |ms| ms / 1000);
        return Some(Change::React { chat, remote_id, sender, emoji: reaction.text.clone().unwrap_or_default(), time });
    }
    if let Some(notice) = base.status_notification_message.as_option() {
        use wa::message::status_notification_message::StatusNotificationType;
        if notice.r#type != Some(StatusNotificationType::STATUS_RESHARE) || sender == "me" {
            return None;
        }
        let remote_id = notice.original_message_key.as_option()?.id.clone()?;
        return Some(Change::Reshare { remote_id, sender, time });
    }
    if let Some(pin) = base.pin_in_chat_message.as_option() {
        let remote_id = pin.key.as_option()?.id.clone()?;
        let lasts = |message: &wa::Message| message.message_context_info.as_option()?.message_add_on_duration_in_secs;
        // A week is what WhatsApp itself starts from.
        let lasts = lasts(message).or_else(|| lasts(base)).unwrap_or(7 * 86_400);
        let is_on = pin.r#type == Some(wa::message::pin_in_chat_message::Type::PIN_FOR_ALL);
        return Some(Change::Pin { chat, remote_id, until: if is_on { time + i64::from(lasts) } else { 0 } });
    }
    let protocol = base.protocol_message.as_option()?;
    if protocol.r#type == Some(Type::EPHEMERAL_SETTING) {
        return Some(Change::Lasts { chat, seconds: protocol.ephemeral_expiration.unwrap_or(0) });
    }
    let remote_id = protocol.key.as_option()?.id.clone()?;
    match protocol.r#type? {
        Type::REVOKE => Some(Change::Revoke { chat, remote_id, sender }),
        Type::MESSAGE_EDIT => {
            let text = content(protocol.edited_message.as_option()?)?.text;
            Some(Change::Edit { chat, remote_id, sender, text })
        }
        _ => None,
    }
}

/// The message a reply quotes, if any.
fn quote(message: &wa::Message, own: &[String]) -> Option<Quote> {
    let context = message.context_info()?;
    let quoted = context.quoted_message.as_option()?;
    let found = content(quoted)?;
    let sender = parse_address(context.participant.as_deref()?)?;
    let label = found.kind.label();
    Some(Quote {
        remote_id: context.stanza_id.clone()?,
        sender: if own.contains(&sender) { "me".into() } else { sender },
        sender_name: String::new(),
        text: if found.text.is_empty() { label.to_owned() } else { found.text },
    })
}

/// The message a comment is about. Its words are looked up when it is saved.
fn commented(target: &wa::MessageKey, own: &[String]) -> Option<Quote> {
    let sender = target.participant.as_deref().and_then(parse_address).unwrap_or_default();
    let is_mine = target.from_me == Some(true) || own.contains(&sender);
    let sender = if is_mine { "me".into() } else { sender };
    Some(Quote { remote_id: target.id.clone()?, sender, sender_name: String::new(), text: String::new() })
}

/// The address without its device part, for chats this app shows: people and
/// groups, but not status posts, channels or broadcast lists.
pub fn chat_address(jid: &Jid) -> Option<String> {
    (jid.is_pn() || jid.is_lid() || jid.is_group()).then(|| jid.to_non_ad_string())
}

fn chat_or_status(jid: &Jid) -> Option<String> {
    if jid.is_status_broadcast() { Some(statuses::CHAT.into()) } else { chat_address(jid) }
}

fn parse_address(jid: &str) -> Option<String> {
    chat_address(&jid.parse().ok()?)
}

/// Orders a pair of addresses as (private id, phone number).
pub fn alias(one: &Jid, other: &Jid) -> Option<(String, String)> {
    match (one.is_lid(), other.is_lid()) {
        (true, false) if other.is_pn() => Some((one.to_non_ad_string(), other.to_non_ad_string())),
        (false, true) if one.is_pn() => Some((other.to_non_ad_string(), one.to_non_ad_string())),
        _ => None,
    }
}

pub fn alias_from_text(one: Option<&str>, other: Option<&str>) -> Option<(String, String)> {
    alias(&one?.parse().ok()?, &other?.parse().ok()?)
}

pub fn source_aliases(source: &MessageSource) -> Vec<(String, String)> {
    let sender = source.sender_alt.as_ref().and_then(|alt| alias(&source.sender, alt));
    let chat = source.recipient_alt.as_ref().and_then(|alt| alias(&source.chat, alt));
    sender.into_iter().chain(chat).collect()
}

/// `own` holds this account's addresses, to recognise replies to you.
pub fn live_message(inbound: &InboundMessage, own: &[String]) -> Option<Incoming> {
    let source = &inbound.info.source;
    // An edit carries the new text but is not a new message.
    if inbound.edit_origin.is_some() {
        return None;
    }
    let content = content(&inbound.message)?;
    let (thumb, media) = details(&inbound.message);
    let is_status = source.chat.is_status_broadcast();
    Some(Incoming {
        chat: chat_or_status(&source.chat)?,
        is_group: source.chat.is_group(),
        sender: source.sender.to_non_ad_string(),
        push_name: if source.is_from_me { String::new() } else { inbound.info.push_name.to_string() },
        remote_id: inbound.info.id.to_string(),
        time: inbound.info.timestamp.as_secs(),
        outgoing: source.is_from_me,
        status: if source.is_from_me { Status::Sent } else { Status::Delivered },
        kind: content.kind,
        text: content.text,
        payload: content.payload,
        thumb,
        media,
        quote: quote(&inbound.message, own).or_else(|| commented(inbound.comment_target.as_deref()?, own)),
        forwarded: inbound.message.is_forwarded(),
        mentions: mentions(&inbound.message),
        unread: !source.is_from_me && !is_status,
    })
}

/// A scheduled message that cannot be read yet, to be kept whole.
pub fn locked(inbound: &InboundMessage) -> Option<Incoming> {
    let source = &inbound.info.source;
    Some(Incoming {
        chat: chat_address(&source.chat)?,
        is_group: source.chat.is_group(),
        sender: source.sender.to_non_ad_string(),
        push_name: if source.is_from_me { String::new() } else { inbound.info.push_name.to_string() },
        remote_id: inbound.info.id.to_string(),
        time: 0,
        outgoing: source.is_from_me,
        status: Status::Delivered,
        kind: Kind::Text,
        text: String::new(),
        payload: Some(inbound.message.encode_to_vec()),
        thumb: None,
        media: Media::default(),
        quote: None,
        forwarded: false,
        mentions: Vec::new(),
        unread: false,
    })
}

/// The same message once its content is known.
pub fn unlocked(kept: Incoming, message: &wa::Message, time: i64, own: &[String]) -> Option<Incoming> {
    let content = content(message)?;
    let (thumb, media) = details(message);
    Some(Incoming {
        time,
        kind: content.kind,
        text: content.text,
        payload: content.payload,
        thumb,
        media,
        quote: quote(message, own),
        forwarded: message.is_forwarded(),
        mentions: mentions(message),
        ..kept
    })
}

pub struct History {
    pub chat: String,
    pub is_group: bool,
    pub state: ChatState,
    pub alias: Option<(String, String)>,
    pub messages: Vec<Incoming>,
    pub reactions: Vec<Change>,
    pub starred: Vec<String>,
    /// Seconds new messages stay here, if that was set.
    pub lasts: u32,
    /// Message id, person and times, for your own messages.
    pub receipts: Vec<(String, String, Times)>,
}

pub fn history(conversation: wa::Conversation, own: &[String]) -> Option<History> {
    let chat = parse_address(&conversation.id)?;
    let is_group = chat.ends_with("@g.us");
    let alias = alias_from_text(Some(&conversation.id), conversation.pn_jid.as_deref())
        .or_else(|| alias_from_text(Some(&conversation.id), conversation.lid_jid.as_deref()));
    let state = ChatState {
        // For a person this may be only a number; names arrive separately.
        name: conversation.name.filter(|_| is_group),
        archived: conversation.archived,
        pinned: conversation.pinned.map(|at| at > 0),
        muted_until: conversation.mute_end_time.map(|at| mute_end(at as i64)),
        unread: conversation.unread_count,
    };
    let messages = conversation
        .messages
        .iter()
        .filter_map(|item| history_message(item.message.as_option()?, &chat, is_group, own))
        .collect();
    let lasts = conversation.ephemeral_expiration.unwrap_or(0);
    let starred = conversation
        .messages
        .iter()
        .filter_map(|item| item.message.as_option().filter(|message| message.starred == Some(true)))
        .filter_map(|message| message.key.as_option()?.id.clone())
        .collect();
    let reactions = conversation
        .messages
        .iter()
        .filter_map(|item| Some(history_reactions(item.message.as_option()?, &chat)))
        .flatten()
        .collect();
    let receipts = conversation
        .messages
        .iter()
        .filter_map(|item| Some(history_receipts(item.message.as_option()?)))
        .flatten()
        .collect();
    Some(History { chat, is_group, state, alias, messages, reactions, receipts, starred, lasts })
}

fn history_receipts(item: &wa::WebMessageInfo) -> Vec<(String, String, Times)> {
    let Some(key) = item.key.as_option().filter(|key| key.from_me == Some(true)) else { return Vec::new() };
    let Some(remote_id) = &key.id else { return Vec::new() };
    item.user_receipt
        .iter()
        .filter_map(|receipt| {
            let times = Times {
                delivered: receipt.receipt_timestamp.unwrap_or(0),
                read: receipt.read_timestamp.unwrap_or(0),
                played: receipt.played_timestamp.unwrap_or(0),
            };
            let person = parse_address(&receipt.user_jid)?;
            (times != Times::default()).then(|| (remote_id.clone(), person, times))
        })
        .collect()
}

/// A stored message ready to be sent again as a copy.
pub fn as_forward(message: &wa::Message) -> wa::Message {
    message.get_base_message().prepare_for_forward()
}

fn history_reactions(item: &wa::WebMessageInfo, chat: &str) -> Vec<Change> {
    let Some(remote_id) = item.key.as_option().and_then(|key| key.id.clone()) else { return Vec::new() };
    item.reactions
        .iter()
        .filter_map(|reaction| {
            let key = reaction.key.as_option()?;
            let sender = match key.from_me {
                Some(true) => "me".to_owned(),
                _ => key.participant.as_deref().and_then(parse_address).unwrap_or_else(|| chat.to_owned()),
            };
            Some(Change::React {
                chat: chat.to_owned(),
                remote_id: remote_id.clone(),
                sender,
                emoji: reaction.text.clone()?,
                time: reaction.sender_timestamp_ms.unwrap_or(0) / 1000,
            })
        })
        .collect()
}

fn history_message(item: &wa::WebMessageInfo, chat: &str, is_group: bool, own: &[String]) -> Option<Incoming> {
    use wa::web_message_info::Status as Web;
    let key = item.key.as_option()?;
    let message = item.message.as_option()?;
    let content = match &item.message_secret {
        // History keeps the secret of a poll or event beside it.
        Some(secret) if poll_of(message.get_base_message()).is_some() || message.get_base_message().event_message.is_set() => {
            let mut whole = message.get_base_message().clone();
            whole.message_context_info.get_or_insert_default().message_secret = Some(secret.clone());
            content(&whole)?
        }
        _ => content(message)?,
    };
    let (thumb, media) = details(message);
    let outgoing = key.from_me == Some(true);
    let participant = item.participant.as_deref().or(key.participant.as_deref());
    let sender = match participant.and_then(parse_address) {
        Some(sender) => sender,
        None if is_group && !outgoing => return None,
        None => chat.to_owned(),
    };
    let status = match item.status {
        Some(Web::ERROR) => Status::Failed,
        Some(Web::DELIVERY_ACK) => Status::Delivered,
        Some(Web::READ | Web::PLAYED) => Status::Read,
        // The phone sent it, so this app must not queue it again.
        _ => Status::Sent,
    };
    Some(Incoming {
        chat: chat.to_owned(),
        is_group,
        sender,
        push_name: item.push_name.clone().unwrap_or_default(),
        remote_id: key.id.clone()?,
        time: item.message_timestamp? as i64,
        outgoing,
        status,
        kind: content.kind,
        text: content.text,
        payload: content.payload,
        thumb,
        media,
        quote: quote(message, own),
        forwarded: message.is_forwarded(),
        mentions: mentions(message),
        // The conversation states its own unread count.
        unread: false,
    })
}

/// WhatsApp gives milliseconds, or a negative number for "always".
pub fn mute_end(timestamp: i64) -> i64 {
    if timestamp < 0 { i64::MAX } else { timestamp / 1000 }
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;

    use super::*;

    const PHONE: &str = "966500000000@s.whatsapp.net";
    const PRIVATE: &str = "123456@lid";
    const GROUP: &str = "120363000000000000@g.us";

    /// The library's types can only be built from their defaults.
    fn make<T: Default>(set: impl FnOnce(&mut T)) -> T {
        let mut value = T::default();
        set(&mut value);
        value
    }

    fn item(id: &str, from_me: bool, participant: Option<&str>, message: wa::Message) -> wa::HistorySyncMsg {
        let key = make(|key: &mut wa::MessageKey| {
            key.id = Some(id.into());
            key.from_me = Some(from_me);
        });
        let info = make(|info: &mut wa::WebMessageInfo| {
            info.key = MessageField::some(key);
            info.message = MessageField::some(message);
            info.message_timestamp = Some(1_700_000_000);
            info.participant = participant.map(Into::into);
        });
        make(|item: &mut wa::HistorySyncMsg| item.message = MessageField::some(info))
    }

    fn conversation(id: &str, messages: Vec<wa::HistorySyncMsg>) -> wa::Conversation {
        make(|chat: &mut wa::Conversation| {
            chat.id = id.into();
            chat.messages = messages;
        })
    }

    #[test]
    fn a_person_chat_keeps_text_sender_and_alias() {
        let mut source = conversation(PRIVATE, vec![
            item("1", false, None, wa::Message::text("مرحبا")),
            item("2", true, None, wa::Message::text("Hi")),
        ]);
        source.pn_jid = Some(PHONE.into());
        source.unread_count = Some(2);
        source.name = Some("+966 50".into());
        let history = history(source, &[]).unwrap();
        assert_eq!(history.alias, Some((PRIVATE.into(), PHONE.into())));
        assert_eq!((history.is_group, history.state.unread), (false, Some(2)));
        assert_eq!(history.state.name, None, "a person's name comes from contacts");
        let [first, second] = &history.messages[..] else { panic!("two messages expected") };
        assert_eq!((first.text.as_str(), first.sender.as_str(), first.outgoing), ("مرحبا", PRIVATE, false));
        assert_eq!((second.outgoing, second.status), (true, Status::Sent));
    }

    #[test]
    fn group_messages_need_a_sender_and_drop_the_device_number() {
        let mut source = conversation(GROUP, vec![
            item("1", false, Some("966500000000:12@s.whatsapp.net"), wa::Message::text("a")),
            item("2", false, None, wa::Message::text("no sender")),
        ]);
        source.name = Some("العائلة".into());
        let history = history(source, &[]).unwrap();
        assert_eq!(history.state.name.as_deref(), Some("العائلة"));
        assert_eq!(history.messages.len(), 1);
        assert_eq!(history.messages[0].sender, PHONE);
    }

    #[test]
    fn status_posts_and_channels_are_left_out() {
        for id in ["status@broadcast", "123@newsletter", "123@broadcast", "nonsense"] {
            assert!(history(conversation(id, Vec::new()), &[]).is_none(), "{id}");
        }
    }

    #[test]
    fn media_keeps_its_caption_and_download_details() {
        let photo = make(|photo: &mut wa::message::ImageMessage| photo.caption = Some("الشاطئ".into()));
        let photo = make(|message: &mut wa::Message| message.image_message = MessageField::some(photo));
        let found = content(&photo).unwrap();
        assert_eq!((found.kind, found.text.as_str()), (Kind::Photo, "الشاطئ"));
        let kept = wa::Message::decode_from_slice(&found.payload.unwrap()).unwrap();
        assert!(kept.image_message.is_set());

        let voice = make(|voice: &mut wa::message::AudioMessage| voice.ptt = Some(true));
        let voice = make(|message: &mut wa::Message| message.audio_message = MessageField::some(voice));
        assert_eq!(content(&voice).unwrap().kind, Kind::Voice);
    }

    #[test]
    fn a_voice_note_keeps_its_length_and_wave() {
        let recorded = Voice { path: "x.ogg".into(), seconds: 7, waveform: vec![1, 50, 100] };
        let message = voice(&recorded);
        assert_eq!(content(&message).unwrap().kind, Kind::Voice);
        let kept = decode(&message.encode_to_vec()).unwrap();
        assert_eq!(details(&kept), (None, Media { seconds: 7, waveform: vec![1, 50, 100], ..Default::default() }));
    }

    #[test]
    fn replies_quote_you_or_the_other_person() {
        let reply_to = |participant: &str| {
            let context = make(|context: &mut wa::ContextInfo| {
                context.stanza_id = Some("9".into());
                context.participant = Some(participant.into());
                context.quoted_message = MessageField::some(wa::Message::text("سؤال"));
            });
            let text = make(|text: &mut wa::message::ExtendedTextMessage| {
                text.text = Some("جواب".into());
                text.context_info = MessageField::some(context);
            });
            make(|message: &mut wa::Message| message.extended_text_message = MessageField::some(text))
        };
        let own = [PRIVATE.to_owned()];
        let found = quote(&reply_to("123456:3@lid"), &own).unwrap();
        assert_eq!((found.sender.as_str(), found.text.as_str(), found.remote_id.as_str()), ("me", "سؤال", "9"));
        assert_eq!(quote(&reply_to(PHONE), &own).unwrap().sender, PHONE);
        assert_eq!(quote(&wa::Message::text("plain"), &own), None);
    }

    #[test]
    fn a_document_keeps_its_name_size_and_caption() {
        let sent = Document { path: "x".into(), name: "تقرير.pdf".into(), size: 2_000, caption: "للمراجعة".into() };
        let message = document(&sent);
        let found = content(&message).unwrap();
        assert_eq!((found.kind, found.text.as_str()), (Kind::File, "للمراجعة"));
        let (_, media) = details(&message);
        assert_eq!((media.name.as_str(), media.size), ("تقرير.pdf", 2_000));
        assert_eq!(message.document_message.as_option().unwrap().mimetype.as_deref(), Some("application/pdf"));
    }

    #[test]
    fn a_video_keeps_its_preview_length_and_size() {
        let sent = Video {
            look: VideoLook::Usual,
            path: "x.mp4".into(),
            caption: "شوف".into(),
            preview: vec![1],
            seconds: 9,
            width: 720,
            height: 1280,
            size: 5_000,
        };
        let message = video(&sent);
        assert_eq!(content(&message).unwrap().kind, Kind::Video);
        let media = Media { seconds: 9, width: 720, height: 1280, size: 5_000, ..Default::default() };
        assert_eq!(details(&message), (Some(vec![1]), media));
    }

    #[test]
    fn mentions_survive_with_and_without_a_reply() {
        let named = [PHONE.to_owned(), PRIVATE.to_owned()];
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "q".into() };
        for quoted in [None, Some((&asked, PHONE))] {
            let message = with_context(wa::Message::text("@966500000000 @123456"), quoted, &named);
            assert_eq!(mentions(&message), named);
            assert_eq!(quote(&message, &[]).is_some(), quoted.is_some());
            assert_eq!(content(&message).unwrap().text, "@966500000000 @123456");
        }
        assert!(mentions(&wa::Message::text("@966500000000")).is_empty());
    }

    #[test]
    fn a_sticker_is_sent_again_without_its_old_reply() {
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "q".into() };
        let mut first = sticker(false);
        first.sticker_message.as_option_mut().unwrap().file_sha256 = Some(vec![0xAB, 0x01]);
        assert_eq!(details(&first).1.hash, "ab01");
        let again = sticker_again(&with_context(first, Some((&asked, PHONE)), &[])).unwrap();
        assert_eq!((content(&again).unwrap().kind, quote(&again, &[])), (Kind::Sticker, None));
        assert!(sticker_again(&wa::Message::text("a")).is_none());
    }

    #[test]
    fn contacts_places_and_polls_say_what_they_hold() {
        let mut place = wa::message::LocationMessage::default();
        (place.degrees_latitude, place.degrees_longitude) = (Some(30.0444), Some(31.2357));
        place.name = Some("ميدان التحرير".into());
        let mut message = wa::Message::default();
        message.location_message = MessageField::some(place);
        let found = content(&message).unwrap();
        assert_eq!((found.kind, found.text.as_str()), (Kind::Location, "ميدان التحرير"));
        assert_eq!(details(&message).1.extra, "30.044400,31.235700");

        let mut poll = wa::message::PollCreationMessage::default();
        let option = |name: &str| {
            let mut option = wa::message::poll_creation_message::Option::default();
            option.option_name = Some(name.into());
            option
        };
        (poll.name, poll.options) = (Some("نتغدى فين؟".into()), vec![option("بيتزا"), option("كشري")]);
        poll.selectable_options_count = Some(1);
        let mut message = wa::Message::default();
        message.poll_creation_message_v3 = MessageField::some(poll);
        message.message_context_info.get_or_insert_default().message_secret = Some(vec![7; 32]);
        // As it comes in a chat whose messages disappear.
        let mut inner = wa::message::FutureProofMessage::default();
        inner.message = MessageField::some(message);
        let mut wrapped = wa::Message::default();
        wrapped.ephemeral_message = MessageField::some(inner);
        let found = content(&wrapped).unwrap();
        assert_eq!((found.kind, found.text.as_str()), (Kind::Poll, "نتغدى فين؟"));
        assert_eq!(details(&wrapped).1.extra, "1\nبيتزا\nكشري");
        let kept = decode(&found.payload.unwrap()).unwrap();
        assert_eq!(extract_message_secret(&kept), Some(&[7; 32][..]));
    }

    #[test]
    fn a_copy_may_leave_out_that_it_was_passed_on() {
        let ready = Photo { path: "x".into(), caption: "كلام".into(), preview: vec![1], width: 4, height: 3 };
        let passed = as_forward(&photo(&ready));
        assert!(passed.is_forwarded());
        let new = as_new(&passed);
        assert!(!new.is_forwarded());
        assert_eq!(content(&new).unwrap().text, "كلام");
    }

    #[test]
    fn a_quiz_and_an_event_made_here_read_like_ones_received() {
        let answers = ["ليبيا".to_owned(), "مصر".to_owned()];
        let quiz = poll("فين الأهرامات؟", &answers, 1, Some(1));
        assert_eq!(parts::quiz(&details(&quiz).1.extra), Some(1));
        let made = NewEvent { name: "عيد ميلاد".into(), place: "البيت".into(), about: "هات كيك".into(), start: 5_000, end: 0 };
        let message = event(&made);
        let found = content(&message).unwrap();
        assert_eq!((found.kind, found.text.as_str()), (Kind::Event, "عيد ميلاد\n📍 البيت\nهات كيك"));
        assert_eq!(parts::event(&details(&message).1.extra), Some((5_000, 0, false)));
        let kept = decode(&found.payload.unwrap()).unwrap();
        assert!(extract_message_secret(&kept).is_some(), "answers are locked with it");
    }

    #[test]
    fn a_poll_made_here_reads_like_one_received() {
        let answers = ["بيتزا".to_owned(), "كشري".to_owned()];
        for most in [0, 1] {
            let message = poll("فين؟", &answers, most, None);
            let found = content(&message).unwrap();
            assert_eq!((found.kind, found.text.as_str()), (Kind::Poll, "فين؟"));
            assert_eq!(details(&message).1.extra, format!("{most}\nبيتزا\nكشري"));
            assert_eq!(extract_message_secret(&message).unwrap().len(), 32);
        }
        let secrets = [0, 0].map(|most| extract_message_secret(&poll("a", &answers, most, None)).unwrap().to_vec());
        assert_ne!(secrets[0], secrets[1]);
    }

    #[test]
    fn a_voice_message_can_answer_another() {
        let ready = Voice { path: "x".into(), seconds: 3, waveform: vec![1, 2] };
        let asked = Quote { remote_id: "7".into(), sender: "1@s.whatsapp.net".into(), sender_name: String::new(), text: "نص السؤال".into() };
        let message = with_context(voice(&ready), Some((&asked, "1@s.whatsapp.net")), &[]);
        let message = decode(&message.encode_to_vec()).unwrap();
        assert_eq!(content(&message).unwrap().kind, Kind::Voice);
        let found = quote(&message, &[]).unwrap();
        assert_eq!((found.remote_id.as_str(), found.text.as_str()), ("7", "نص السؤال"));
    }

    #[test]
    fn a_pinned_message_stays_as_long_as_was_asked() {
        let mut pin = wa::message::PinInChatMessage::default();
        let mut key = wa::MessageKey::default();
        key.id = Some("5".into());
        pin.key = MessageField::some(key);
        pin.r#type = Some(wa::message::pin_in_chat_message::Type::PIN_FOR_ALL);
        let mut message = wa::Message::default();
        message.pin_in_chat_message = MessageField::some(pin);
        message.message_context_info.get_or_insert_default().message_add_on_duration_in_secs = Some(86_400);
        let until = |message: &wa::Message| match change(message, "g@g.us".into(), "me".into(), 1_000) {
            Some(Change::Pin { remote_id, until, .. }) if remote_id == "5" => until,
            _ => panic!("not a pin"),
        };
        assert_eq!(until(&message), 87_400);
        message.pin_in_chat_message.as_option_mut().unwrap().r#type = Some(wa::message::pin_in_chat_message::Type::UNPIN_FOR_ALL);
        assert_eq!(until(&message), 0);
    }

    #[test]
    fn a_photo_to_be_seen_once_shows_no_preview() {
        let ready = Photo { path: "x".into(), caption: String::new(), preview: vec![1, 2], width: 4, height: 3 };
        let mut message = photo(&ready);
        assert_eq!((details(&message).0.is_some(), details(&message).1.once), (true, 0));
        message.image_message.as_option_mut().unwrap().view_once = Some(true);
        assert_eq!((details(&message).0, details(&message).1.once), (None, ONCE));
        let mut context = wa::ContextInfo::default();
        context.expiration = Some(604_800);
        message.set_context_info(context);
        assert_eq!(details(&message).1.lasts, 604_800);
    }

    #[test]
    fn a_status_keeps_its_colour_and_a_reply_names_its_place() {
        let status = text_status("صباح الخير".into(), 0xFF1E_6E4F);
        assert_eq!((content(&status).unwrap().text.as_str(), details(&status).1.tint), ("صباح الخير", 0xFF1E_6E4F));
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "q".into() };
        let reply = as_status_reply(wa::Message::text("a"), &asked, PHONE);
        let context = reply.context_info().unwrap();
        assert_eq!((context.remote_jid.as_deref(), context.stanza_id.as_deref()), (Some("status@broadcast"), Some("9")));
        assert_eq!(quote(&reply, &[]), Some(asked));
    }

    #[test]
    fn a_sticker_keeps_its_sound() {
        let mut sound = wa::message::AudioMessage::default();
        sound.seconds = Some(3);
        sound.direct_path = Some("/v".into());
        let mut message = sticker(false);
        assert!(details(&message).1.seconds == 0 && sticker_sound(&message).is_none());
        message.sticker_message.as_option_mut().unwrap().audio =
            Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(sound)));
        // As it is stored and read again.
        let message = decode(&message.encode_to_vec()).unwrap();
        assert_eq!(details(&message).1.seconds, 3);
        for message in [&message, &sticker_again(&message).unwrap()] {
            let alone = sticker_sound(message).unwrap();
            assert_eq!(alone.audio_message.as_option().unwrap().direct_path.as_deref(), Some("/v"));
        }
    }

    #[test]
    fn a_favourite_from_the_phone_can_be_downloaded() {
        assert_eq!(from_base64("TWlyc2Fs").unwrap(), b"Mirsal");
        assert_eq!((from_base64("TQ==").unwrap(), from_base64("T?")), (b"M".to_vec(), None));
        let mut action = wa::sync_action_value::StickerAction::default();
        (action.media_key, action.direct_path) = (Some(vec![7; 32]), Some("/s".into()));
        let (hash, message) = favorite(&format!("{}=", "A".repeat(43)), &action).unwrap();
        assert_eq!(hash, "00".repeat(32));
        assert_eq!((content(&message).unwrap().kind, details(&message).1.hash), (Kind::Sticker, hash));
        assert!(favorite("TWly", &action).is_none());
    }

    #[test]
    fn a_link_card_survives_with_its_reply() {
        let media = Media { title: "عنوان".into(), detail: "وصف".into(), ..Default::default() };
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "q".into() };
        let message = text_with_card("شوف https://a.co/x.".into(), &media, Some(vec![1]));
        let message = with_context(message, Some((&asked, PHONE)), &[]);
        assert_eq!(message.extended_text_message.as_option().unwrap().matched_text.as_deref(), Some("https://a.co/x"));
        assert_eq!(content(&message).unwrap().text, "شوف https://a.co/x.");
        assert_eq!((details(&message), quote(&message, &[])), ((Some(vec![1]), media), Some(asked)));
    }

    #[test]
    fn a_quote_survives_being_sent_and_read_back() {
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "سؤال".into() };
        let reply = with_context(wa::Message::text("جواب"), Some((&asked, PHONE)), &[]);
        assert_eq!(content(&reply).unwrap().text, "جواب");
        assert_eq!(quote(&reply, &[]), Some(asked.clone()));
        let picture = Photo { path: "x.jpg".into(), caption: "هنا".into(), preview: vec![1], width: 4, height: 3 };
        let reply = with_context(photo(&picture), Some((&asked, PHONE)), &[]);
        assert_eq!((content(&reply).unwrap().text.as_str(), quote(&reply, &[])), ("هنا", Some(asked)));
        assert_eq!(details(&reply), (Some(vec![1]), Media { width: 4, height: 3, ..Default::default() }));
    }

    #[test]
    fn reactions_edits_and_deletions_become_changes() {
        use wa::message::protocol_message::Type;
        let key = || MessageField::some(make(|key: &mut wa::MessageKey| key.id = Some("7".into())));
        let read = |message: &wa::Message| change(message, GROUP.into(), PHONE.into(), 5);
        let reaction = make(|reaction: &mut wa::message::ReactionMessage| {
            reaction.key = key();
            reaction.text = Some("👍".into());
            reaction.sender_timestamp_ms = Some(9_000);
        });
        let reaction = make(|message: &mut wa::Message| message.reaction_message = MessageField::some(reaction));
        let (chat, sender, remote_id) = (GROUP.to_owned(), PHONE.to_owned(), "7".to_owned());
        assert_eq!(
            read(&reaction),
            Some(Change::React { chat: chat.clone(), remote_id: remote_id.clone(), sender: sender.clone(), emoji: "👍".into(), time: 9 })
        );
        let protocol = |kind, edited: Option<wa::Message>| {
            let protocol = make(|protocol: &mut wa::message::ProtocolMessage| {
                protocol.key = key();
                protocol.r#type = Some(kind);
                protocol.edited_message = edited.map(MessageField::some).unwrap_or_default();
            });
            make(|message: &mut wa::Message| message.protocol_message = MessageField::some(protocol))
        };
        assert_eq!(
            read(&protocol(Type::MESSAGE_EDIT, Some(wa::Message::text("new")))),
            Some(Change::Edit { chat: chat.clone(), remote_id: remote_id.clone(), sender: sender.clone(), text: "new".into() })
        );
        assert_eq!(read(&protocol(Type::REVOKE, None)), Some(Change::Revoke { chat, remote_id, sender }));
        assert_eq!(read(&wa::Message::text("hello")), None);
    }

    #[test]
    fn what_people_do_with_a_status_is_kept_with_it() {
        use wa::message::status_notification_message::StatusNotificationType as Type;
        let key = || {
            MessageField::some(make(|key: &mut wa::MessageKey| {
                key.id = Some("7".into());
                key.remote_jid = Some(statuses::CHAT.into());
            }))
        };
        let reaction = make(|reaction: &mut wa::message::ReactionMessage| {
            reaction.key = key();
            reaction.text = Some("💚".into());
        });
        let reaction = make(|message: &mut wa::Message| message.reaction_message = MessageField::some(reaction));
        let (sender, remote_id) = (PHONE.to_owned(), "7".to_owned());
        assert_eq!(
            change(&reaction, PHONE.into(), sender.clone(), 5),
            Some(Change::React { chat: statuses::CHAT.into(), remote_id: remote_id.clone(), sender: sender.clone(), emoji: "💚".into(), time: 5 })
        );
        let notice = |kind| {
            let notice = make(|notice: &mut wa::message::StatusNotificationMessage| {
                notice.original_message_key = key();
                notice.r#type = Some(kind);
            });
            let message = make(|message: &mut wa::Message| message.status_notification_message = MessageField::some(notice));
            assert!(content(&message).is_none(), "not a message of its own");
            change(&message, PHONE.into(), PHONE.into(), 5)
        };
        assert_eq!(notice(Type::STATUS_RESHARE), Some(Change::Reshare { remote_id, sender, time: 5 }));
        assert_eq!(notice(Type::STATUS_ADD_YOURS), None);
    }

    #[test]
    fn people_places_and_videos_sent_from_here_read_back_the_same() {
        let card = |id: u32| Card { name: format!("أ{id}"), number: format!("+20100000000{id}"), jid: format!("20100000000{id}@s.whatsapp.net") };
        for all in [vec![card(1)], vec![card(1), card(2)]] {
            let message = cards(&all);
            assert_eq!(content(&message).unwrap().kind, Kind::Contact);
            assert_eq!(parts::cards(&details(&message).1.extra), all);
        }
        let message = place(30.0444, 31.2357);
        assert_eq!((content(&message).unwrap().kind, details(&message).1.extra.as_str()), (Kind::Location, "30.044400,31.235700"));
        let film = |look| video(&Video { look, path: "x.mp4".into(), caption: String::new(), preview: vec![1], seconds: 3, width: 4, height: 4, size: 9 });
        assert!(film(VideoLook::Gif).video_message.as_option().unwrap().gif_playback == Some(true));
        let round = film(VideoLook::Round);
        assert!(round.ptv_message.is_set() && content(&round).unwrap().kind == Kind::Video && details(&round).1.seconds == 3);
        assert!(super::super::files::kind(&round).is_some() && !super::super::files::is_uploaded(&round));
    }

    #[test]
    fn history_tells_who_read_your_messages() {
        let receipt = make(|receipt: &mut wa::UserReceipt| {
            receipt.user_jid = "966500000000:4@s.whatsapp.net".into();
            receipt.receipt_timestamp = Some(10);
            receipt.read_timestamp = Some(20);
        });
        let with = |id: &str, from_me| {
            let mut item = item(id, from_me, Some(PHONE), wa::Message::text("a"));
            let mut info = item.message.as_option().unwrap().clone();
            info.user_receipt = vec![receipt.clone()];
            item.message = MessageField::some(info);
            item
        };
        let found = history(conversation(GROUP, vec![with("1", true), with("2", false)]), &[]).unwrap();
        assert_eq!(found.receipts, [("1".to_owned(), PHONE.to_owned(), Times { delivered: 10, read: 20, played: 0 })]);
    }

    #[test]
    fn a_forward_is_marked_and_loses_the_reply() {
        let asked = Quote { remote_id: "9".into(), sender: PHONE.into(), sender_name: String::new(), text: "q".into() };
        let copy = as_forward(&with_context(wa::Message::text("نص"), Some((&asked, PHONE)), &[]));
        assert!(copy.is_forwarded());
        assert_eq!((content(&copy).unwrap().text.as_str(), quote(&copy, &[])), ("نص", None));
        assert!(!wa::Message::text("a").is_forwarded());
    }

    #[test]
    fn reactions_and_empty_messages_are_not_messages() {
        let reaction =
            make(|message: &mut wa::Message| message.reaction_message = MessageField::some(Default::default()));
        assert!(content(&reaction).is_none());
        assert!(content(&wa::Message::default()).is_none());
    }

    #[test]
    fn aliases_work_in_either_order_and_ignore_equal_kinds() {
        let (phone, private): (Jid, Jid) = (PHONE.parse().unwrap(), PRIVATE.parse().unwrap());
        let expected = Some((PRIVATE.to_owned(), PHONE.to_owned()));
        assert_eq!(alias(&phone, &private), expected);
        assert_eq!(alias(&private, &phone), expected);
        assert_eq!(alias(&phone, &phone), None);
    }

    #[test]
    fn mute_times_become_seconds() {
        assert_eq!(mute_end(1_700_000_000_000), 1_700_000_000);
        assert_eq!(mute_end(-1), i64::MAX);
    }
}

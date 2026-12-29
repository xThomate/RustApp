//! Turns protocol messages into what the store and interface understand.

use crate::model::{Content, Kind, PollDef, PollOptionDef, Quote, Status, bare};
use crate::store::preview;
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::whatsapp as wa;

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Content(Box<Content>),
    Edit {
        id: String,
        text: String,
    },
    Revoke {
        id: String,
    },
    Reaction {
        id: String,
        emoji: String,
    },
    Timer {
        seconds: u32,
    },
    /// Encrypted; readable only with the poll's own secret.
    Vote {
        poll: String,
        payload: Vec<u8>,
        iv: Vec<u8>,
        ts_ms: i64,
    },
    /// Key exchange and similar traffic with nothing to show.
    Ignore,
}

pub fn parse(message: &wa::Message) -> Parsed {
    // Checked before unwrapping: the wrapper is what carries this flag.
    if message.is_view_once() {
        return notice("View-once message. Open it on your phone.");
    }
    let m = message.get_base_message();

    if let Some(p) = m.protocol_message.as_option() {
        return parse_protocol(p);
    }
    if let Some(r) = m.reaction_message.as_option() {
        return match r.key.as_option().and_then(|k| k.id.clone()) {
            Some(id) => Parsed::Reaction {
                id,
                emoji: r.text.clone().unwrap_or_default(),
            },
            None => Parsed::Ignore,
        };
    }
    if let Some(v) = m.poll_update_message.as_option() {
        let poll = v
            .poll_creation_message_key
            .as_option()
            .and_then(|k| k.id.clone());
        let vote = v.vote.as_option();
        return match (
            poll,
            vote.and_then(|v| v.enc_payload.clone()),
            vote.and_then(|v| v.enc_iv.clone()),
        ) {
            (Some(poll), Some(payload), Some(iv)) => Parsed::Vote {
                poll,
                payload: payload.to_vec(),
                iv: iv.to_vec(),
                ts_ms: v.sender_timestamp_ms.unwrap_or(0),
            },
            _ => Parsed::Ignore,
        };
    }
    match content(m) {
        Some(mut c) => {
            // The secret may sit on the wrapper or on the poll itself.
            if let Some(p) = &mut c.poll {
                p.secret = [message, m]
                    .into_iter()
                    .filter_map(|m| m.message_context_info.as_option())
                    .find_map(|i| i.message_secret.as_ref().map(|s| s.to_vec()))
                    .unwrap_or_default();
            }
            c.quote = quote(m);
            Parsed::Content(Box::new(c))
        }
        None => Parsed::Ignore,
    }
}

fn notice(text: &str) -> Parsed {
    Parsed::Content(Box::new(Content::new(Kind::Notice, text)))
}

fn parse_protocol(p: &wa::message::ProtocolMessage) -> Parsed {
    use wa::message::protocol_message::Type;
    let id = p.key.as_option().and_then(|k| k.id.clone());
    match (p.r#type, id) {
        (Some(Type::REVOKE), Some(id)) => Parsed::Revoke { id },
        (Some(Type::MESSAGE_EDIT), Some(id)) => p
            .edited_message
            .as_option()
            .and_then(|m| content(m.get_base_message()))
            .map_or(Parsed::Ignore, |c| Parsed::Edit { id, text: c.text }),
        (Some(Type::EPHEMERAL_SETTING), _) => Parsed::Timer {
            seconds: p.ephemeral_expiration.unwrap_or(0),
        },
        _ => Parsed::Ignore,
    }
}

fn content(m: &wa::Message) -> Option<Content> {
    if let Some(t) = m.text_content().filter(|t| !t.is_empty()) {
        return Some(Content::new(Kind::Text, t));
    }
    let media = |kind, caption: &Option<String>, mime: &Option<String>, size, thumb: &Option<_>| {
        let mut c = Content::new(kind, caption.clone().unwrap_or_default());
        c.mime = mime.clone();
        c.size = size;
        c.thumb = Option::<Vec<u8>>::clone(thumb).filter(|t| !t.is_empty());
        c
    };
    if let Some(i) = m.image_message.as_option() {
        return Some(media(
            Kind::Image,
            &i.caption,
            &i.mimetype,
            i.file_length,
            &i.jpeg_thumbnail,
        ));
    }
    if let Some(v) = m.video_message.as_option() {
        return Some(media(
            if v.gif_playback == Some(true) {
                Kind::Gif
            } else {
                Kind::Video
            },
            &v.caption,
            &v.mimetype,
            v.file_length,
            &v.jpeg_thumbnail,
        ));
    }
    if let Some(a) = m.audio_message.as_option() {
        let mut c = media(Kind::Audio, &None, &a.mimetype, a.file_length, &None);
        if let Some(s) = a.seconds {
            let what = if a.ptt == Some(true) {
                "Voice message"
            } else {
                "Audio"
            };
            c.file_name = Some(format!("{what}, {}:{:02}", s / 60, s % 60));
        }
        return Some(c);
    }
    if let Some(d) = m.document_message.as_option() {
        let mut c = media(
            Kind::Document,
            &d.caption,
            &d.mimetype,
            d.file_length,
            &d.jpeg_thumbnail,
        );
        c.file_name = d.file_name.clone().or_else(|| d.title.clone());
        return Some(c);
    }
    if let Some(s) = m.sticker_message.as_option() {
        return Some(media(
            Kind::Sticker,
            &None,
            &s.mimetype,
            s.file_length,
            &s.png_thumbnail,
        ));
    }
    if let Some(p) = poll(m) {
        return Some(p);
    }
    let label = if let Some(l) = m.location_message.as_option() {
        match (l.degrees_latitude, l.degrees_longitude) {
            (Some(lat), Some(lon)) => format!(
                "Location: https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=16/{lat}/{lon}"
            ),
            _ => "Location".into(),
        }
    } else if m.live_location_message.is_set() {
        "Live location. Open it on your phone.".into()
    } else if let Some(c) = m.contact_message.as_option() {
        format!(
            "Contact: {}",
            c.display_name.as_deref().unwrap_or("unnamed")
        )
    } else if m.contacts_array_message.is_set() {
        "Several contacts. Open them on your phone.".into()
    } else {
        return None;
    };
    Some(Content::new(Kind::Notice, label))
}

fn poll(m: &wa::Message) -> Option<Content> {
    let p = [
        &m.poll_creation_message,
        &m.poll_creation_message_v2,
        &m.poll_creation_message_v3,
        &m.poll_creation_message_v5,
        &m.poll_creation_message_v6,
    ]
    .into_iter()
    .find_map(|p| p.as_option())?;
    let mut c = Content::new(Kind::Poll, p.name.clone().unwrap_or_default());
    c.poll = Some(PollDef {
        options: p
            .options
            .iter()
            .filter_map(|o| o.option_name.as_deref())
            .map(poll_option)
            .collect(),
        selectable: p.selectable_options_count.unwrap_or(0),
        secret: Vec::new(),
        hide_names: p.hide_participant_name.unwrap_or(false),
        ends_at: p.end_time.filter(|t| *t > 0).map(super::ingest::seconds),
    });
    Some(c)
}

pub fn poll_option(name: &str) -> PollOptionDef {
    PollOptionDef {
        name: name.to_owned(),
        hash: whatsapp_rust::wacore::poll::compute_option_hash(name).to_vec(),
    }
}

fn quote(m: &wa::Message) -> Option<Quote> {
    let ctx = m.context_info()?;
    let quoted = ctx.quoted_message.as_option()?;
    let text = match content(quoted.get_base_message()) {
        Some(c) => preview(c.kind, &c.text, c.file_name.as_deref(), false),
        None => "Message".into(),
    };
    Some(Quote {
        id: ctx.stanza_id.clone()?,
        sender: ctx.participant.as_deref().map(bare).unwrap_or_default(),
        text,
    })
}

/// `@123` mentions are sent as bare numbers; swap in names we know.
pub fn name_mentions(
    message: &wa::Message,
    text: &str,
    name: impl Fn(&str) -> Option<String>,
) -> String {
    let mut text = text.to_owned();
    let Some(ctx) = message.context_info() else {
        return text;
    };
    for jid in &ctx.mentioned_jid {
        let user = jid.split(['@', ':']).next().unwrap_or_default();
        if user.is_empty() {
            continue;
        }
        if let Some(n) = name(jid) {
            text = text.replace(&format!("@{user}"), &format!("@{n}"));
        }
    }
    text
}

/// Delivery state as recorded by the phone.
pub fn history_status(status: Option<wa::web_message_info::Status>) -> Status {
    use wa::web_message_info::Status as Wire;
    match status {
        Some(Wire::ERROR) => Status::Failed,
        Some(Wire::DELIVERY_ACK) => Status::Delivered,
        Some(Wire::READ | Wire::PLAYED) => Status::Read,
        _ => Status::Sent,
    }
}

/// Whether a stored message is a GIF; version 0.2 saved those as videos.
pub struct VoiceInfo {
    pub seconds: u32,
    /// Heights from 0 to 100; may be empty.
    pub bars: Vec<u8>,
    pub recorded: bool,
}

/// What is needed to draw a sound we can play ourselves.
pub fn voice(raw: &[u8]) -> Option<VoiceInfo> {
    let m = wa::Message::decode_from_slice(raw).ok()?;
    let a = m.get_base_message().audio_message.as_option()?;
    a.mimetype
        .as_deref()
        .is_some_and(|t| t.starts_with("audio/ogg"))
        .then(|| VoiceInfo {
            seconds: a.seconds.unwrap_or(0),
            bars: a.waveform.clone().unwrap_or_default().to_vec(),
            recorded: a.ptt == Some(true),
        })
}

pub fn is_gif(raw: &[u8]) -> bool {
    wa::Message::decode_from_slice(raw).is_ok_and(|m| {
        let v = m.get_base_message().video_message.as_option();
        v.is_some_and(|v| v.gif_playback == Some(true))
    })
}

/// The media descriptor inside a stored message, ready to download.
pub fn downloadable(m: &wa::Message) -> Option<&dyn whatsapp_rust::wacore::download::Downloadable> {
    let m = m.get_base_message();
    if let Some(x) = m.image_message.as_option() {
        return Some(x);
    }
    if let Some(x) = m.video_message.as_option() {
        return Some(x);
    }
    if let Some(x) = m.audio_message.as_option() {
        return Some(x);
    }
    if let Some(x) = m.document_message.as_option() {
        return Some(x);
    }
    if let Some(x) = m.sticker_message.as_option() {
        return Some(x);
    }
    None
}

/// File extension for a downloaded file. Taken from a fixed list, never from
/// the sender, so opening it cannot launch a program.
pub fn extension(kind: Kind, mime: Option<&str>) -> &'static str {
    let mime = mime.unwrap_or("").split(';').next().unwrap_or("").trim();
    match (kind, mime) {
        (Kind::Image, "image/png") => "png",
        (Kind::Image, "image/webp") | (Kind::Sticker, _) => "webp",
        (Kind::Image, "image/gif") => "gif",
        (Kind::Image, _) => "jpg",
        (Kind::Video, "video/webm") => "webm",
        (Kind::Video, "video/3gpp") => "3gp",
        (Kind::Video | Kind::Gif, _) => "mp4",
        (Kind::Audio, "audio/mpeg") => "mp3",
        (Kind::Audio, "audio/mp4" | "audio/aac") => "m4a",
        (Kind::Audio, _) => "ogg",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::protobuf::MessageField;

    fn key(id: &str) -> MessageField<wa::MessageKey> {
        let mut k = wa::MessageKey::default();
        k.id = Some(id.into());
        MessageField::some(k)
    }

    fn body(p: Parsed) -> Content {
        match p {
            Parsed::Content(c) => *c,
            other => panic!("expected content, got {other:?}"),
        }
    }

    fn image(view_once: bool) -> wa::Message {
        let mut i = wa::message::ImageMessage::default();
        i.caption = Some("sunset".into());
        i.jpeg_thumbnail = Some(vec![1, 2]);
        i.view_once = Some(view_once);
        let mut m = wa::Message::default();
        m.image_message = MessageField::some(i);
        m
    }

    #[test]
    fn plain_and_wrapped_text() {
        let m = wa::Message::text("hi");
        assert_eq!(body(parse(&m)).text, "hi");
        let mut wrap = wa::message::FutureProofMessage::default();
        wrap.message = MessageField::some(m);
        let mut outer = wa::Message::default();
        outer.ephemeral_message = MessageField::some(wrap);
        assert_eq!(body(parse(&outer)).text, "hi");
    }

    #[test]
    fn image_keeps_caption_and_thumbnail() {
        let c = body(parse(&image(false)));
        assert_eq!((c.kind, c.text.as_str()), (Kind::Image, "sunset"));
        assert_eq!(c.thumb, Some(vec![1, 2]));
    }

    #[test]
    fn view_once_media_is_never_exposed() {
        let c = body(parse(&image(true)));
        assert_eq!(c.kind, Kind::Notice);
        assert!(c.thumb.is_none() && !c.text.contains("sunset"));
    }

    #[test]
    fn reply_carries_its_quote() {
        let mut ctx = wa::ContextInfo::default();
        ctx.stanza_id = Some("Q".into());
        ctx.participant = Some("1:3@lid".into());
        ctx.quoted_message = MessageField::some(image(false));
        let q = body(parse(&wa::Message::text_with_context("ok", ctx)))
            .quote
            .unwrap();
        assert_eq!(
            (q.id.as_str(), q.sender.as_str(), q.text.as_str()),
            ("Q", "1@lid", "Photo: sunset")
        );
    }

    #[test]
    fn control_messages() {
        use wa::message::protocol_message::Type;
        let mut p = wa::message::ProtocolMessage::default();
        p.key = key("X");
        p.r#type = Some(Type::REVOKE);
        let mut m = wa::Message::default();
        m.protocol_message = MessageField::some(p.clone());
        assert_eq!(parse(&m), Parsed::Revoke { id: "X".into() });

        p.r#type = Some(Type::MESSAGE_EDIT);
        p.edited_message = MessageField::some(wa::Message::text("new"));
        m.protocol_message = MessageField::some(p);
        assert_eq!(
            parse(&m),
            Parsed::Edit {
                id: "X".into(),
                text: "new".into()
            }
        );

        let mut r = wa::message::ReactionMessage::default();
        r.key = key("X");
        r.text = Some("👍".into());
        let mut m = wa::Message::default();
        m.reaction_message = MessageField::some(r);
        assert_eq!(
            parse(&m),
            Parsed::Reaction {
                id: "X".into(),
                emoji: "👍".into()
            }
        );
        assert_eq!(parse(&wa::Message::default()), Parsed::Ignore);
    }

    #[test]
    fn poll_keeps_options_and_secret() {
        let mut p = wa::message::PollCreationMessage::default();
        p.name = Some("Lunch?".into());
        p.selectable_options_count = Some(1);
        for n in ["Soup", "Pasta"] {
            let mut o = wa::message::poll_creation_message::Option::default();
            o.option_name = Some(n.into());
            p.options.push(o);
        }
        let mut m = wa::Message::default();
        m.poll_creation_message_v3 = MessageField::some(p);
        let mut info = wa::MessageContextInfo::default();
        info.message_secret = Some([9u8; 32].to_vec());
        m.message_context_info = MessageField::some(info);
        let c = body(parse(&m));
        assert_eq!((c.kind, c.text.as_str()), (Kind::Poll, "Lunch?"));
        let p = c.poll.unwrap();
        assert_eq!(
            (p.options.len(), p.selectable, p.secret),
            (2, 1, vec![9; 32])
        );
        assert_eq!(p.options[0].hash.len(), 32);
    }

    #[test]
    fn mentions_use_known_names() {
        let mut ctx = wa::ContextInfo::default();
        ctx.mentioned_jid = vec!["55@lid".into(), "66@lid".into()];
        let m = wa::Message::text_with_context("@55 meet @66", ctx);
        let named = name_mentions(&m, "@55 meet @66", |j| {
            (j == "55@lid").then(|| "Ana".to_string())
        });
        assert_eq!(named, "@Ana meet @66");
    }

    #[test]
    fn extensions_ignore_hostile_types() {
        assert_eq!(extension(Kind::Image, Some("application/x-desktop")), "jpg");
        assert_eq!(
            extension(Kind::Audio, Some("audio/ogg; codecs=opus")),
            "ogg"
        );
        assert_eq!(extension(Kind::Document, Some("text/x-sh")), "bin");
    }
}

//! `--demo`: made-up chats and a pretend connection, for trying the interface
//! without an account. Nothing is sent anywhere.

use crate::backend::calls::{Info, Stage};
use crate::backend::{Command, Event, Notice, Paths, Shared};
use crate::model::*;
use crate::store::{Store, now};
use anyhow::Result;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const ANA: &str = "447700900101@s.whatsapp.net";
const BEN: &str = "447700900102@s.whatsapp.net";
const CARA: &str = "447700900103@s.whatsapp.net";
const HIKE: &str = "1200000001@g.us";
const MUM: &str = "447700900104@s.whatsapp.net";
const DANA: &str = "447700900105@s.whatsapp.net";
const LUIS: &str = "447700900106@s.whatsapp.net";
const BOOKS: &str = "1200000002@g.us";

/// A sunset between two colours, as a stand-in for a photo of a face.
fn hills(top: u32, bottom: u32) -> Result<Vec<u8>> {
    let part = |c: u32, shift: u32| ((c >> shift) & 255) as f32;
    let img = image::RgbImage::from_fn(192, 192, |x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let hill = 125.0 + 14.0 * (fx / 30.0).sin() + 9.0 * (fx / 13.0 + 1.0).sin();
        let sun = (fx - 118.0).hypot(fy - 82.0) < 26.0;
        let k = if fy > hill { 1.0 } else { fy / 260.0 };
        image::Rgb([16, 8, 0].map(|s| {
            let c = part(top, s) + (part(bottom, s) - part(top, s)) * k;
            (if sun && fy <= hill { c + 70.0 } else { c }).min(255.0) as u8
        }))
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

fn msg(chat: &str, id: &str, sender: &str, ts: i64, content: Content) -> Message {
    Message {
        chat: chat.into(),
        id: id.into(),
        sender: sender.into(),
        raw_chat: chat.into(),
        raw_sender: sender.into(),
        from_me: sender.is_empty(),
        ts,
        content,
        status: Status::Read,
        edited: false,
        deleted: false,
        media_path: None,
        raw: vec![],
        expires_at: None,
    }
}

fn picture(paths: &Paths) -> Result<String> {
    let img = image::RgbImage::from_fn(640, 420, |x, y| {
        let hill = 250.0 + 60.0 * (x as f32 / 90.0).sin() + 25.0 * (x as f32 / 31.0).cos();
        if y as f32 > hill + 60.0 {
            image::Rgb([38, 84, 70])
        } else if y as f32 > hill {
            image::Rgb([72, 128, 104])
        } else {
            image::Rgb([
                250 - (y / 4) as u8,
                190 - (y / 6) as u8,
                140 + (y / 5) as u8,
            ])
        }
    });
    let path = paths.media().join("demo.png");
    img.save(&path)?;
    Ok(path.to_string_lossy().into_owned())
}

fn poll(question: &str, options: &[String]) -> Content {
    let mut c = Content::new(Kind::Poll, question);
    c.poll = Some(PollDef {
        options: options
            .iter()
            .map(|o| crate::backend::convert::poll_option(o))
            .collect(),
        selectable: 1,
        secret: vec![1; 32],
        ..Default::default()
    });
    c
}

pub fn seed(paths: &Paths, s: &Store) -> Result<()> {
    let t = now();
    for (jid, name) in [
        (ANA, "Ana Lopes"),
        (BEN, "Ben Carter"),
        (CARA, "Cara Singh"),
    ] {
        s.set_full_name(jid, name)?;
    }
    let text = |s: &str| Content::new(Kind::Text, s);
    s.insert(&msg(
        ANA,
        "a1",
        ANA,
        t - 90_000,
        text("Did you book the train for Friday?"),
    ))?;
    s.insert(&msg(
        ANA,
        "a2",
        "",
        t - 89_000,
        text("Yes, 08:12 from platform 4"),
    ))?;
    let mut reply =
        text("Perfect. Here is the route: https://www.openstreetmap.org/#map=12/54.45/-3.08");
    reply.quote = Some(Quote {
        id: "a2".into(),
        sender: String::new(),
        text: "Yes, 08:12 from platform 4".into(),
    });
    s.insert(&msg(ANA, "a3", ANA, t - 3_000, reply))?;
    let mut photo = msg(
        ANA,
        "a4",
        ANA,
        t - 2_900,
        Content::new(Kind::Image, "View from last year"),
    );
    photo.media_path = Some(picture(paths)?);
    s.insert(&photo)?;
    s.react(ANA, "a4", "", "❤️")?;
    let mut pdf = Content::new(Kind::Document, "");
    pdf.file_name = Some("tickets-friday.pdf".into());
    pdf.size = Some(182_400);
    s.insert(&msg(ANA, "a5", "", t - 1_200, pdf))?;
    let mut last = msg(
        ANA,
        "a6",
        "",
        t - 300,
        text("Both tickets are in there.\nSee you at 8 👋"),
    );
    last.status = Status::Delivered;
    s.insert(&last)?;
    let mut failed = msg(ANA, "a7", "", t - 200, text("I can bring coffee"));
    failed.status = Status::Failed;
    s.insert(&failed)?;

    s.ensure_chat(HIKE)?;
    s.set_chat_name(HIKE, "Saturday hike")?;
    s.insert(&msg(
        HIKE,
        "h1",
        BEN,
        t - 7_000,
        text("Weather looks good all day"),
    ))?;
    s.insert(&msg(
        HIKE,
        "h2",
        CARA,
        t - 6_900,
        text("Great, I am bringing the map"),
    ))?;
    s.insert(&msg(HIKE, "h3", CARA, t - 6_800, text("And too much cake")))?;
    s.react(HIKE, "h3", BEN, "😂")?;
    s.react(HIKE, "h3", ANA, "😂")?;
    let names = ["The lake path", "Up the ridge", "Forest loop"].map(String::from);
    s.insert(&msg(
        HIKE,
        "h4",
        BEN,
        t - 6_500,
        poll("Which route?", &names),
    ))?;
    let hash = |i: usize| crate::backend::convert::poll_option(&names[i]).hash;
    s.set_vote(HIKE, "h4", BEN, 1, &[hash(1)])?;
    s.set_vote(HIKE, "h4", CARA, 1, &[hash(1)])?;
    s.set_vote(HIKE, "h4", ANA, 1, &[hash(0)])?;
    s.set_vote(HIKE, "h4", "", 1, &[hash(1)])?;
    s.insert(&msg(HIKE, "h5", "", t - 6_400, text("Ridge for me")))?;
    // A bouncing ball, once as a GIF and once as a sticker.
    let mut gif = Vec::new();
    let mut frames = image::codecs::gif::GifEncoder::new(&mut gif);
    for i in 0..16u32 {
        let y = 110 - (i.abs_diff(8) * i.abs_diff(8)) as i32;
        let img = image::RgbaImage::from_fn(240, 160, |x, py| {
            let (dx, dy) = (x as i32 - 120, py as i32 - (150 - y));
            if dx * dx + dy * dy < 400 {
                [255, 196, 84, 255].into()
            } else {
                [36, 62 + (py / 3) as u8, 110, 255].into()
            }
        });
        let delay = image::Delay::from_numer_denom_ms(60, 1);
        frames.encode_frame(image::Frame::from_parts(img, 0, 0, delay))?;
    }
    drop(frames);
    let add = |id: &str, kind, mime: &str, bytes: &[u8], thumb, ago| -> Result<()> {
        let ext = crate::backend::convert::extension(kind, Some(mime));
        let path = paths.media().join(format!("{id}.{ext}"));
        std::fs::write(&path, bytes)?;
        let mut m = msg(ANA, id, ANA, t - ago, Content::new(kind, ""));
        m.content.mime = Some(mime.into());
        m.content.size = Some(bytes.len() as u64);
        m.content.thumb = thumb;
        m.media_path = Some(path.to_string_lossy().into_owned());
        s.insert(&m)?;
        Ok(())
    };
    if let Some(v) = crate::clip::from_gif(&gif)? {
        let thumb = crate::backend::media::thumb(&v.first)?;
        add("g1", Kind::Gif, "video/mp4", &v.mp4, Some(thumb), 40)?;
    }
    let ball = image::RgbaImage::from_fn(200, 200, |x, y| {
        let (dx, dy) = (x as i32 - 100, y as i32 - 100);
        match dx * dx + dy * dy {
            d if d > 9000 => [0, 0, 0, 0].into(),
            _ if dy > 25 && dy < 40 && dx.abs() < 45 => [60, 40, 20, 255].into(),
            _ if (dx.abs() - 32).pow(2) + (dy + 22).pow(2) < 110 => [60, 40, 20, 255].into(),
            _ => [255, 204, 77, 255].into(),
        }
    });
    let mut png = Vec::new();
    ball.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    let sticker = crate::clip::sticker(&png)?;
    add("s1", Kind::Sticker, "image/webp", &sticker.webp, None, 20)?;
    // A voice message: a few hummed syllables.
    let mut hum: Vec<i16> = Vec::new();
    for (freq, volume) in [
        (180.0, 7e3),
        (220.0, 1.1e4),
        (0.0, 0.0),
        (200.0, 9e3),
        (160.0, 5e3),
    ] {
        hum.extend((0..22_000).map(|i| {
            let t = i as f32 / 16_000.0;
            let swell = (t * 9.0).sin().abs();
            ((t * freq * std::f32::consts::TAU).sin() * volume * swell) as i16
        }));
    }
    {
        use crate::backend::voice;
        use whatsapp_rust::prelude::*;
        use whatsapp_rust::protobuf::MessageField;
        use whatsapp_rust::waproto::whatsapp as wa;
        let mut a = wa::message::AudioMessage::default();
        a.mimetype = Some(voice::MIME.into());
        a.seconds = Some(voice::seconds(&hum));
        a.waveform = Some(voice::waveform(&hum));
        a.ptt = Some(true);
        let mut m = wa::Message::default();
        m.audio_message = MessageField::some(a);
        let path = paths.media().join("v1.ogg");
        std::fs::write(&path, voice::encode(&hum)?)?;
        let mut c = Content::new(Kind::Audio, "");
        c.mime = Some(voice::MIME.into());
        let mut v = msg(ANA, "v1", ANA, t - 2_000, c);
        v.media_path = Some(path.to_string_lossy().into_owned());
        v.raw = m.encode_to_vec();
        s.insert(&v)?;
    }
    let face = paths.avatars().join("ana.png");
    let bytes = std::fs::read(picture(paths)?)?;
    std::fs::write(&face, crate::backend::media::avatar(&bytes)?)?;
    s.set_avatar(ANA, "1", &face.to_string_lossy())?;
    s.set_unread(HIKE, 3)?;
    s.set_pinned(HIKE, true)?;

    // More chats, so that the list and the folders have something to show.
    let short = [
        (
            MUM,
            "Mum",
            "Call me when you land ❤️",
            5_400,
            0xe8a87c,
            0x85305a,
        ),
        (
            DANA,
            "Dana Kim",
            "The new build is faster 🚀",
            9_800,
            0x43c6ac,
            0x191654,
        ),
        (
            LUIS,
            "Luis Ortega",
            "Thanks, see you Monday",
            30_000,
            0xf7b733,
            0xb5341c,
        ),
    ];
    for (jid, name, last, ago, top, bottom) in short {
        s.set_full_name(jid, name)?;
        s.insert(&msg(jid, "x1", jid, t - ago, text(last)))?;
        let face = paths.avatars().join(format!("{name}.png"));
        std::fs::write(&face, crate::backend::media::avatar(&hills(top, bottom)?)?)?;
        s.set_avatar(jid, "1", &face.to_string_lossy())?;
    }
    s.set_unread(DANA, 1)?;
    s.ensure_chat(BOOKS)?;
    s.set_chat_name(BOOKS, "Book club")?;
    s.insert(&msg(
        BOOKS,
        "k1",
        LUIS,
        t - 60_000,
        text("Chapter 7 by Thursday?"),
    ))?;
    std::fs::write(
        paths.own(),
        format!("folder=Family|{MUM}|{ANA}\nfolder=Work|{DANA}|{LUIS}\n"),
    )?;

    let mut gone = msg(BEN, "b1", BEN, t - 200_000, text(""));
    gone.deleted = true;
    s.insert(&gone)?;
    s.set_muted_until(BEN, i64::MAX)?;
    s.insert(&msg(CARA, "c1", CARA, t - 900_000, text("Old thread")))?;
    s.set_archived(CARA, true)?;
    s.set_meta("account", "447700900100@s.whatsapp.net")
}

pub fn spawn(
    paths: Paths,
    pairing: bool,
) -> Result<(UnboundedSender<Command>, UnboundedReceiver<Event>)> {
    let store = Store::open(&paths.messages())?;
    seed(&paths, &store)?;
    let store = Shared::new(store);
    let (cmd, rx) = unbounded_channel();
    let (tx, events) = unbounded_channel();
    if pairing {
        tx.send(Event::Qr("demo code, not a real login".into()))?;
    } else {
        tx.send(Event::Resuming)?;
        tx.send(Event::Online {
            name: "Demo user".into(),
        })?;
        tx.send(Event::Presence {
            chat: ANA.into(),
            online: true,
            seen: None,
        })?;
    }
    std::thread::spawn(move || {
        if let Err(e) = answer(&store, rx, &tx) {
            let _ = tx.send(Event::Error(format!("{e:#}")));
        }
        let _ = tx.send(Event::Stopped);
    });
    Ok((cmd, events))
}

fn answer(
    store: &Shared,
    mut rx: UnboundedReceiver<Command>,
    tx: &UnboundedSender<Event>,
) -> Result<()> {
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    let mut n = 0;
    let mut call: Option<Info> = None;
    while let Some(c) = rx.blocking_recv() {
        match c {
            Command::Quit => break,
            Command::SendText {
                chat,
                text,
                reply_to,
            } => {
                n += 1;
                let id = format!("demo{n}");
                let mut content = Content::new(Kind::Text, text.clone());
                store.with(|s| {
                    if let Some(q) = reply_to {
                        content.quote = s.message(&chat, &q)?.map(|m| Quote {
                            id: m.id,
                            sender: m.sender,
                            text: m.content.text,
                        });
                    }
                    let mut m = msg(&chat, &id, "", now(), content);
                    m.status = Status::Pending;
                    s.insert(&m)
                })?;
                for status in [Status::Sent, Status::Delivered, Status::Read] {
                    tx.send(Event::Changed(chat.clone()))?;
                    pause(300);
                    store.with(|s| s.raise_status(&chat, &id, status))?;
                }
                tx.send(Event::Changed(chat.clone()))?;
                if !is_group(&chat) {
                    let who = store.with(|s| s.contact_name(&chat))?;
                    tx.send(Event::Typing {
                        chat: chat.clone(),
                        who: who.clone(),
                        active: true,
                    })?;
                    pause(1200);
                    let body = format!("You said: {text}");
                    store.with(|s| {
                        s.insert(&msg(
                            &chat,
                            &format!("{id}r"),
                            &chat,
                            now(),
                            Content::new(Kind::Text, body.as_str()),
                        ))?;
                        s.add_unread(&chat)
                    })?;
                    tx.send(Event::Notify(Notice {
                        chat: chat.clone(),
                        title: who,
                        body,
                    }))?;
                    tx.send(Event::Changed(chat))?;
                }
            }
            Command::Edit { chat, id, text } => {
                store.with(|s| s.edit(&chat, &id, "", &text))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::Delete { chat, id } => {
                store.with(|s| s.revoke(&chat, &id, ""))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::React { chat, id, emoji } => {
                store.with(|s| s.react(&chat, &id, "", &emoji))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::Retry { chat, id } => {
                store.with(|s| {
                    s.set_pending(&chat, &id)?;
                    s.raise_status(&chat, &id, Status::Sent)
                })?;
                tx.send(Event::Changed(chat))?;
            }
            Command::MarkRead(chat, _) => {
                store.with(|s| s.set_unread(&chat, 0))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::Download { chat, id } => tx.send(Event::MediaFailed { chat, id })?,
            Command::PairWithPhone(_) => tx.send(Event::PairCode("DEMOCODE".into()))?,
            Command::Vote { chat, id, options } => {
                let hashes: Vec<_> = options
                    .iter()
                    .map(|o| crate::backend::convert::poll_option(o).hash)
                    .collect();
                store.with(|s| s.set_vote(&chat, &id, "", now() * 1000, &hashes))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::CreatePoll {
                chat,
                question,
                options,
                multiple,
            } => {
                n += 1;
                let mut m = msg(
                    &chat,
                    &format!("demo{n}"),
                    "",
                    now(),
                    poll(&question, &options),
                );
                if multiple {
                    m.content.poll.get_or_insert_default().selectable = 0;
                }
                store.with(|s| s.insert(&m))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::Call(chat) => {
                let name = store.with(|s| s.contact_name(&chat))?;
                call = Some(Info {
                    chat,
                    name,
                    stage: Stage::Dialing,
                    muted: false,
                });
                tx.send(Event::Call(call.clone()))?;
                pause(1500);
                if let Some(c) = &mut call {
                    c.stage = Stage::Active(now());
                }
                tx.send(Event::Call(call.clone()))?;
            }
            Command::Mute(on) => {
                if let Some(c) = &mut call {
                    c.muted = on;
                }
                tx.send(Event::Call(call.clone()))?;
            }
            Command::Answer | Command::HangUp => {
                call = None;
                tx.send(Event::Call(None))?;
            }
            Command::Pin(chat, on) => {
                store.with(|s| s.set_pinned(&chat, on))?;
                tx.send(Event::ChatsChanged)?;
            }
            Command::Archive(chat, on) => {
                store.with(|s| s.set_archived(&chat, on))?;
                tx.send(Event::ChatsChanged)?;
            }
            Command::Silence(chat, until) => {
                store.with(|s| s.set_muted_until(&chat, until))?;
                tx.send(Event::ChatsChanged)?;
            }
            Command::MarkUnread(chat) => {
                store.with(|s| s.set_unread(&chat, 1))?;
                tx.send(Event::ChatsChanged)?;
            }
            Command::Schedule { chat, text, at } => {
                store.with(|s| s.schedule(&chat, &text, at))?;
                tx.send(Event::Changed(chat))?;
            }
            Command::Unschedule(id) | Command::SendScheduled(id) => {
                if let Some(l) = store.with(|s| s.unschedule(id))? {
                    tx.send(Event::Changed(l.chat))?;
                }
            }
            Command::Forward { chat, id, to } => {
                n += 1;
                store.with(|s| {
                    if let Some(m) = s.message(&chat, &id)? {
                        let mut copy = msg(&to, &format!("demo{n}"), "", now(), m.content);
                        copy.media_path = m.media_path;
                        s.insert(&copy)?;
                    }
                    Ok(())
                })?;
                tx.send(Event::Changed(to))?;
            }
            Command::Lookup(number) => tx.send(Event::Found(Chat {
                jid: format!("{number}@s.whatsapp.net"),
                name: format!("+{number}"),
                ..Default::default()
            }))?,
            Command::Record
            | Command::Recorded(_)
            | Command::Play { .. }
            | Command::Recover { .. }
            | Command::SendFile { .. }
            | Command::LoadOlder(_)
            | Command::Logout => {
                tx.send(Event::Error("Not available in the demo.".into()))?;
            }
            Command::Avatars(_)
            | Command::StopPlaying
            | Command::Reconnect
            | Command::Watch(_)
            | Command::Typing { .. }
            | Command::Active(_) => {}
        }
    }
    Ok(())
}

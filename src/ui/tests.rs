use super::*;
use crate::backend::calls::Stage;
use iced_test::simulator;
use tokio::sync::mpsc::unbounded_channel;

const ANA: &str = "447700900101@s.whatsapp.net";
const BEN: &str = "447700900102@s.whatsapp.net";
const HIKE: &str = "1200000001@g.us";

struct Rig {
    app: App,
    sent: UnboundedReceiver<Command>,
    _dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::create(dir.path().to_owned()).unwrap();
    let store = Store::open(&paths.messages()).unwrap();
    crate::demo::seed(&paths, &store).unwrap();
    let (tx, sent) = unbounded_channel();
    let mut app = App::idle(paths, tx).unwrap();
    let _ = app.update(Msg::Backend(Event::Online { name: "Me".into() }));
    let mut r = Rig {
        app,
        sent,
        _dir: dir,
    };
    r.take();
    r
}

impl Rig {
    fn take(&mut self) -> Vec<Command> {
        std::iter::from_fn(|| self.sent.try_recv().ok()).collect()
    }

    fn go(&mut self, m: Msg) {
        let _ = self.app.update(m);
    }

    /// Click the widget showing `label` and handle what it produces.
    fn click(&mut self, label: &str) {
        // Tall enough for the settings page to need no scrolling.
        let size = iced::Size::new(1080.0, 2400.0);
        let mut ui = iced_test::Simulator::with_size(Default::default(), size, self.app.view());
        ui.click(label)
            .unwrap_or_else(|e| panic!("no {label:?}: {e:?}"));
        let out: Vec<Msg> = ui.into_messages().collect();
        for m in out {
            self.go(m);
        }
    }

    fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            self.go(Msg::Compose(text_editor::Action::Edit(
                text_editor::Edit::Insert(c),
            )));
        }
    }
}

#[test]
fn opening_a_chat_marks_it_read_and_sending_uses_it() {
    let mut r = rig();
    r.click("Saturday hike");
    assert!(
        r.take()
            .iter()
            .any(|c| matches!(c, Command::MarkRead(j, true) if j == HIKE))
    );
    r.type_text("hello");
    r.go(Msg::Send);
    let sent = r.take();
    assert!(matches!(
        sent.last(),
        Some(Command::SendText { chat, text, reply_to: None }) if chat == HIKE && text == "hello"
    ));
    assert!(r.app.composer.text().trim().is_empty());
}

#[test]
fn unfocused_window_does_not_send_read_receipts() {
    let mut r = rig();
    r.go(Msg::Focus(false));
    r.go(Msg::Open(HIKE.into()));
    assert!(!r.take().iter().any(|c| matches!(c, Command::MarkRead(..))));
    r.go(Msg::Focus(true));
    assert!(r.take().iter().any(|c| matches!(c, Command::MarkRead(..))));
}

#[test]
fn blank_text_is_not_sent() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.type_text("   ");
    r.take();
    r.go(Msg::Send);
    assert!(r.take().is_empty());
}

#[test]
fn reply_and_edit_reach_the_right_message() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.go(Msg::Reply("a3".into()));
    r.type_text("ok");
    r.go(Msg::Send);
    assert!(
        r.take()
            .iter()
            .any(|c| matches!(c, Command::SendText { reply_to: Some(id), .. } if id == "a3"))
    );
    r.go(Msg::Edit("a6".into()));
    r.type_text("!");
    r.go(Msg::Send);
    assert!(r.take().iter().any(
        |c| matches!(c, Command::Edit { id, text, .. } if id == "a6" && text.ends_with("👋!"))
    ));
}

#[test]
fn drafts_stay_with_their_chat() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.type_text("later");
    r.go(Msg::Open(HIKE.into()));
    assert!(r.app.composer.text().trim().is_empty());
    r.go(Msg::Open(ANA.into()));
    assert_eq!(r.app.composer.text().trim(), "later");
}

#[test]
fn search_finds_messages_and_jumps_to_them() {
    let mut r = rig();
    r.go(Msg::Search("PLATFORM".into()));
    assert_eq!(r.app.hits.len(), 1);
    r.go(Msg::OpenAt(ANA.into(), "a2".into()));
    assert_eq!(r.app.highlight.as_deref(), Some("a2"));
    assert!(r.app.row("a2").is_some());
}

#[test]
fn a_contact_without_messages_can_be_written_to() {
    let mut r = rig();
    let dee = "447700900109@s.whatsapp.net";
    r.app.store.set_full_name(dee, "Dee Novak").unwrap();
    r.go(Msg::Search("novak".into()));
    r.click("Dee Novak");
    r.type_text("hi");
    r.take();
    r.go(Msg::Send);
    assert!(matches!(
        &r.take()[..],
        [Command::SendText { chat, .. }, ..] if chat == dee
    ));
}

#[test]
fn closing_waits_for_the_backend() {
    let mut r = rig();
    r.go(Msg::CloseRequested);
    assert!(matches!(&r.take()[..], [Command::Quit]));
    assert!(r.app.closing);
}

#[test]
fn voting_and_creating_polls() {
    let mut r = rig();
    r.go(Msg::Open(HIKE.into()));
    r.take();
    r.go(Msg::Vote("h4".into(), 0));
    assert!(matches!(
        &r.take()[..],
        [Command::Vote { id, options, .. }] if id == "h4" && options == &["The lake path"]
    ));
    r.go(Msg::PollOpen(true));
    r.go(Msg::PollQuestion("Lunch?".into()));
    r.go(Msg::PollOption(0, "Soup".into()));
    r.go(Msg::PollOption(1, "Soup".into()));
    r.go(Msg::PollCreate);
    assert!(r.take().is_empty(), "duplicate options must not be sent");
    r.go(Msg::PollOption(1, "Pasta".into()));
    assert_eq!(r.app.poll.as_ref().unwrap().options.len(), 3);
    r.go(Msg::PollCreate);
    assert!(matches!(
        &r.take()[..],
        [Command::CreatePoll { options, multiple: false, .. }] if options.len() == 2
    ));
}

#[test]
fn profile_pictures_are_asked_for_once() {
    let mut r = rig();
    // `rig` already went online, which asked for every chat.
    r.go(Msg::Backend(Event::ChatsChanged));
    assert!(!r.take().iter().any(|c| matches!(c, Command::Avatars(_))));
    assert!(r.app.asked.contains(ANA) && r.app.avatars.contains_key(ANA));
}

/// Where the scrollable ends up after a task, given 1000 px of messages.
fn offset_after(task: Task<Msg>) -> Option<f32> {
    use futures::StreamExt;
    let mut found = None;
    let mut actions = iced_test::runtime::task::into_stream(task)?;
    while let Some(Some(action)) = futures::FutureExt::now_or_never(actions.next()) {
        if let iced_test::runtime::Action::Widget(op) = action {
            struct List(f32);
            impl iced::advanced::widget::operation::Scrollable for List {
                fn snap_to(&mut self, o: iced::widget::scrollable::RelativeOffset<Option<f32>>) {
                    self.0 = o.y.unwrap_or(self.0);
                }
                fn scroll_to(&mut self, _: iced::widget::scrollable::AbsoluteOffset<Option<f32>>) {}
                fn scroll_by(
                    &mut self,
                    _: iced::widget::scrollable::AbsoluteOffset,
                    _: iced::Rectangle,
                    _: iced::Rectangle,
                ) {
                }
            }
            let mut op = op;
            let mut list = List(0.5);
            op.scrollable(
                Some(&MESSAGES.into()),
                iced::Rectangle::default(),
                iced::Rectangle::default(),
                iced::Vector::ZERO,
                &mut list,
            );
            if list.0 != 0.5 {
                found = Some(list.0);
            }
        }
    }
    found
}

#[test]
fn sending_shows_the_newest_message() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.type_text("hi");
    // The list counts from its bottom: zero is the newest message.
    let task = r.app.update(Msg::Send);
    assert_eq!(offset_after(task), Some(0.0));
}

#[test]
fn stickers_and_gifs_go_out_from_the_panel() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.go(Msg::Tray(Some(Tray::Stickers)));
    assert_eq!(r.app.tray_items.len(), 1, "the demo has one sticker");
    r.take();
    let path = r.app.tray_items[0].0.clone();
    r.go(Msg::TraySend(Tray::Stickers, path.clone()));
    assert!(matches!(
        &r.take()[..],
        [Command::SendFile { path: p, sticker: true, .. }] if *p == path
    ));
    assert!(r.app.tray.is_none());
    r.go(Msg::Tray(Some(Tray::Gifs)));
    assert_eq!(r.app.tray_items.len(), 1);
}

#[test]
fn a_call_can_be_answered_muted_and_ended() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    let call = |stage, muted| {
        Msg::Backend(Event::Call(Some(Info {
            chat: ANA.into(),
            name: "Ana".into(),
            stage,
            muted,
        })))
    };
    r.go(call(Stage::Ringing, false));
    r.click("Answer");
    r.click("Decline");
    r.go(call(Stage::Active(crate::store::now()), false));
    r.click("Mute");
    r.click("Hang up");
    assert!(matches!(
        &r.take()[..],
        [
            Command::Answer,
            Command::HangUp,
            Command::Mute(true),
            Command::HangUp
        ]
    ));
    r.go(Msg::Backend(Event::Call(None)));
    assert!(r.app.call.is_none());
}

#[test]
fn animations_loop_in_time() {
    let frame = |ms| crate::clip::Frame {
        image: ::image::RgbaImage::new(2, 2),
        time: Duration::from_millis(ms),
    };
    let c = Clip::new(vec![frame(100), frame(300)]).unwrap();
    let at = |ms| c.at(Duration::from_millis(ms)).id();
    assert_eq!(at(50), at(450));
    assert_eq!(at(399), at(150));
    assert_ne!(at(50), at(150));
    assert!(Clip::new(Vec::new()).is_none());
}

#[test]
fn same_reaction_twice_removes_it() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    r.go(Msg::React("a4".into(), "❤️".into()));
    assert!(matches!(&r.take()[..], [Command::React { emoji, .. }] if emoji.is_empty()));
}

#[test]
fn logout_needs_confirmation() {
    let mut r = rig();
    r.go(Msg::Settings(true));
    r.click("Log out");
    assert!(r.take().is_empty());
    r.click("Log out and delete");
    assert!(matches!(&r.take()[..], [Command::Logout]));
}

#[test]
fn suggested_names_cannot_be_paths() {
    let p = std::path::Path::new("/m/x.jpg");
    assert_eq!(
        suggested_name(Kind::Document, Some("../../.bashrc"), p),
        "_.._.bashrc"
    );
    assert_eq!(
        suggested_name(Kind::Image, Some("evil.desktop"), p),
        "photo.jpg"
    );
    assert_eq!(suggested_name(Kind::Document, Some("a.pdf"), p), "a.pdf");
}

/// Draws the main screens. With SCREENSHOTS=<folder> they are also saved.
#[test]
fn every_screen_draws() {
    let mut r = rig();
    let shot_at = |app: &App, name: &str, height: f32| {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings {
                fonts: FONT_FILES.map(Into::into).to_vec(),
                default_font: FONT,
                ..Default::default()
            },
            iced::Size::new(1080.0, height),
            app.view(),
        );
        let snap = ui.snapshot(&app.theme()).unwrap();
        if let Ok(dir) = std::env::var("SCREENSHOTS") {
            assert!(snap.matches_image(format!("{dir}/{name}.png")).unwrap());
        }
    };
    let shot = |app: &App, name: &str| shot_at(app, name, 720.0);
    shot(&r.app, "empty");
    r.go(Msg::Open(ANA.into()));
    r.go(Msg::Set(Set::Theme(Choice::Light)));
    shot(&r.app, "chat-light");
    r.go(Msg::Set(Set::Theme(Choice::Dark)));
    shot(&r.app, "chat-plain");
    r.go(Msg::Menu(Some("a6".into())));
    r.go(Msg::Reply("a3".into()));
    r.go(Msg::Menu(Some("a6".into())));
    shot(&r.app, "chat-dark");
    r.go(Msg::Open(HIKE.into()));
    r.go(Msg::Search("ticket".into()));
    shot(&r.app, "group-search");
    r.go(Msg::Search(String::new()));
    r.go(Msg::Backend(Event::Presence {
        chat: ANA.into(),
        online: true,
        seen: None,
    }));
    shot(&r.app, "group-dark");
    r.go(Msg::Set(Set::Theme(Choice::Light)));
    r.go(Msg::Menu(Some("h4".into())));
    shot(&r.app, "group-light");
    r.go(Msg::Set(Set::Theme(Choice::Dark)));
    r.go(Msg::PollOpen(true));
    r.go(Msg::PollQuestion("Where do we eat?".into()));
    r.go(Msg::PollOption(0, "Café at the lake".into()));
    shot(&r.app, "poll-new");
    r.go(Msg::Open(ANA.into()));
    r.type_text("On my way");
    r.go(Msg::AddMenu(true));
    shot(&r.app, "add-menu");
    r.go(Msg::Tray(Some(Tray::Stickers)));
    r.go(Msg::Backend(Event::Call(Some(Info {
        chat: ANA.into(),
        name: "Ana Lopes".into(),
        stage: Stage::Active(crate::store::now() - 75),
        muted: false,
    }))));
    // Decoding normally happens in the background.
    for (key, path) in r.app.rows.iter().filter_map(|r| {
        let m = &r.msg;
        Some(((m.chat.clone(), m.id.clone()), m.media_path.clone()?))
    }) {
        let frames = crate::clip::load(path.as_ref()).unwrap_or_default();
        r.app.clips.insert(key, Clip::new(frames));
    }
    shot(&r.app, "tray");
    r.go(Msg::Tray(None));
    r.go(Msg::Backend(Event::Call(Some(Info {
        chat: BEN.into(),
        name: "Ben Carter".into(),
        stage: Stage::Ringing,
        muted: false,
    }))));
    shot(&r.app, "ringing");
    r.go(Msg::Backend(Event::Call(None)));
    r.go(Msg::Tray(Some(Tray::Emoji)));
    r.go(Msg::Emoji("🎉".into()));
    shot(&r.app, "emoji");
    r.go(Msg::EmojiSearch("cat".into()));
    shot(&r.app, "emoji-search");
    r.go(Msg::Tray(None));
    r.go(Msg::Later(true));
    r.go(Msg::LaterText("23:59".into()));
    let at = crate::store::now() + 86_400;
    r.app.store.schedule(ANA, "Happy birthday! 🎂", at).unwrap();
    r.go(Msg::Backend(Event::Changed(ANA.into())));
    shot(&r.app, "later");
    r.go(Msg::Later(false));
    let pic = r.app.row("a4").unwrap().msg.media_path.clone().unwrap();
    r.go(Msg::Picked(vec![pic.clone().into()]));
    r.go(Msg::WallpaperPicked(Some(pic.into())));
    assert!(r.app.wallpaper.is_some());
    shot(&r.app, "attached");
    // Files load in the background on a graphics card; this one is ready.
    let wide = ::image::RgbaImage::from_fn(1600, 300, |x, y| {
        [(x / 7) as u8, (y / 2) as u8, 160, 255].into()
    });
    r.app.wallpaper = Some(image::Handle::from_rgba(1600, 300, wide.into_raw()));
    shot(&r.app, "wallpaper");
    r.go(Msg::CancelFile(0));
    for i in 0..70 {
        let level = (i as f32 * 0.4).sin().abs();
        r.go(Msg::Backend(Event::Recording(Some((
            i as f32 / 10.0,
            level,
        )))));
    }
    r.go(Msg::Set(Set::Wallpaper(Wallpaper::Gradient)));
    shot(&r.app, "recording");
    r.go(Msg::Backend(Event::Recording(None)));
    r.go(Msg::Switcher);
    shot(&r.app, "switcher");
    r.go(Msg::ClosePicker);
    r.go(Msg::ViewPicture(Some("a4".into())));
    shot(&r.app, "viewer");
    r.go(Msg::ViewPicture(None));
    // The top of a chat: a voice message, formatting and large emoji.
    for (id, text) in [
        ("f1", "*Bold*, _italic_, ~struck~ and `code`"),
        ("f2", "🎉👍"),
    ] {
        let mut m = r.app.row("a1").unwrap().msg.clone();
        m.id = id.into();
        m.ts = crate::store::now();
        m.content.text = text.into();
        r.app.store.insert(&m).unwrap();
    }
    let old = r.app.row("a4").unwrap().msg.clone();
    r.app.store.remove(ANA, &old.id).unwrap();
    for id in ["g1", "s1", "a7"] {
        r.app.store.remove(ANA, id).unwrap();
    }
    r.go(Msg::Backend(Event::Changed(ANA.into())));
    r.go(Msg::Play("v1".into(), Some(0.4)));
    r.go(Msg::ChatMenu(Some(HIKE.into())));
    r.go(Msg::Scrolled(900.0, 0.5));
    shot(&r.app, "voice");
    r.go(Msg::Set(Set::Theme(Choice::Black)));
    r.go(Msg::Set(Set::Accent(prefs::color("#0b7a50").unwrap())));
    r.go(Msg::Set(Set::Compact(true)));
    r.go(Msg::Set(Set::Corner(4)));
    shot(&r.app, "black-green-compact");
    r.go(Msg::Set(Set::Theme(Choice::Light)));
    r.go(Msg::Set(Set::Accent(prefs::color("#ffcf33").unwrap())));
    shot(&r.app, "light-yellow");
    r.go(Msg::Set(Set::Theme(Choice::Dark)));
    r.go(Msg::Set(Set::Accent(theme::ACCENTS[3].1)));
    r.go(Msg::Settings(true));
    r.go(Msg::AskLogout(true));
    shot_at(&r.app, "settings", 1950.0);
    r.go(Msg::Custom(custom::Do::Edit(true)));
    shot_at(&r.app, "editor", 900.0);
    r.go(Msg::Custom(custom::Do::Folder(None, None)));
    r.go(Msg::Custom(custom::Do::Look(Some(HIKE.into()))));
    r.go(Msg::ChatMenu(Some(HIKE.into())));
    shot(&r.app, "look-and-folder");
    r.go(Msg::Set(Set::Theme(Choice::Light)));
    r.go(Msg::Backend(Event::Qr("demo".repeat(50))));
    r.go(Msg::Backend(Event::Error(
        "Example of an error message".into(),
    )));
    shot(&r.app, "pairing");
}

#[test]
fn voice_messages_play_pause_and_go_on() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    r.go(Msg::Play("v1".into(), None));
    assert!(matches!(
        &r.take()[..],
        [Command::Play { from, tell: true, .. }] if *from == 0.0
    ));
    let mut p = r.app.playing.clone().unwrap();
    p.at = 2.5;
    r.go(Msg::Backend(Event::Playing(Some(p))));
    r.go(Msg::Play("v1".into(), None));
    assert!(matches!(&r.take()[..], [Command::StopPlaying]));
    // Late progress must not bring it back.
    r.go(Msg::Backend(Event::Playing(Some(Playing {
        chat: ANA.into(),
        id: "v1".into(),
        at: 2.6,
        total: 7.0,
    }))));
    assert!(r.app.playing.is_none());
    r.go(Msg::Play("v1".into(), None));
    assert!(matches!(
        &r.take()[..],
        [Command::Play { from, tell: false, .. }] if *from == 2.5
    ));
    r.go(Msg::Speed);
    assert!(matches!(
        &r.take()[..],
        [Command::Play { from, speed, .. }] if (*from - 2.5).abs() < 0.01 && *speed == 1.5
    ));
    r.go(Msg::Backend(Event::Played(ANA.into(), "v1".into())));
    assert!(r.app.playing.is_none() && r.app.paused.is_empty());
}

#[test]
fn files_we_have_are_not_fetched_again() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    r.go(Msg::Backend(Event::Changed(ANA.into())));
    let sent = r.take();
    assert!(
        !sent.iter().any(|c| matches!(c, Command::Download { .. })),
        "{sent:?}"
    );
}

#[test]
fn an_update_takes_over_unless_it_would_interrupt() {
    use std::io::Read;
    let answer = |r: &mut Rig, outdated| {
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        r.go(Msg::Woken(std::sync::Arc::new(ours), outdated));
        let mut s = Vec::new();
        theirs.read_to_end(&mut s).unwrap();
        s
    };
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    assert!(answer(&mut r, false).is_empty());
    assert!(!r.app.closing);

    r.app.set_composer("half a sentence");
    assert!(answer(&mut r, true).is_empty());
    assert!(!r.app.closing && r.app.error.is_some());
    // Also when it waits in another chat.
    r.go(Msg::Open(HIKE.into()));
    assert!(answer(&mut r, true).is_empty());
    r.go(Msg::Open(ANA.into()));
    r.app.set_composer("");
    r.take();

    assert_eq!(answer(&mut r, true), RESTART);
    assert!(r.app.closing);
    assert!(matches!(r.take()[..], [Command::Quit]));
    // Opened again while still closing.
    assert_eq!(answer(&mut r, false), RESTART);
    assert!(r.take().is_empty());
}

#[test]
fn profile_pictures_are_ready_at_once_and_reused() {
    let mut r = rig();
    let first = r.app.avatars[ANA].1.clone();
    assert!(matches!(first, image::Handle::Rgba { .. }));
    r.go(Msg::Backend(Event::AvatarsChanged));
    assert_eq!(r.app.avatars[ANA].1.id(), first.id());
    // A damaged file leaves the initials.
    let bad = r.app.paths.avatars().join("bad.png");
    std::fs::write(&bad, "no picture").unwrap();
    r.app
        .store
        .set_avatar(ANA, "2", bad.to_str().unwrap())
        .unwrap();
    r.go(Msg::Backend(Event::AvatarsChanged));
    assert!(!r.app.avatars.contains_key(ANA));
}

#[test]
fn recordings_are_sent_or_dropped() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.take();
    let level = |s| Msg::Backend(Event::Recording(Some((s, 0.5))));
    r.go(Msg::Record);
    r.go(level(0.2));
    r.go(Msg::Recorded(true));
    r.go(level(3.0));
    r.go(Msg::Recorded(true));
    r.go(level(3.0));
    r.go(Msg::Recorded(false));
    assert!(matches!(
        &r.take()[..],
        [
            Command::Record,
            Command::Recorded(None),
            Command::Recorded(Some(to)),
            Command::Recorded(None)
        ] if to == ANA
    ));
    // Another chat must never receive it.
    r.go(level(3.0));
    r.go(Msg::Open(HIKE.into()));
    assert!(matches!(&r.take()[0], Command::Recorded(None)));
}

#[test]
fn several_files_share_one_caption() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    let dir = r._dir.path().to_owned();
    let files = ["a.txt", "b.txt"].map(|n| dir.join(n));
    for f in &files {
        std::fs::write(f, "x").unwrap();
    }
    r.go(Msg::Picked(vec![files[0].clone(), dir.join("missing")]));
    r.go(Msg::Picked(files.to_vec()));
    assert_eq!(r.app.files, files);
    r.type_text("both");
    r.take();
    r.go(Msg::Send);
    let captions: Vec<_> = r
        .take()
        .into_iter()
        .filter_map(|c| match c {
            Command::SendFile { caption, .. } => Some(caption),
            _ => None,
        })
        .collect();
    assert_eq!(captions, ["both", ""]);
    assert!(r.app.files.is_empty());
}

#[test]
fn emoji_by_name_and_from_the_panel() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.type_text("ünï at 10:30: :tada: :nope:");
    assert_eq!(r.app.composer.text().trim(), "ünï at 10:30: 🎉 :nope:");
    r.go(Msg::Emoji("🐈".into()));
    assert!(r.app.composer.text().trim().ends_with("🐈"));
    r.take();
    r.go(Msg::ReactMore("a3".into()));
    r.go(Msg::Emoji("🐈".into()));
    assert!(matches!(
        &r.take()[..],
        [Command::React { id, emoji, .. }] if id == "a3" && emoji == "🐈"
    ));
    assert_eq!(r.app.prefs.emoji, ["🐈"]);
}

#[test]
fn switching_and_forwarding_by_name() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.go(Msg::Switcher);
    r.go(Msg::PickerText("ben".into()));
    r.go(Msg::PickerChoose(None));
    assert_eq!(r.app.open.as_deref(), Some(BEN));
    r.go(Msg::Open(ANA.into()));
    r.go(Msg::Forward("a3".into()));
    r.take();
    r.go(Msg::PickerText("hike".into()));
    r.go(Msg::PickerChoose(Some(0)));
    assert!(matches!(
        &r.take()[0],
        Command::Forward { chat, id, to } if chat == ANA && id == "a3" && to == HIKE
    ));
    assert_eq!(r.app.open.as_deref(), Some(HIKE));
}

/// The text field must leave the arrow keys to the list below it.
#[test]
fn arrows_reach_the_switcher() {
    use keyboard::key::Named;
    let mut r = rig();
    r.go(Msg::Switcher);
    let mut ui = simulator(r.app.view());
    ui.click(iced_test::selector::id(PICKER)).unwrap();
    assert_eq!(ui.tap_key(Named::ArrowDown), iced::event::Status::Ignored);
    drop(ui);
    r.go(Msg::PickerMove(1));
    assert_eq!(r.app.picker.as_ref().unwrap().at, 1);
    r.go(Msg::PickerMove(-2));
    assert_eq!(r.app.picker.as_ref().unwrap().at, r.app.picks().len() - 1);
}

#[test]
fn chat_options_reach_whatsapp() {
    let mut r = rig();
    r.go(Msg::ChatMenu(Some(HIKE.into())));
    r.click("Unpin");
    r.go(Msg::ChatMenu(Some(ANA.into())));
    r.click("Mute always");
    r.go(Msg::ChatMenu(Some(ANA.into())));
    r.click("Archive");
    let sent = r.take();
    assert!(
        sent.iter()
            .any(|c| matches!(c, Command::Pin(j, false) if j == HIKE))
    );
    assert!(
        sent.iter()
            .any(|c| matches!(c, Command::Silence(j, i64::MAX) if j == ANA))
    );
}

#[test]
fn privacy_switches_are_kept() {
    let mut r = rig();
    for s in [Set::Receipts(false), Set::Typing(false), Set::Online(false)] {
        r.go(Msg::Set(s));
    }
    r.go(Msg::Focus(true));
    r.go(Msg::Open(HIKE.into()));
    r.type_text("secret");
    let sent = r.take();
    assert!(
        sent.iter()
            .any(|c| matches!(c, Command::MarkRead(_, false)))
    );
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, Command::Typing { .. } | Command::Active(true)))
    );
    let saved = std::fs::read_to_string(r.app.paths.settings()).unwrap();
    assert!(!Prefs::parse(&saved).receipts);
}

#[test]
fn sending_later_and_changing_ones_mind() {
    let mut r = rig();
    r.go(Msg::Open(ANA.into()));
    r.type_text("Happy new year");
    r.take();
    let at = crate::store::now() + 600;
    r.go(Msg::LaterAt(at));
    let Some(Command::Schedule { chat, text, at }) = r.take().pop() else {
        panic!("not scheduled");
    };
    assert!(r.app.composer.text().trim().is_empty());
    r.app.store.schedule(&chat, &text, at).unwrap();
    r.go(Msg::Backend(Event::Changed(chat)));
    let id = r.app.scheduled[0].id;
    r.go(Msg::LaterCancel(id));
    let sent = r.take();
    assert!(
        matches!(&sent[..], [Command::Unschedule(i)] if *i == id),
        "{sent:?}"
    );
    assert_eq!(r.app.composer.text().trim(), "Happy new year");
}

#[test]
fn unread_messages_are_marked_as_new() {
    let mut r = rig();
    r.go(Msg::Open(HIKE.into()));
    let from = r.app.new_from.clone().expect("no divider");
    let at = r.app.rows.iter().position(|x| x.msg.id == from).unwrap();
    let new = r.app.rows[at..].iter().filter(|x| !x.msg.from_me).count();
    assert_eq!(new, 3);
    r.type_text("ok");
    r.go(Msg::Send);
    assert!(r.app.new_from.is_none());
}

use custom::Do;

#[test]
fn a_ready_made_theme_is_copied_before_it_changes() {
    let mut r = rig();
    r.go(Msg::Settings(true));
    r.click("Nord");
    let nord = r.app.scheme();
    assert_eq!(nord.name, "Nord");
    r.click("Change the colours");
    assert_eq!(r.app.scheme().name, "My Nord");
    r.click("Their bubbles");
    r.go(Msg::Custom(Do::Hex("#102030".into())));
    let mine = r.app.scheme();
    assert_eq!(mine.colors[theme::THEIRS], prefs::color("#102030").unwrap());
    assert_eq!(r.app.prefs.saved, std::slice::from_ref(&mine));
    // The hue survives a trip to black and back.
    r.go(Msg::Custom(Do::Hex("#3060c0".into())));
    r.go(Msg::Custom(Do::Slide(2, 0.0)));
    assert_eq!(r.app.scheme().colors[theme::THEIRS], Color::BLACK);
    r.go(Msg::Custom(Do::Slide(2, 0.753)));
    let back = r.app.scheme().colors[theme::THEIRS];
    assert_eq!(prefs::hex(back), "#3060c0");
    r.go(Msg::Custom(Do::Slid));
    // Names stay unique, and an empty one is not taken over.
    for name in ["Nord", "", "Dark"] {
        r.go(Msg::Custom(Do::Name(name.into())));
        assert_eq!(r.app.scheme().name, "My Nord");
    }
    r.go(Msg::Custom(Do::Name("Harbour".into())));
    r.click("Done");
    let kept = Prefs::parse(&std::fs::read_to_string(r.app.paths.settings()).unwrap());
    assert_eq!(kept, r.app.prefs);
    assert_eq!(kept.saved[0].name, "Harbour");
    // Choosing another one does not lose it, and the original is untouched.
    r.click("Nord");
    assert_eq!(r.app.scheme(), nord);
    r.click("Harbour");
    r.click("Change the colours");
    assert_eq!(r.app.prefs.saved.len(), 1);
    r.click("Delete theme");
    assert_eq!(r.app.prefs.saved.len(), 1);
    r.click("Really delete?");
    assert!(r.app.prefs.saved.is_empty());
    assert!(r.app.prefs.theme == Choice::Dark);
}

#[test]
fn themes_can_be_passed_on_as_files() {
    let mut r = rig();
    let file = r.app.paths.media().join("x.rustapp-theme");
    let nord = theme::presets().nth(3).unwrap();
    r.go(Msg::Custom(Do::Pick(nord.clone())));
    r.go(Msg::Custom(Do::Exported(Some(file.clone()))));
    r.go(Msg::Set(Set::Theme(Choice::Light)));
    r.go(Msg::Custom(Do::Imported(Some(file.clone()))));
    assert_eq!(r.app.scheme().colors, nord.colors);
    assert_eq!(r.app.scheme().name, "Nord 2");
    std::fs::write(&file, "something else").unwrap();
    r.go(Msg::Custom(Do::Imported(Some(file))));
    assert!(r.app.error.take().unwrap().contains("not a RustApp theme"));
    assert_eq!(r.app.prefs.saved.len(), 1);
}

#[test]
fn an_accent_on_a_basic_theme_stays_simple() {
    let mut r = rig();
    let pink = theme::ACCENTS[4].1;
    r.go(Msg::Set(Set::Accent(pink)));
    assert!(r.app.prefs.saved.is_empty());
    r.go(Msg::Custom(Do::Pick(theme::presets().next().unwrap())));
    r.go(Msg::Set(Set::Accent(pink)));
    assert_eq!(r.app.scheme().colors[theme::MINE], pink);
    assert_eq!(r.app.prefs.saved.len(), 1);
}

#[test]
fn one_chat_can_look_different() {
    let mut r = rig();
    r.go(Msg::Custom(Do::Look(Some(ANA.into()))));
    assert_eq!(r.app.open.as_deref(), Some(ANA));
    let green = theme::ACCENTS[1].1;
    r.go(Msg::Custom(Do::LookAccent(Some(green))));
    r.click("Gradient");
    assert_eq!(theme::accent(&r.app.chat_theme()), green);
    assert!(theme::accent(&r.app.theme()) != green);
    assert!(r.app.backdrop().0 == Wallpaper::Gradient);
    let pic = r.app.row("a4").unwrap().msg.media_path.clone().unwrap();
    r.go(Msg::Custom(Do::LookPicked(
        ANA.into(),
        Some(pic.clone().into()),
    )));
    assert!(matches!(r.app.backdrop(), (Wallpaper::Picture, Some(_))));
    let count = |r: &Rig| {
        std::fs::read_dir(r._dir.path())
            .unwrap()
            .filter(|f| {
                f.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("wallpaper-")
            })
            .count()
    };
    assert_eq!(count(&r), 1);
    // A second picture replaces the first one on the disk as well.
    r.go(Msg::Custom(Do::LookPicked(ANA.into(), Some(pic.into()))));
    assert_eq!(count(&r), 1);
    r.go(Msg::Open(BEN.into()));
    assert!(theme::accent(&r.app.chat_theme()) != green);
    assert!(r.app.backdrop().0 == Wallpaper::Plain);
    let saved = std::fs::read_to_string(r.app.paths.own()).unwrap();
    assert_eq!(custom::Own::parse(&saved), r.app.own);
    r.go(Msg::Custom(Do::Look(Some(ANA.into()))));
    r.click("Reset");
    assert!(r.app.own.looks.is_empty());
    assert_eq!(count(&r), 0);
}

#[test]
fn chats_are_sorted_into_folders() {
    let mut r = rig();
    r.go(Msg::Custom(Do::Folder(None, Some(BEN.into()))));
    r.go(Msg::Custom(Do::FolderSave));
    assert_eq!(r.app.own.folders.len(), 2, "a name is needed");
    r.go(Msg::Custom(Do::FolderName(" Climbing ".into())));
    r.click("Save");
    let shown = |r: &Rig| -> Vec<String> {
        let all = r.app.chats.iter().filter(|c| r.app.in_filter(c));
        all.map(|c| c.jid.clone()).collect()
    };
    assert!(r.app.filter == Filter::Folder(2));
    assert_eq!(shown(&r), [BEN]);
    r.go(Msg::ChatMenu(Some(BEN.into())));
    r.go(Msg::Custom(Do::FolderChat(2, HIKE.into())));
    assert_eq!(shown(&r).len(), 2);
    r.go(Msg::Custom(Do::FolderChat(2, BEN.into())));
    assert_eq!(shown(&r), [HIKE]);
    r.go(Msg::Custom(Do::Folder(Some(2), None)));
    r.go(Msg::Custom(Do::FolderName("Outside".into())));
    r.click("Save");
    let saved = std::fs::read_to_string(r.app.paths.own()).unwrap();
    assert_eq!(custom::Own::parse(&saved).folders[2].name, "Outside");
    r.go(Msg::Custom(Do::Folder(Some(2), None)));
    r.click("Delete");
    assert_eq!(r.app.own.folders.len(), 2);
    assert!(r.app.filter == Filter::All);
    // Logging out deletes the chats; nothing about them may stay behind.
    r.app.store.wipe().unwrap();
    r.go(Msg::Backend(Event::ChatsChanged));
    assert_eq!(std::fs::read_to_string(r.app.paths.own()).unwrap(), "");
}

/// The pictures of the README. Needs SCREENSHOTS=<folder>.
#[test]
#[ignore]
fn readme_pictures() {
    let Ok(dir) = std::env::var("SCREENSHOTS") else {
        return;
    };
    let shot = |app: &App, name: &str, height: f32| {
        let settings = iced::Settings {
            fonts: FONT_FILES.map(Into::into).to_vec(),
            default_font: FONT,
            ..Default::default()
        };
        let size = iced::Size::new(1180.0, height);
        let mut ui = iced_test::Simulator::with_size(settings, size, app.view());
        let snap = ui.snapshot(&app.theme()).unwrap();
        assert!(snap.matches_image(format!("{dir}/{name}.png")).unwrap());
    };
    let mut r = rig();
    // They need a moment to load in the real program, and are not the point.
    for id in ["g1", "s1", "a7"] {
        r.app.store.remove(ANA, id).unwrap();
    }
    r.go(Msg::Backend(Event::ChatsChanged));
    r.go(Msg::Backend(Event::Presence {
        chat: ANA.into(),
        online: true,
        seen: None,
    }));
    r.go(Msg::Open(ANA.into()));
    // Files load in the background on a graphics card; this one is ready.
    let key = (ANA.to_owned(), "a4".to_owned());
    let photo = r.app.row("a4").unwrap().msg.media_path.clone().unwrap();
    let photo = ::image::open(photo).unwrap().into_rgba8();
    let (w, h) = photo.dimensions();
    let photo = image::Handle::from_rgba(w, h, photo.into_raw());
    r.app.pictures.insert(key, (true, photo));
    shot(&r.app, "chat", 860.0);
    r.go(Msg::Open(HIKE.into()));
    for (i, s) in theme::presets().enumerate() {
        r.go(Msg::Custom(Do::Pick(s)));
        shot(&r.app, &format!("theme-{i}"), 760.0);
    }
    r.go(Msg::Settings(true));
    r.go(Msg::Custom(Do::Pick(theme::presets().nth(6).unwrap())));
    r.go(Msg::Custom(Do::Edit(true)));
    shot(&r.app, "editor", 900.0);
    r.go(Msg::Settings(false));
    r.go(Msg::Set(Set::Theme(Choice::Dark)));
    r.go(Msg::Custom(Do::Look(Some(HIKE.into()))));
    r.go(Msg::Custom(Do::LookAccent(Some(theme::ACCENTS[1].1))));
    r.go(Msg::Custom(Do::LookWall(Some(Wallpaper::Gradient))));
    r.go(Msg::ChatMenu(Some(HIKE.into())));
    shot(&r.app, "look", 860.0);
}

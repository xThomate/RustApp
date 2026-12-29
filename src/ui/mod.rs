//! Interface state and logic. `view` draws it; nothing here touches the
//! network, only the store (reading) and the command channel.

mod custom;
pub mod format;
mod icons;
pub mod prefs;
pub mod theme;
mod tray;
mod view;

use crate::backend::calls::Info;
use crate::backend::voice::Playing;
use crate::backend::{self, Command, Event, Paths};
use crate::model::*;
use crate::store::Store;
use iced::theme::Mode;
use iced::widget::{image, operation, qr_code, text_editor};
use iced::{Color, Subscription, Task, Theme, clipboard, keyboard, system, window};
use prefs::{Prefs, Wallpaper};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::Choice;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

pub const FONT: iced::Font = iced::Font::with_name("Geist");
/// Shipped inside the program; see `assets/Geist-OFL.txt` for its licence.
pub const FONT_FILES: [&[u8]; 2] = [
    include_bytes!("../../assets/Geist-Regular.ttf"),
    include_bytes!("../../assets/Geist-SemiBold.ttf"),
];
const PAGE: usize = 60;
const COMPOSER: &str = "composer";
const MESSAGES: &str = "messages";
const SEARCH: &str = "search";
const PICKER: &str = "picker";
/// WhatsApp allows no more than this.
const MAX_PINNED: usize = 3;
/// WhatsApp refuses edits after about this long.
const EDIT_WINDOW: i64 = 15 * 60;

#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Starting,
    Pairing,
    Connecting,
    Online,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Backend(Event),
    Phone(String),
    PairWithPhone,
    NewCode,
    Search(String),
    Open(String),
    OpenAt(String, String),
    OpenNew(Chat),
    Filter(Filter),
    AddMenu(bool),
    Tray(Option<Tray>),
    TrayFile,
    TrayPicked(Tray, Option<PathBuf>),
    TraySend(Tray, PathBuf),
    ClipReady((String, String), Clips),
    Frame(Instant),
    Call(String),
    Answer,
    HangUp,
    Mute(bool),
    PollOpen(bool),
    PollQuestion(String),
    PollOption(usize, String),
    PollMultiple(bool),
    PollCreate,
    Vote(String, usize),
    Recover(String),
    Compose(text_editor::Action),
    Send,
    Attach,
    Picked(Vec<PathBuf>),
    CancelFile(usize),
    CancelContext,
    Menu(Option<String>),
    Reply(String),
    Edit(String),
    Copy(String),
    Delete(String),
    React(String, String),
    Retry(String),
    Download(String),
    OpenFile(String),
    SaveFile(String),
    SaveTo(PathBuf, Option<PathBuf>),
    OpenLink(String),
    Older,
    Settings(bool),
    Set(Set),
    Custom(custom::Do),
    AccentText(String),
    WallpaperFile,
    WallpaperPicked(Option<PathBuf>),
    Paste,
    PastedImage(Option<PathBuf>),
    PastedText(Option<String>),
    /// Insert into the message, or react with it.
    Emoji(String),
    EmojiSearch(String),
    EmojiGroup(usize),
    /// Choose any emoji as the reaction to this message.
    ReactMore(String),
    Record,
    /// Finish the recording: send it or drop it.
    Recorded(bool),
    /// Play or pause; a number starts there, as a share of the length.
    Play(String, Option<f32>),
    Speed,
    ViewPicture(Option<String>),
    /// Show the picture before (-1) or after (1) this one.
    ViewNext(i32),
    Switcher,
    Forward(String),
    PickerText(String),
    PickerMove(i32),
    PickerChoose(Option<usize>),
    ClosePicker,
    ChatMenu(Option<String>),
    Pin(String, bool),
    Archive(String, bool),
    Silence(String, i64),
    MarkUnread(String),
    MarkRead(String),
    Lookup(String),
    Later(bool),
    LaterText(String),
    LaterAt(i64),
    LaterCancel(i64),
    LaterNow(i64),
    /// (distance from the newest message, share of the way to the oldest)
    Scrolled(f32, f32),
    Newest,
    TrayReady(Option<tray::Handle>),
    Show,
    /// The program was started again; true if it was updated since we started.
    Woken(Arc<UnixStream>, bool),
    Quit,
    Closed(window::Id),
    /// A notification was clicked.
    Clicked(Option<String>),
    Autostart(bool),
    AskLogout(bool),
    Logout,
    DismissError,
    SystemTheme(Mode),
    Focus(bool),
    Key(keyboard::Event),
    Tick,
    CloseRequested,
}

/// One changed setting.
#[derive(Debug, Clone)]
pub enum Set {
    Theme(Choice),
    Accent(Color),
    Wallpaper(Wallpaper),
    Dim(u16),
    Text(u16),
    Zoom(u16),
    Corner(u16),
    Sidebar(u16),
    Compact(bool),
    EnterSends(bool),
    Notifications(bool),
    Previews(bool),
    Receipts(bool),
    Typing(bool),
    Online(bool),
    Background(bool),
}

/// A list of chats to choose from, over everything else.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    /// The message to forward; without one, the chosen chat is opened.
    pub forward: Option<String>,
    pub query: String,
    pub at: usize,
}

/// A sound message as the interface draws it.
pub struct Sound {
    pub seconds: f32,
    pub bars: Vec<u8>,
    pub recorded: bool,
}

/// How many volume steps of a running recording are drawn.
const LEVELS: usize = 60;

/// Decoded frames on their way to the interface. Messages must be `Clone`,
/// the frames are too large for that.
#[derive(Clone)]
pub struct Clips(Arc<Mutex<Option<Vec<crate::clip::Frame>>>>);

impl std::fmt::Debug for Clips {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Clips")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Unread,
    Groups,
    Archived,
    /// By position in the list of folders.
    Folder(usize),
}

/// The poll being written. There is always one empty option at the end, up
/// to the limit WhatsApp sets.
#[derive(Debug, Clone)]
pub struct Draft {
    pub question: String,
    pub options: Vec<String>,
    pub multiple: bool,
}

const MAX_OPTIONS: usize = 12;

impl Draft {
    fn new() -> Self {
        Self {
            question: String::new(),
            options: vec![String::new(); 2],
            multiple: false,
        }
    }

    fn filled(&self) -> Vec<String> {
        self.options
            .iter()
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
            .collect()
    }

    /// What still has to be fixed before it can be sent.
    pub fn problem(&self) -> Option<&'static str> {
        let options = self.filled();
        let distinct: HashSet<_> = options.iter().collect();
        if self.question.trim().is_empty() {
            Some("Write a question")
        } else if options.len() < 2 {
            Some("Add at least two options")
        } else if distinct.len() < options.len() {
            Some("Two options are the same")
        } else {
            None
        }
    }
}

pub struct App {
    pub(crate) store: Store,
    paths: Paths,
    commands: UnboundedSender<Command>,
    pub(crate) link: Link,
    pub(crate) qr: Option<qr_code::Data>,
    pub(crate) qr_expired: bool,
    pub(crate) phone: String,
    pub(crate) pair_code: Option<String>,
    pub(crate) pair_busy: bool,
    pub(crate) sync: Option<u32>,
    pub(crate) me: String,
    pub(crate) chats: Vec<Chat>,
    pub(crate) search: String,
    pub(crate) hits: Vec<Message>,
    /// Search results that have no conversation yet.
    pub(crate) people: Vec<Chat>,
    /// The open chat while it has no messages.
    new_chat: Option<Chat>,
    pub(crate) filter: Filter,
    pub(crate) poll: Option<Draft>,
    pub(crate) add_menu: bool,
    pub(crate) tray: Option<Tray>,
    pub(crate) tray_items: Vec<(PathBuf, image::Handle)>,
    pub(crate) call: Option<Info>,
    /// `None` while loading, or when the file has no animation.
    pub(crate) clips: HashMap<(String, String), Option<Clip>>,
    started: Instant,
    pub(crate) clock: Duration,
    /// Who is online now, or when they were last.
    pub(crate) presence: HashMap<String, (bool, Option<i64>)>,
    /// By person or group: the file and what it shows.
    pub(crate) avatars: HashMap<String, (String, image::Handle)>,
    /// Pictures already asked for since the app started.
    asked: HashSet<String>,
    /// Old polls being fetched from the phone again.
    pub(crate) recovering: HashSet<String>,
    pub(crate) open: Option<String>,
    pub(crate) rows: Vec<Row>,
    limit: usize,
    /// Decoded once per message: iced caches pictures by handle.
    pub(crate) pictures: HashMap<(String, String), (bool, image::Handle)>,
    pub(crate) composer: text_editor::Content,
    drafts: HashMap<String, String>,
    pub(crate) reply_to: Option<String>,
    pub(crate) editing: Option<String>,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) menu: Option<String>,
    pub(crate) highlight: Option<String>,
    pub(crate) typing: HashMap<String, (String, Instant)>,
    typing_sent: Option<Instant>,
    pub(crate) busy_media: HashSet<(String, String)>,
    pub(crate) failed_media: HashSet<(String, String)>,
    pub(crate) settings: bool,
    pub(crate) confirm_logout: bool,
    pub(crate) prefs: Prefs,
    pub(crate) accent_text: String,
    pub(crate) wallpaper: Option<image::Handle>,
    pub(crate) own: custom::Own,
    /// The open chat's own background picture, by file name.
    chat_wall: Option<(String, image::Handle)>,
    pub(crate) edit: Option<custom::Edit>,
    /// The colour typed for the open chat, while its look is being changed.
    pub(crate) look_text: Option<String>,
    pub(crate) folder_edit: Option<custom::FolderEdit>,
    pub(crate) autostart: bool,
    system: Mode,
    pub(crate) emoji_query: String,
    pub(crate) emoji_group: usize,
    /// The message the emoji panel reacts to.
    pub(crate) react_to: Option<String>,
    /// Seconds and recent volume of the running recording.
    pub(crate) recording: Option<(f32, Vec<f32>)>,
    pub(crate) sounds: HashMap<(String, String), Sound>,
    pub(crate) playing: Option<Playing>,
    /// Where each paused message continues.
    pub(crate) paused: HashMap<(String, String), f32>,
    pub(crate) speed: f32,
    /// Messages whose sender knows we listened.
    heard: HashSet<String>,
    pub(crate) viewing: Option<String>,
    pub(crate) picker: Option<Picker>,
    pub(crate) chat_menu: Option<String>,
    pub(crate) scheduled: Vec<Later>,
    /// The time being typed for "send later".
    pub(crate) later: Option<String>,
    /// The first message that was unread when the chat was opened.
    pub(crate) new_from: Option<String>,
    pub(crate) far: bool,
    window: Option<window::Id>,
    tray_icon: Option<tray::Handle>,
    told_unread: usize,
    focused: bool,
    pub(crate) error: Option<String>,
    closing: bool,
}

/// The list hangs from its bottom, so offsets count from there and the
/// newest message is at zero.
fn to_newest() -> Task<Msg> {
    operation::snap_to(
        MESSAGES,
        iced::widget::scrollable::RelativeOffset { x: 0.0, y: 0.0 },
    )
}

/// A playing GIF or sticker.
pub(crate) struct Clip {
    frames: Vec<(image::Handle, Duration)>,
    total: Duration,
}

impl Clip {
    fn new(frames: Vec<crate::clip::Frame>) -> Option<Self> {
        let frames: Vec<_> = frames
            .into_iter()
            .map(|f| {
                let (w, h) = f.image.dimensions();
                (image::Handle::from_rgba(w, h, f.image.into_raw()), f.time)
            })
            .collect();
        let total = frames.iter().map(|f| f.1).sum();
        (!frames.is_empty()).then_some(Self { frames, total })
    }

    pub(crate) fn at(&self, clock: Duration) -> &image::Handle {
        let mut t = clock.as_micros() % self.total.as_micros().max(1);
        for (h, d) in &self.frames {
            if t < d.as_micros() {
                return h;
            }
            t -= d.as_micros();
        }
        &self.frames[0].0
    }
}

/// Animations kept in memory for the open chat.
const MAX_CLIPS: usize = 10;

/// What the panel above the message box shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tray {
    Emoji,
    Stickers,
    Gifs,
}

impl App {
    pub fn new(
        paths: Paths,
        commands: UnboundedSender<Command>,
        events: UnboundedReceiver<Event>,
        hidden: bool,
    ) -> anyhow::Result<(Self, Task<Msg>)> {
        let wake = paths.wake();
        let mut app = Self::idle(paths, commands)?;
        app.autostart = autostart_file().is_some_and(|f| f.exists());
        let (clicks, clicked) = tokio::sync::mpsc::unbounded_channel();
        let start = Task::batch([
            // Without a tray there would be no way to get a window later.
            if hidden {
                Task::none()
            } else {
                app.open_window()
            },
            Task::run(channel(events), Msg::Backend),
            Task::run(channel(clicked), |c| match c {
                tray::Click::Show => Msg::Show,
                tray::Click::Quit => Msg::Quit,
            }),
            Task::perform(tray::start(clicks), Msg::TrayReady),
            Task::run(woken(wake), |caller| Msg::Woken(caller, outdated())),
            system::theme().map(Msg::SystemTheme),
        ]);
        Ok((app, start))
    }

    fn open_window(&mut self) -> Task<Msg> {
        let (id, open) = window::open(window::Settings {
            size: iced::Size::new(1080.0, 720.0),
            min_size: Some(iced::Size::new(760.0, 480.0)),
            platform_specific: window::settings::PlatformSpecific {
                application_id: crate::APP_ID.into(),
                ..Default::default()
            },
            exit_on_close_request: false,
            ..Default::default()
        });
        self.window = Some(id);
        open.discard()
    }

    fn show(&mut self) -> Task<Msg> {
        match self.window {
            Some(id) => Task::batch([
                window::minimize(id, false),
                window::gain_focus(id),
                window::request_user_attention(id, Some(window::UserAttention::Informational)),
            ]),
            None => self.open_window(),
        }
    }

    /// Whether quitting now would lose nothing the user is in the middle of.
    fn idling(&self) -> bool {
        self.call.is_none()
            && self.recording.is_none()
            && self.editing.is_none()
            && self.files.is_empty()
            && self.composer.text().trim().is_empty()
            && self.drafts.values().all(|d| d.trim().is_empty())
    }

    fn quit(&mut self) -> Task<Msg> {
        if self.closing {
            return iced::exit();
        }
        self.closing = true;
        self.send(Command::Quit);
        // The connection normally closes well before this.
        Task::perform(
            async { tokio::time::sleep(Duration::from_secs(6)).await },
            |_| Msg::Quit,
        )
    }

    /// The state without anything running, also used by tests.
    fn idle(paths: Paths, commands: UnboundedSender<Command>) -> anyhow::Result<Self> {
        let store = Store::open(&paths.messages())?;
        let saved = std::fs::read_to_string(paths.settings()).unwrap_or_default();
        let prefs = Prefs::parse(&saved);
        let own = std::fs::read_to_string(paths.own()).unwrap_or_default();
        let mut app = Self {
            own: custom::Own::parse(&own),
            chat_wall: None,
            edit: None,
            look_text: None,
            folder_edit: None,
            store,
            paths,
            commands,
            link: Link::Starting,
            qr: None,
            qr_expired: false,
            phone: String::new(),
            pair_code: None,
            pair_busy: false,
            sync: None,
            me: String::new(),
            chats: Vec::new(),
            search: String::new(),
            hits: Vec::new(),
            people: Vec::new(),
            new_chat: None,
            filter: Filter::All,
            poll: None,
            add_menu: false,
            tray: None,
            tray_items: Vec::new(),
            call: None,
            clips: HashMap::new(),
            started: Instant::now(),
            clock: Duration::ZERO,
            presence: HashMap::new(),
            avatars: HashMap::new(),
            asked: HashSet::new(),
            recovering: HashSet::new(),
            open: None,
            rows: Vec::new(),
            limit: PAGE,
            pictures: HashMap::new(),
            composer: text_editor::Content::new(),
            drafts: HashMap::new(),
            reply_to: None,
            editing: None,
            files: Vec::new(),
            menu: None,
            highlight: None,
            typing: HashMap::new(),
            typing_sent: None,
            busy_media: HashSet::new(),
            failed_media: HashSet::new(),
            settings: false,
            confirm_logout: false,
            accent_text: String::new(),
            prefs,
            wallpaper: None,
            autostart: false,
            system: Mode::None,
            emoji_query: String::new(),
            emoji_group: 0,
            react_to: None,
            recording: None,
            sounds: HashMap::new(),
            playing: None,
            paused: HashMap::new(),
            speed: 1.0,
            heard: HashSet::new(),
            viewing: None,
            picker: None,
            chat_menu: None,
            scheduled: Vec::new(),
            later: None,
            new_from: None,
            far: false,
            window: None,
            tray_icon: None,
            told_unread: 0,
            focused: true,
            error: None,
            closing: false,
        };
        app.accent_text = prefs::hex(app.scheme().colors[theme::ACCENT]);
        app.load_wallpaper();
        app.reload_chats();
        app.reload_avatars();
        Ok(app)
    }

    fn unread(&self) -> usize {
        self.chats
            .iter()
            .filter(|c| c.unread > 0 && !c.muted && !c.archived)
            .count()
    }

    pub fn title(&self) -> String {
        match self.unread() {
            0 => crate::APP_NAME.into(),
            n => format!("({n}) {}", crate::APP_NAME),
        }
    }

    pub fn theme(&self) -> Theme {
        theme::build(&self.scheme())
    }

    pub fn zoom(&self) -> f32 {
        f32::from(self.prefs.zoom) / 100.0
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        let playing = self.focused
            && !self.settings
            && self.poll.is_none()
            && self.clips.values().any(Option::is_some);
        Subscription::batch([
            if playing {
                iced::time::every(Duration::from_millis(66)).map(Msg::Frame)
            } else {
                Subscription::none()
            },
            // Moves the clock of a running call.
            if self.call.is_some() {
                iced::time::every(Duration::from_secs(1)).map(|_| Msg::Tick)
            } else {
                Subscription::none()
            },
            system::theme_changes().map(Msg::SystemTheme),
            window::close_requests().map(|_| Msg::CloseRequested),
            window::close_events().map(Msg::Closed),
            iced::event::listen_with(|event, status, _| match event {
                iced::Event::Window(window::Event::Focused) => Some(Msg::Focus(true)),
                iced::Event::Window(window::Event::Unfocused) => Some(Msg::Focus(false)),
                iced::Event::Window(window::Event::FileDropped(p)) => Some(Msg::Picked(vec![p])),
                // Fields that used the key themselves do not trigger shortcuts.
                iced::Event::Keyboard(k @ keyboard::Event::KeyPressed { .. })
                    if status == iced::event::Status::Ignored =>
                {
                    Some(Msg::Key(k))
                }
                _ => None,
            }),
            iced::time::every(Duration::from_secs(5)).map(|_| Msg::Tick),
        ])
    }

    fn send(&self, c: Command) {
        if self.commands.send(c).is_err() {
            log::error!("the backend is gone");
        }
    }

    fn try_load<T: Default>(&mut self, what: anyhow::Result<T>) -> T {
        what.unwrap_or_else(|e| {
            log::error!("store: {e:#}");
            self.error = Some(format!("Could not read saved messages: {e:#}"));
            T::default()
        })
    }

    fn reload_chats(&mut self) {
        let r = self.store.chats();
        let read = r.is_ok();
        self.chats = self.try_load(r);
        if read {
            self.tidy_own();
        }
        let who = self.chats.iter().map(|c| c.jid.clone()).collect();
        self.ask_avatars(who);
    }

    fn reload_avatars(&mut self) {
        let r = self.store.avatars();
        let all = self.try_load(r);
        let mut old = std::mem::take(&mut self.avatars);
        for (jid, path) in all {
            // Paths contain the picture's id, so a new picture has a new path.
            let shown = match old.remove(&jid) {
                Some(known) if known.0 == path => known,
                // Decoded here, as files appear only some frames later.
                _ => match ::image::open(&path) {
                    Ok(img) => {
                        let img = img.into_rgba8();
                        let (w, h) = img.dimensions();
                        (path, image::Handle::from_rgba(w, h, img.into_raw()))
                    }
                    Err(e) => {
                        log::warn!("unreadable profile picture: {e}");
                        continue;
                    }
                },
            };
            self.avatars.insert(jid, shown);
        }
    }

    fn ask_avatars(&mut self, who: Vec<String>) {
        if self.link != Link::Online {
            return;
        }
        let new: Vec<String> = who
            .into_iter()
            .filter(|j| !j.is_empty() && self.asked.insert(j.clone()))
            .collect();
        if !new.is_empty() {
            self.send(Command::Avatars(new));
        }
    }

    fn reload_messages(&mut self) {
        let Some(chat) = self.open.clone() else {
            return;
        };
        // A chat known only by its private id may have been merged by now.
        let r = self.store.canon(&chat);
        let canon = self.try_load(r);
        if !canon.is_empty() && canon != chat {
            self.open = Some(canon.clone());
        }
        let chat = self.open.clone().unwrap_or(chat);
        let r = self.store.messages(&chat, self.limit);
        self.rows = self.try_load(r);
        let r = self.store.scheduled(&chat);
        self.scheduled = self.try_load(r);
        for Row { msg, .. } in &self.rows {
            let key = (msg.chat.clone(), msg.id.clone());
            if msg.content.kind == Kind::Audio
                && !self.sounds.contains_key(&key)
                && let Some(v) = backend::convert::voice(&msg.raw)
            {
                let sound = Sound {
                    seconds: v.seconds as f32,
                    bars: v.bars,
                    recorded: v.recorded,
                };
                self.sounds.insert(key, sound);
            }
        }
        self.load_pictures();
        if is_group(&chat) {
            let who = self.rows.iter().map(|r| r.msg.sender.clone()).collect();
            self.ask_avatars(who);
        }
    }

    fn load_pictures(&mut self) {
        let mut wanted = Vec::new();
        for Row { msg, .. } in &self.rows {
            let key = (msg.chat.clone(), msg.id.clone());
            if msg.media_path.is_some() {
                self.busy_media.remove(&key);
            }
            if msg.deleted
                || !matches!(
                    msg.content.kind,
                    Kind::Image | Kind::Sticker | Kind::Video | Kind::Gif
                )
            {
                self.pictures.remove(&key);
                let wants = msg.content.kind == Kind::Audio
                    && !msg.deleted
                    && msg.media_path.is_none()
                    && self.sounds.contains_key(&key);
                if wants && self.may_fetch(msg, &key) {
                    self.busy_media.insert(key.clone());
                    wanted.push(key);
                }
                continue;
            }
            let file = msg
                .media_path
                .as_ref()
                .filter(|_| !matches!(msg.content.kind, Kind::Video | Kind::Gif));
            let have = self.pictures.get(&key).map(|p| p.0);
            if let Some(path) = file {
                if have != Some(true) {
                    self.pictures
                        .insert(key, (true, image::Handle::from_path(path)));
                }
                continue;
            }
            if have.is_none()
                && let Some(t) = &msg.content.thumb
            {
                self.pictures
                    .insert(key.clone(), (false, image::Handle::from_bytes(t.clone())));
            }
            if self.may_fetch(msg, &key) {
                self.busy_media.insert(key.clone());
                wanted.push(key);
            }
        }
        for (chat, id) in wanted {
            self.send(Command::Download { chat, id });
        }
    }

    fn may_fetch(&self, m: &Message, key: &(String, String)) -> bool {
        m.media_path.is_none()
            && backend::auto_download(m.content.kind, m.content.size)
            && self.link == Link::Online
            && !self.failed_media.contains(key)
            && !self.busy_media.contains(key)
    }

    /// Start decoding the newest animations of the open chat, drop the rest.
    fn load_clips(&mut self) -> Task<Msg> {
        let wanted: Vec<_> = self
            .rows
            .iter()
            .rev()
            .filter(|r| {
                let c = &r.msg.content;
                !r.msg.deleted
                    && (c.kind == Kind::Gif
                        || c.kind == Kind::Sticker && c.mime.as_deref() == Some("image/webp"))
            })
            .filter_map(|r| {
                let key = (r.msg.chat.clone(), r.msg.id.clone());
                Some((key, r.msg.media_path.clone()?))
            })
            .take(MAX_CLIPS)
            .collect();
        self.clips
            .retain(|key, _| wanted.iter().any(|(k, _)| k == key));
        let mut tasks = Vec::new();
        for (key, path) in wanted {
            if self.clips.contains_key(&key) {
                continue;
            }
            self.clips.insert(key.clone(), None);
            let work = async move {
                let load = move || crate::clip::load(path.as_ref());
                match tokio::task::spawn_blocking(load).await {
                    Ok(Ok(frames)) => frames,
                    Ok(Err(e)) => {
                        log::warn!("animation not shown: {e:#}");
                        Vec::new()
                    }
                    Err(e) => {
                        log::warn!("animation not shown: {e}");
                        Vec::new()
                    }
                }
            };
            tasks.push(Task::perform(work, move |frames| {
                Msg::ClipReady(key.clone(), Clips(Arc::new(Mutex::new(Some(frames)))))
            }));
        }
        Task::batch(tasks)
    }

    fn open_tray(&mut self, tray: Tray) {
        let kind = match tray {
            Tray::Stickers => Kind::Sticker,
            Tray::Gifs => Kind::Gif,
            Tray::Emoji => {
                self.tray_items.clear();
                self.tray = Some(tray);
                return;
            }
        };
        let r = self.store.collection(kind, 60);
        self.tray_items = self
            .try_load(r)
            .into_iter()
            .filter(|(path, _)| std::path::Path::new(path).exists())
            .filter_map(|(path, thumb)| {
                let shown = match tray {
                    Tray::Stickers => image::Handle::from_path(&path),
                    _ => image::Handle::from_bytes(thumb?),
                };
                Some((path.into(), shown))
            })
            .collect();
        self.tray = Some(tray);
    }

    pub(crate) fn chat(&self) -> Option<&Chat> {
        let open = self.open.as_deref()?;
        self.chats
            .iter()
            .chain(&self.new_chat)
            .find(|c| c.jid == open)
    }

    pub(crate) fn row(&self, id: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.msg.id == id)
    }

    pub(crate) fn can_edit(&self, m: &Message) -> bool {
        m.from_me
            && !m.deleted
            && m.content.kind == Kind::Text
            && m.status >= Status::Sent
            && crate::store::now() - m.ts < EDIT_WINDOW
    }

    fn seen(&mut self) {
        if self.focused
            && !self.settings
            && let Some(c) = self.chat()
            && c.unread > 0
        {
            self.send(Command::MarkRead(c.jid.clone(), self.prefs.receipts));
        }
    }

    fn open_chat(&mut self, jid: String, limit: usize) -> Task<Msg> {
        if self.open.as_ref() != Some(&jid) {
            self.stop_typing();
            if let Some(old) = self.open.take() {
                if self.editing.is_none() {
                    self.drafts.insert(old, self.composer.text());
                }
                self.pictures.clear();
            }
            let draft = self.drafts.remove(&jid).unwrap_or_default();
            self.set_composer(&draft);
            self.reply_to = None;
            self.editing = None;
            self.files.clear();
            self.poll = None;
            self.later = None;
            self.react_to = None;
            self.sounds.clear();
            if self.recording.is_some() {
                self.send(Command::Recorded(None));
            }
            self.add_menu = false;
            self.tray = None;
            self.recovering.clear();
            self.look_text = None;
        }
        let unread = self
            .chats
            .iter()
            .find(|c| c.jid == jid)
            .map_or(0, |c| c.unread as usize);
        let same = self.open.as_ref() == Some(&jid);
        self.menu = None;
        self.chat_menu = None;
        self.picker = None;
        self.viewing = None;
        self.highlight = None;
        self.far = false;
        self.settings = false;
        self.limit = limit.max(PAGE);
        self.open = Some(jid.clone());
        self.reload_messages();
        self.load_chat_wall();
        if !same || unread > 0 {
            self.new_from = unread
                .checked_sub(1)
                .and_then(|n| self.rows.iter().filter(|r| !r.msg.from_me).nth_back(n))
                .map(|r| r.msg.id.clone());
        }
        self.send(Command::Watch(jid));
        self.seen();
        Task::batch([to_newest(), operation::focus(COMPOSER)])
    }

    fn set_composer(&mut self, text: &str) {
        self.composer = text_editor::Content::with_text(text);
        self.composer
            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    }

    fn stop_typing(&mut self) {
        if self.typing_sent.take().is_some()
            && let Some(chat) = self.open.clone()
        {
            self.send(Command::Typing {
                chat,
                active: false,
            });
        }
    }

    fn submit(&mut self) -> Task<Msg> {
        let Some(chat) = self.open.clone() else {
            return Task::none();
        };
        let text = self.composer.text().trim().to_owned();
        self.new_from = None;
        if !self.files.is_empty() {
            // The caption belongs to the first one.
            let mut caption = text;
            for path in std::mem::take(&mut self.files) {
                self.send(Command::SendFile {
                    chat: chat.clone(),
                    path,
                    caption: std::mem::take(&mut caption),
                    sticker: false,
                });
            }
        } else if text.is_empty() {
            return Task::none();
        } else if let Some(id) = self.editing.take() {
            if self.row(&id).is_some_and(|r| r.msg.content.text != text) {
                self.send(Command::Edit { chat, id, text });
            }
        } else {
            let reply_to = self.reply_to.take();
            self.send(Command::SendText {
                chat,
                text,
                reply_to,
            });
        }
        self.typing_sent = None;
        self.set_composer("");
        Task::batch([to_newest(), operation::focus(COMPOSER)])
    }

    fn save_settings(&mut self) {
        if let Err(e) = std::fs::write(self.paths.settings(), self.prefs.text()) {
            self.error = Some(format!("Could not save settings: {e}"));
        }
    }

    fn set(&mut self, set: Set) {
        let p = &mut self.prefs;
        match set {
            Set::Theme(c) => {
                p.theme = c;
                self.edit = None;
                self.accent_text = prefs::hex(p.accent);
            }
            Set::Accent(c) => {
                p.accent = c;
                self.accent_text = prefs::hex(c);
                self.edit = None;
                if self.prefs.theme == Choice::Custom {
                    self.change_theme(|s| s.set_accent(c));
                }
            }
            Set::Wallpaper(w) => p.wallpaper = w,
            Set::Dim(n) => p.dim = n,
            Set::Text(n) => p.text = n,
            Set::Zoom(n) => p.zoom = n,
            Set::Corner(n) => p.corner = n,
            Set::Sidebar(n) => p.sidebar = n,
            Set::Compact(on) => p.compact = on,
            Set::EnterSends(on) => p.enter_sends = on,
            Set::Notifications(on) => p.notifications = on,
            Set::Previews(on) => p.previews = on,
            Set::Receipts(on) => p.receipts = on,
            Set::Typing(on) => {
                p.typing = on;
                if !on {
                    self.stop_typing();
                }
            }
            Set::Online(on) => {
                p.online = on;
                self.send_active();
            }
            Set::Background(on) => p.background = on,
        }
        self.save_settings();
    }

    /// WhatsApp shows us as online only while the window is in use, and never
    /// if that is switched off.
    fn send_active(&self) {
        self.send(Command::Active(self.focused && self.prefs.online));
    }

    fn load_wallpaper(&mut self) {
        // By content: a new picture has the same path as the old one.
        self.wallpaper = std::fs::read(self.paths.wallpaper())
            .ok()
            .map(image::Handle::from_bytes);
    }

    /// The chats offered by the switcher, best first.
    pub(crate) fn picks(&self) -> Vec<&Chat> {
        let Some(p) = &self.picker else {
            return Vec::new();
        };
        let q = p.query.trim().to_lowercase();
        let mut all: Vec<_> = self
            .chats
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&q))
            .collect();
        // The order is by activity; names that start with it come first.
        all.sort_by_key(|c| !c.name.to_lowercase().starts_with(&q));
        all.truncate(9);
        all
    }

    /// Pictures of the open chat that can be shown large.
    fn viewable(&self) -> Vec<&str> {
        self.rows
            .iter()
            .filter(|r| {
                r.msg.content.kind == Kind::Image && !r.msg.deleted && r.msg.media_path.is_some()
            })
            .map(|r| r.msg.id.as_str())
            .collect()
    }

    fn play(&mut self, id: String, share: Option<f32>) {
        let Some(m) = self.row(&id).map(|r| r.msg.clone()) else {
            return;
        };
        let key = (m.chat.clone(), id.clone());
        let Some(path) = m.media_path.map(PathBuf::from) else {
            return;
        };
        let length = self.sounds.get(&key).map_or(0.0, |s| s.seconds);
        let running = self
            .playing
            .take_if(|p| p.id == id && p.chat == m.chat)
            .map(|p| p.at);
        let from = match (share, running) {
            (Some(s), _) => s * length,
            (None, Some(at)) => {
                self.paused.insert(key, at);
                self.send(Command::StopPlaying);
                return;
            }
            (None, None) => self.paused.remove(&key).unwrap_or(0.0),
        };
        self.playing = Some(Playing {
            chat: m.chat.clone(),
            id: id.clone(),
            at: from,
            total: length,
        });
        let first = self.heard.insert(id.clone());
        self.send(Command::Play {
            chat: m.chat,
            id,
            path,
            from,
            speed: self.speed,
            tell: first && self.prefs.receipts,
        });
    }

    fn insert_text(&mut self, text: &str) {
        self.composer
            .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                Arc::new(text.to_owned()),
            )));
    }

    /// Turn `:tada:` into the emoji as soon as the second colon is typed.
    fn shortcode(&mut self) {
        let cursor = self.composer.cursor().position;
        let text = self.composer.text();
        let Some(line) = text.lines().nth(cursor.line) else {
            return;
        };
        let Some(line) = line.get(..cursor.column) else {
            return;
        };
        let Some((_, name)) = line.strip_suffix(':').and_then(|l| l.rsplit_once(':')) else {
            return;
        };
        let Some(e) = emojis::get_by_shortcode(name) else {
            return;
        };
        for _ in 0..name.chars().count() + 2 {
            self.composer
                .perform(text_editor::Action::Edit(text_editor::Edit::Backspace));
        }
        self.insert_text(e.as_str());
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        // These come many times a second and change nothing below.
        let frequent = matches!(
            msg,
            Msg::Frame(_)
                | Msg::Scrolled(..)
                | Msg::Backend(Event::Playing(_) | Event::Recording(_))
        );
        let task = self.handle(msg);
        if frequent {
            return task;
        }
        let unread = self.unread();
        let badge = match &self.tray_icon {
            Some(t) if self.told_unread != unread => {
                self.told_unread = unread;
                Task::future(t.clone().set_unread(unread)).discard()
            }
            _ => Task::none(),
        };
        Task::batch([task, self.load_clips(), badge])
    }

    fn handle(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Backend(e) => return self.on_event(e),
            Msg::Phone(p) => {
                self.phone = p
                    .chars()
                    .filter(|c| c.is_ascii_digit() || "+ -()".contains(*c))
                    .collect();
            }
            Msg::PairWithPhone => {
                if self.phone.chars().filter(char::is_ascii_digit).count() < 7 {
                    self.error = Some("Enter the full number with its country code.".into());
                } else {
                    self.pair_busy = true;
                    self.error = None;
                    self.send(Command::PairWithPhone(self.phone.clone()));
                }
            }
            Msg::NewCode => {
                self.qr_expired = false;
                self.pair_code = None;
                self.send(Command::Reconnect);
            }
            Msg::Search(q) => {
                self.hits = if q.trim().chars().count() >= 2 {
                    let r = self.store.search(q.trim(), 50);
                    self.try_load(r)
                } else {
                    Vec::new()
                };
                self.people = if q.trim().is_empty() {
                    Vec::new()
                } else {
                    let r = self.store.find_new(q.trim(), 20);
                    self.try_load(r)
                };
                self.search = q;
            }
            Msg::Open(jid) => return self.open_chat(jid, PAGE),
            Msg::OpenNew(chat) => {
                let jid = chat.jid.clone();
                self.new_chat = Some(chat);
                return self.open_chat(jid, PAGE);
            }
            Msg::OpenAt(jid, id) => {
                let r = self.store.depth(&jid, &id);
                let depth = self.try_load(r);
                let focus = self.open_chat(jid, depth + 10);
                self.highlight = Some(id.clone());
                // Rows differ in height, so aim by position in the list.
                let at = self.rows.iter().position(|r| r.msg.id == id).unwrap_or(0);
                let y = 1.0 - at as f32 / self.rows.len().max(1) as f32;
                let jump = operation::snap_to(
                    MESSAGES,
                    iced::widget::scrollable::RelativeOffset { x: 0.0, y },
                );
                // In this order: opening a chat goes to the newest message.
                return focus.chain(jump);
            }
            Msg::Filter(f) => self.filter = f,
            Msg::AddMenu(on) => {
                self.add_menu = on;
                self.tray = None;
            }
            Msg::Tray(None) => {
                self.tray = None;
                self.react_to = None;
            }
            Msg::Tray(Some(t)) => {
                self.add_menu = false;
                self.react_to = None;
                self.emoji_query.clear();
                self.open_tray(t);
            }
            Msg::TrayFile => {
                let Some(tray) = self.tray else {
                    return Task::none();
                };
                return Task::perform(
                    async move {
                        let (title, kinds): (_, &[&str]) = match tray {
                            Tray::Stickers => ("Choose a picture", &["webp", "png", "jpg", "jpeg"]),
                            _ => ("Choose a GIF", &["gif"]),
                        };
                        rfd::AsyncFileDialog::new()
                            .set_title(title)
                            .add_filter("Pictures", kinds)
                            .pick_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    move |p| Msg::TrayPicked(tray, p),
                );
            }
            Msg::TrayPicked(tray, Some(path)) => return self.update(Msg::TraySend(tray, path)),
            Msg::TrayPicked(_, None) => {}
            Msg::TraySend(tray, path) => {
                if let Some(chat) = self.open.clone() {
                    self.tray = None;
                    self.send(Command::SendFile {
                        chat,
                        path,
                        caption: String::new(),
                        sticker: tray == Tray::Stickers,
                    });
                    return Task::batch([to_newest(), operation::focus(COMPOSER)]);
                }
            }
            Msg::ClipReady(key, clips) => {
                let frames = clips.0.lock().ok().and_then(|mut c| c.take());
                if let Some(slot) = self.clips.get_mut(&key) {
                    *slot = frames.and_then(Clip::new);
                }
            }
            Msg::Frame(t) => self.clock = t.saturating_duration_since(self.started),
            Msg::Call(chat) => self.send(Command::Call(chat)),
            Msg::Answer => self.send(Command::Answer),
            Msg::HangUp => self.send(Command::HangUp),
            Msg::Mute(on) => self.send(Command::Mute(on)),
            Msg::PollOpen(on) => {
                self.add_menu = false;
                self.poll = on.then(Draft::new);
            }
            Msg::PollQuestion(q) => {
                if let Some(p) = &mut self.poll {
                    p.question = q;
                }
            }
            Msg::PollOption(i, text) => {
                if let Some(p) = &mut self.poll
                    && let Some(o) = p.options.get_mut(i)
                {
                    *o = text;
                    if p.options.iter().all(|o| !o.is_empty()) && p.options.len() < MAX_OPTIONS {
                        p.options.push(String::new());
                    }
                }
            }
            Msg::PollMultiple(on) => {
                if let Some(p) = &mut self.poll {
                    p.multiple = on;
                }
            }
            Msg::PollCreate => {
                if let Some(chat) = self.open.clone()
                    && let Some(p) = self.poll.take_if(|p| p.problem().is_none())
                {
                    self.send(Command::CreatePoll {
                        chat,
                        question: p.question.trim().to_owned(),
                        options: p.filled(),
                        multiple: p.multiple,
                    });
                    return to_newest();
                }
            }
            Msg::Vote(id, option) => {
                let picks = self
                    .row(&id)
                    .and_then(|r| r.poll.as_ref())
                    .and_then(|p| p.toggled(option));
                if let (Some(options), Some(chat)) = (picks, self.open.clone()) {
                    self.send(Command::Vote { chat, id, options });
                }
            }
            Msg::Recover(id) => {
                if let Some(chat) = self.open.clone() {
                    self.recovering.insert(id.clone());
                    self.send(Command::Recover { chat, id });
                }
            }
            Msg::Compose(action) => {
                let edit = action.is_edit();
                self.composer.perform(action);
                if edit && let Some(chat) = self.open.clone() {
                    self.shortcode();
                    let due = self.prefs.typing
                        && self
                            .typing_sent
                            .is_none_or(|t| t.elapsed() > Duration::from_secs(8));
                    if self.composer.text().trim().is_empty() {
                        self.stop_typing();
                    } else if due && self.link == Link::Online {
                        self.typing_sent = Some(Instant::now());
                        self.send(Command::Typing { chat, active: true });
                    }
                }
            }
            Msg::Send => return self.submit(),
            Msg::Attach => {
                self.add_menu = false;
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose a file to send")
                            .pick_files()
                            .await
                            .unwrap_or_default()
                            .iter()
                            .map(|f| f.path().to_owned())
                            .collect()
                    },
                    Msg::Picked,
                );
            }
            Msg::Picked(mut paths) => {
                paths.retain(|p| p.is_file() && !self.files.contains(p));
                if self.open.is_none() || paths.is_empty() {
                    return Task::none();
                }
                self.files.extend(paths);
                self.reply_to = None;
                self.editing = None;
                return operation::focus(COMPOSER);
            }
            Msg::CancelFile(i) => {
                if i < self.files.len() {
                    self.files.remove(i);
                }
            }
            Msg::CancelContext => {
                if self.editing.take().is_some() {
                    self.set_composer("");
                }
                self.reply_to = None;
            }
            Msg::Menu(id) => {
                self.menu = id;
                self.chat_menu = None;
            }
            Msg::Reply(id) => {
                if self.editing.take().is_some() {
                    self.set_composer("");
                }
                self.menu = None;
                self.files.clear();
                self.reply_to = Some(id);
                return operation::focus(COMPOSER);
            }
            Msg::Edit(id) => {
                self.menu = None;
                self.reply_to = None;
                self.files.clear();
                if let Some(text) = self.row(&id).map(|r| r.msg.content.text.clone()) {
                    self.set_composer(&text);
                    self.editing = Some(id);
                }
                return operation::focus(COMPOSER);
            }
            Msg::Copy(id) => {
                self.menu = None;
                if let Some(r) = self.row(&id) {
                    return clipboard::write(r.msg.content.text.clone());
                }
            }
            Msg::Delete(id) => {
                self.menu = None;
                if let Some(chat) = self.open.clone() {
                    self.send(Command::Delete { chat, id });
                }
            }
            Msg::React(id, emoji) => {
                self.menu = None;
                self.react_to = None;
                // Choosing the same emoji again takes the reaction back.
                let again = self
                    .row(&id)
                    .is_some_and(|r| r.reactions.iter().any(|g| g.0 == emoji && g.2));
                if let Some(chat) = self.open.clone() {
                    let emoji = if again { String::new() } else { emoji };
                    self.send(Command::React { chat, id, emoji });
                }
            }
            Msg::Retry(id) => {
                self.menu = None;
                if let Some(chat) = self.open.clone() {
                    self.send(Command::Retry { chat, id });
                }
            }
            Msg::Download(id) => {
                if let Some(chat) = self.open.clone() {
                    let key = (chat.clone(), id.clone());
                    self.failed_media.remove(&key);
                    self.busy_media.insert(key);
                    self.send(Command::Download { chat, id });
                }
            }
            Msg::OpenFile(id) => {
                let found = self
                    .row(&id)
                    .map(|r| (r.msg.content.kind, r.msg.media_path.clone()));
                // Documents are only ever saved: opening one could run it.
                if let Some((Kind::Image, Some(_))) = found
                    && self.viewing.is_none()
                {
                    self.viewing = Some(id);
                } else if let Some((kind, Some(path))) = found
                    && kind != Kind::Document
                    && let Err(e) = open::that_detached(path)
                {
                    self.error = Some(format!("Could not open the file: {e}"));
                }
            }
            Msg::SaveFile(id) => {
                self.menu = None;
                let Some(m) = self.row(&id).map(|r| r.msg.clone()) else {
                    return Task::none();
                };
                let Some(from) = m.media_path.map(PathBuf::from) else {
                    return Task::none();
                };
                let name = suggested_name(m.content.kind, m.content.file_name.as_deref(), &from);
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("Save file")
                            .set_file_name(name)
                            .save_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    move |to| Msg::SaveTo(from.clone(), to),
                );
            }
            Msg::SaveTo(from, Some(to)) => {
                if let Err(e) = std::fs::copy(from, to) {
                    self.error = Some(format!("Could not save the file: {e}"));
                }
            }
            Msg::SaveTo(_, None) => {}
            Msg::OpenLink(url) => {
                let web = url.starts_with("https://") || url.starts_with("http://");
                if web && let Err(e) = open::that_detached(url) {
                    self.error = Some(format!("Could not open the link: {e}"));
                }
            }
            Msg::Older => {
                let before = self.rows.len();
                self.limit += PAGE;
                self.reload_messages();
                if self.rows.len() == before
                    && let Some(chat) = self.open.clone()
                {
                    self.send(Command::LoadOlder(chat));
                }
            }
            Msg::Settings(on) => {
                self.settings = on;
                self.confirm_logout = false;
                self.seen();
            }
            Msg::Set(set) => self.set(set),
            Msg::Custom(what) => return self.custom(what),
            Msg::AccentText(t) => {
                if let Some(c) = prefs::color(&t) {
                    self.set(Set::Accent(c));
                }
                self.accent_text = t;
            }
            Msg::WallpaperFile => {
                return Task::perform(choose_picture(), Msg::WallpaperPicked);
            }
            Msg::WallpaperPicked(None) => {}
            Msg::WallpaperPicked(Some(path)) => {
                match save_wallpaper(&path, &self.paths.wallpaper()) {
                    Ok(()) => {
                        self.load_wallpaper();
                        self.set(Set::Wallpaper(Wallpaper::Picture));
                    }
                    Err(e) => self.error = Some(format!("Could not use this picture: {e:#}")),
                }
            }
            Msg::Paste => {
                let dir = self.paths.media();
                let work = tokio::task::spawn_blocking(move || pasted_picture(&dir));
                return Task::perform(work, |r| Msg::PastedImage(r.ok().flatten()));
            }
            Msg::PastedImage(Some(path)) => return self.update(Msg::Picked(vec![path])),
            Msg::PastedImage(None) => return clipboard::read().map(Msg::PastedText),
            Msg::PastedText(t) => {
                if let Some(t) = t {
                    self.insert_text(&t);
                }
            }
            Msg::Emoji(e) => {
                self.prefs.used_emoji(&e);
                self.save_settings();
                if let Some(id) = self.react_to.take() {
                    self.tray = None;
                    return self.update(Msg::React(id, e));
                }
                self.insert_text(&e);
            }
            Msg::EmojiSearch(q) => self.emoji_query = q,
            Msg::EmojiGroup(g) => {
                self.emoji_group = g;
                self.emoji_query.clear();
            }
            Msg::ReactMore(id) => {
                self.menu = None;
                self.add_menu = false;
                self.emoji_query.clear();
                self.open_tray(Tray::Emoji);
                self.react_to = Some(id);
            }
            Msg::Record => {
                self.tray = None;
                self.add_menu = false;
                self.send(Command::Record);
            }
            Msg::Recorded(keep) => {
                // Less than half a second is a slip of the hand.
                let long = self.recording.as_ref().is_some_and(|r| r.0 >= 0.5);
                let to = self.open.clone().filter(|_| keep && long);
                self.recording = None;
                self.send(Command::Recorded(to));
                return Task::batch([to_newest(), operation::focus(COMPOSER)]);
            }
            Msg::Play(id, share) => self.play(id, share),
            Msg::Speed => {
                self.speed = match self.speed {
                    s if s < 1.25 => 1.5,
                    s if s < 1.75 => 2.0,
                    _ => 1.0,
                };
                // Go on from the same place at the new speed.
                if let Some(p) = &self.playing {
                    let (id, share) = (p.id.clone(), p.at / p.total.max(0.1));
                    self.play(id, Some(share));
                }
            }
            Msg::ViewPicture(id) => {
                self.menu = None;
                self.viewing = id;
            }
            Msg::ViewNext(by) => {
                let all = self.viewable();
                let at = all
                    .iter()
                    .position(|id| self.viewing.as_deref() == Some(id));
                let next = at
                    .and_then(|i| i.checked_add_signed(by as isize))
                    .and_then(|i| all.get(i))
                    .map(|id| (*id).to_owned());
                if next.is_some() {
                    self.viewing = next;
                }
            }
            Msg::Switcher => {
                self.picker = match self.picker {
                    Some(_) => None,
                    None => Some(Picker::default()),
                };
                return operation::focus(PICKER);
            }
            Msg::Forward(id) => {
                self.menu = None;
                self.viewing = None;
                self.picker = Some(Picker {
                    forward: Some(id),
                    ..Default::default()
                });
                return operation::focus(PICKER);
            }
            Msg::PickerText(q) => {
                if let Some(p) = &mut self.picker {
                    p.query = q;
                    p.at = 0;
                }
            }
            Msg::PickerMove(by) => {
                let n = self.picks().len();
                if let Some(p) = &mut self.picker
                    && n > 0
                {
                    p.at = (p.at as i32 + by).rem_euclid(n as i32) as usize;
                }
            }
            Msg::PickerChoose(i) => {
                let at = i.or(self.picker.as_ref().map(|p| p.at));
                let to = at.and_then(|i| self.picks().get(i).map(|c| c.jid.clone()));
                if let (Some(to), Some(p)) = (to, self.picker.take()) {
                    if let (Some(id), Some(chat)) = (p.forward, self.open.clone()) {
                        self.send(Command::Forward {
                            chat,
                            id,
                            to: to.clone(),
                        });
                    }
                    return self.open_chat(to, PAGE);
                }
            }
            Msg::ClosePicker => self.picker = None,
            Msg::ChatMenu(jid) => {
                self.chat_menu = jid;
                self.menu = None;
            }
            Msg::Pin(jid, on) => {
                self.chat_menu = None;
                let pinned = self.chats.iter().filter(|c| c.pinned).count();
                if on && pinned >= MAX_PINNED {
                    self.error = Some(format!("WhatsApp allows {MAX_PINNED} pinned chats."));
                } else {
                    self.send(Command::Pin(jid, on));
                }
            }
            Msg::Archive(jid, on) => {
                self.chat_menu = None;
                self.send(Command::Archive(jid, on));
            }
            Msg::Silence(jid, until) => {
                self.chat_menu = None;
                self.send(Command::Silence(jid, until));
            }
            Msg::MarkUnread(jid) => {
                self.chat_menu = None;
                // Left open, it would count as read again at once.
                if self.open.as_deref() == Some(&jid) {
                    self.stop_typing();
                    self.drafts.insert(jid.clone(), self.composer.text());
                    self.open = None;
                    self.rows.clear();
                    self.set_composer("");
                }
                self.send(Command::MarkUnread(jid));
            }
            Msg::MarkRead(jid) => {
                self.chat_menu = None;
                self.send(Command::MarkRead(jid, self.prefs.receipts));
            }
            Msg::Lookup(number) => self.send(Command::Lookup(number)),
            Msg::Later(on) => {
                self.add_menu = false;
                self.later = on.then(String::new);
            }
            Msg::LaterText(t) => self.later = Some(t),
            Msg::LaterAt(at) => {
                let text = self.composer.text().trim().to_owned();
                if let Some(chat) = self.open.clone()
                    && !text.is_empty()
                {
                    self.later = None;
                    self.stop_typing();
                    self.set_composer("");
                    self.send(Command::Schedule { chat, text, at });
                }
            }
            Msg::LaterCancel(id) => {
                // The text goes back where it came from, if there is room.
                let text = self.scheduled.iter().find(|l| l.id == id);
                if let Some(text) = text.map(|l| l.text.clone())
                    && self.composer.text().trim().is_empty()
                {
                    self.set_composer(&text);
                }
                self.send(Command::Unschedule(id));
            }
            Msg::LaterNow(id) => self.send(Command::SendScheduled(id)),
            Msg::Scrolled(distance, share) => {
                self.far = distance > 400.0;
                if share > 0.97 && self.rows.len() == self.limit {
                    self.limit += PAGE;
                    self.reload_messages();
                }
            }
            Msg::Newest => {
                self.far = false;
                return to_newest();
            }
            Msg::TrayReady(t) => {
                let none = t.is_none();
                self.tray_icon = t;
                if none && self.window.is_none() {
                    return self.open_window();
                }
            }
            Msg::Show => return self.show(),
            Msg::Woken(caller, outdated) => {
                if self.closing || (outdated && self.idling()) {
                    // The caller starts once we are gone.
                    if (&*caller).write_all(RESTART).is_ok() {
                        return if self.closing {
                            Task::none()
                        } else {
                            self.quit()
                        };
                    }
                } else if outdated {
                    self.error = Some(
                        "An update is installed. Finish what you are doing, then quit from the tray and open the app again."
                            .into(),
                    );
                }
                return self.show();
            }
            Msg::Quit => return self.quit(),
            Msg::Closed(id) => {
                if self.window == Some(id) {
                    self.window = None;
                }
            }
            Msg::Clicked(None) => {}
            Msg::Clicked(Some(chat)) => {
                let show = self.show();
                return Task::batch([show, self.open_chat(chat, PAGE)]);
            }
            Msg::Autostart(on) => match set_autostart(on) {
                Ok(()) => self.autostart = on,
                Err(e) => self.error = Some(format!("Could not change this: {e:#}")),
            },
            Msg::AskLogout(on) => self.confirm_logout = on,
            Msg::Logout => {
                self.confirm_logout = false;
                self.send(Command::Logout);
            }
            Msg::DismissError => self.error = None,
            Msg::SystemTheme(m) => self.system = m,
            Msg::Focus(on) => {
                self.focused = on;
                self.send_active();
                self.seen();
            }
            Msg::Key(k) => return self.on_key(k),
            Msg::Tick => {
                self.typing
                    .retain(|_, (_, at)| at.elapsed() < Duration::from_secs(20));
            }
            Msg::CloseRequested => {
                if let Some(id) = self.window
                    && self.tray_icon.is_some()
                    && self.prefs.background
                    && !self.closing
                {
                    self.window = None;
                    self.focused = false;
                    self.send_active();
                    self.stop_typing();
                    if self.recording.take().is_some() {
                        self.send(Command::Recorded(None));
                    }
                    return window::close(id);
                }
                return self.quit();
            }
        }
        Task::none()
    }

    fn on_key(&mut self, event: keyboard::Event) -> Task<Msg> {
        use keyboard::key::{Key, Named};
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };
        match key.as_ref() {
            Key::Named(Named::Escape) => {
                if self.picker.take().is_some() || self.viewing.take().is_some() {
                    // Closed what covered everything.
                } else if self.settings {
                    return self.update(Msg::Settings(false));
                } else if self.recording.is_some() {
                    return self.update(Msg::Recorded(false));
                } else if std::mem::take(&mut self.add_menu)
                    || self.later.take().is_some()
                    || self.folder_edit.take().is_some()
                    || self.look_text.take().is_some()
                    || self.chat_menu.take().is_some()
                    || self.tray.take().is_some()
                    || self.poll.take().is_some()
                    || self.menu.take().is_some()
                    || self.files.pop().is_some()
                {
                    self.react_to = None;
                    // Closed the topmost one; the next press closes the next.
                } else if self.reply_to.is_some() || self.editing.is_some() {
                    return self.update(Msg::CancelContext);
                } else if !self.search.is_empty() {
                    return self.update(Msg::Search(String::new()));
                }
            }
            Key::Named(Named::ArrowDown) if self.picker.is_some() => {
                return self.update(Msg::PickerMove(1));
            }
            Key::Named(Named::ArrowUp) if self.picker.is_some() => {
                return self.update(Msg::PickerMove(-1));
            }
            Key::Named(Named::ArrowLeft) if self.viewing.is_some() => {
                return self.update(Msg::ViewNext(-1));
            }
            Key::Named(Named::ArrowRight) if self.viewing.is_some() => {
                return self.update(Msg::ViewNext(1));
            }
            Key::Named(n @ (Named::ArrowUp | Named::ArrowDown)) if modifiers.alt() => {
                let shown: Vec<_> = self.chats.iter().filter(|c| self.in_filter(c)).collect();
                let at = shown
                    .iter()
                    .position(|c| Some(&c.jid) == self.open.as_ref());
                let next = match (at, n) {
                    (None, _) => Some(0),
                    (Some(i), Named::ArrowUp) => i.checked_sub(1),
                    (Some(i), _) => Some(i + 1),
                };
                if let Some(jid) = next.and_then(|i| shown.get(i)).map(|c| c.jid.clone()) {
                    return self.open_chat(jid, PAGE);
                }
            }
            Key::Character("f") if modifiers.command() => {
                return operation::focus(SEARCH);
            }
            Key::Character("k") if modifiers.command() => {
                return self.update(Msg::Switcher);
            }
            Key::Character(",") if modifiers.command() => {
                return self.update(Msg::Settings(!self.settings));
            }
            _ => {}
        }
        Task::none()
    }

    fn on_event(&mut self, event: Event) -> Task<Msg> {
        match event {
            Event::Resuming => {
                self.link = Link::Connecting;
                self.qr = None;
                self.pair_code = None;
                self.pair_busy = false;
                self.error = None;
            }
            Event::Qr(code) => {
                self.link = Link::Pairing;
                self.qr_expired = false;
                match qr_code::Data::new(code) {
                    Ok(d) => self.qr = Some(d),
                    Err(e) => self.error = Some(format!("Could not draw the QR code: {e}")),
                }
            }
            Event::QrExpired => {
                self.qr = None;
                self.qr_expired = true;
            }
            Event::PairCode(code) => {
                self.pair_busy = false;
                self.pair_code = Some(code);
            }
            Event::PairFailed(e) => {
                self.pair_busy = false;
                self.error = Some(format!("Linking failed: {e}"));
            }
            Event::Online { name } => {
                self.link = Link::Online;
                self.me = name;
                // Those may have failed only because we were offline.
                self.failed_media.clear();
                self.asked.clear();
                self.send_active();
                if let Some(chat) = self.open.clone() {
                    self.send(Command::Watch(chat));
                }
                self.reload_chats();
                self.reload_messages();
                self.seen();
            }
            Event::Offline => {
                if self.link == Link::Online {
                    self.link = Link::Connecting;
                }
                self.typing.clear();
                self.presence.clear();
            }
            Event::LoggedOut(reason) => {
                self.link = Link::Starting;
                self.settings = false;
                self.sync = None;
                self.open = None;
                self.rows.clear();
                self.avatars.clear();
                self.asked.clear();
                self.poll = None;
                self.call = None;
                self.tray = None;
                self.clips.clear();
                self.sounds.clear();
                self.paused.clear();
                self.playing = None;
                self.recording = None;
                self.picker = None;
                self.viewing = None;
                self.chat_menu = None;
                self.later = None;
                self.scheduled.clear();
                self.files.clear();
                self.pictures.clear();
                self.drafts.clear();
                self.hits.clear();
                self.people.clear();
                self.new_chat = None;
                self.search.clear();
                self.set_composer("");
                self.reload_chats();
                if !reason.is_empty() {
                    self.error = Some(format!("This device was unlinked ({reason})."));
                }
            }
            Event::Changed(chat) => {
                self.reload_chats();
                if self.open.as_deref() == Some(&chat) {
                    self.reload_messages();
                    self.seen();
                }
            }
            Event::ChatsChanged => {
                self.reload_chats();
                self.reload_messages();
            }
            Event::Presence { chat, online, seen } => {
                self.presence.insert(chat, (online, seen));
            }
            Event::AvatarsChanged => self.reload_avatars(),
            Event::Call(c) => {
                let ringing =
                    matches!(&c, Some(i) if i.stage == crate::backend::calls::Stage::Ringing);
                let new = self.call.is_none();
                self.call = c;
                // A call nobody can see cannot be answered.
                if ringing && new && self.window.is_none() {
                    return self.show();
                }
            }
            Event::Recording(None) => self.recording = None,
            Event::Recording(Some((seconds, level))) => {
                let r = self.recording.get_or_insert_default();
                r.0 = seconds;
                r.1.push(level);
                if r.1.len() > LEVELS {
                    r.1.remove(0);
                }
            }
            Event::Playing(p) => {
                // Late news about something already stopped does not count.
                if p.is_none() || self.playing.is_some() {
                    self.playing = p;
                }
            }
            Event::Played(chat, id) => {
                self.playing = None;
                self.paused.remove(&(chat.clone(), id.clone()));
                // Go on with the next voice message from the same person.
                let at = self.rows.iter().position(|r| r.msg.id == id);
                let next = at.and_then(|i| Some((&self.rows[i], self.rows.get(i + 1)?)));
                if self.open.as_deref() == Some(&chat)
                    && let Some((this, next)) = next
                    && !next.msg.from_me
                    && this.msg.sender == next.msg.sender
                    && next.msg.content.kind == Kind::Audio
                {
                    self.play(next.msg.id.clone(), None);
                }
            }
            Event::Found(chat) => {
                self.search.clear();
                self.hits.clear();
                self.people.clear();
                return self.update(Msg::OpenNew(chat));
            }
            Event::Typing { chat, who, active } => {
                if active {
                    self.typing.insert(chat, (who, Instant::now()));
                } else {
                    self.typing.remove(&chat);
                }
            }
            Event::Notify(n) => {
                self.typing.remove(&n.chat);
                let muted = self
                    .store
                    .chats()
                    .is_ok_and(|all| all.iter().any(|c| c.jid == n.chat && c.muted));
                let watching = self.focused && self.open.as_deref() == Some(&n.chat);
                if self.prefs.notifications && !muted && !watching {
                    let mut n = n;
                    if !self.prefs.previews {
                        n.body = "New message".into();
                    }
                    return Task::perform(notify(n), Msg::Clicked);
                }
            }
            Event::SyncProgress(p) => self.sync = (p < 100).then_some(p),
            Event::MediaFailed { chat, id } => {
                let key = (chat, id);
                self.busy_media.remove(&key);
                self.failed_media.insert(key);
            }
            Event::Error(e) => {
                self.recovering.clear();
                self.error = Some(e);
            }
            Event::Stopped => {
                if self.closing {
                    return iced::exit();
                }
                self.link = Link::Connecting;
            }
        }
        Task::none()
    }
}

async fn choose_picture() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Choose a background picture")
        .add_filter("Pictures", &["webp", "png", "jpg", "jpeg"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned())
}

fn save_wallpaper(from: &Path, to: &Path) -> anyhow::Result<()> {
    let photo = backend::media::photo(&std::fs::read(from)?)?;
    backend::media::save(to, &photo.jpeg)
}

fn channel<T>(rx: UnboundedReceiver<T>) -> impl futures::Stream<Item = T> {
    futures::stream::unfold(rx, |mut rx| async { rx.recv().await.map(|e| (e, rx)) })
}

/// What a second copy is told if it should take over.
pub const RESTART: &[u8] = b"restart";

/// Whether an update has replaced the program file since we started.
fn outdated() -> bool {
    std::fs::read_link("/proc/self/exe")
        .is_ok_and(|p| p.as_os_str().as_encoded_bytes().ends_with(b" (deleted)"))
}

/// Yields whenever the program is started a second time.
fn woken(path: PathBuf) -> impl futures::Stream<Item = Arc<UnixStream>> {
    futures::stream::unfold(None, move |listener| {
        let path = path.clone();
        async move {
            let listener = match listener {
                Some(l) => l,
                None => {
                    // We hold the lock, so an old one belongs to nobody.
                    let _ = std::fs::remove_file(&path);
                    tokio::net::UnixListener::bind(&path)
                        .inspect_err(|e| log::warn!("no wake-up socket: {e}"))
                        .ok()?
                }
            };
            let caller = listener.accept().await.ok()?.0.into_std().ok()?;
            Some((Arc::new(caller), Some(listener)))
        }
    })
}

/// Save the picture in the clipboard, if there is one.
fn pasted_picture(dir: &Path) -> Option<PathBuf> {
    let img = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let img = ::image::RgbaImage::from_raw(
        img.width.try_into().ok()?,
        img.height.try_into().ok()?,
        img.bytes.into_owned(),
    )?;
    let stamp = chrono::Utc::now().timestamp_millis();
    let path = dir.join(format!("pasted-{stamp}.png"));
    img.save(&path)
        .inspect_err(|e| log::warn!("pasting: {e}"))
        .ok()?;
    Some(path)
}

fn autostart_file() -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("autostart")
            .join(format!("{}.desktop", crate::APP_ID)),
    )
}

fn set_autostart(on: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    let file = autostart_file().context("no settings folder")?;
    if !on {
        return Ok(std::fs::remove_file(file)?);
    }
    std::fs::create_dir_all(file.parent().context("no settings folder")?)?;
    std::fs::write(
        file,
        format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={} --hidden\nIcon={}\n",
            crate::APP_NAME,
            crate::APP_ID,
            crate::ICON
        ),
    )?;
    Ok(())
}

/// Returns the chat if the notification is clicked.
async fn notify(n: backend::Notice) -> Option<String> {
    // Notification text is markup, so a message must not be able to add any.
    let body = n
        .body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let shown = notify_rust::Notification::new()
        .appname(crate::APP_NAME)
        .summary(&n.title)
        .body(&body)
        .icon(crate::ICON)
        .action("default", "Open")
        .hint(notify_rust::Hint::DesktopEntry(crate::APP_ID.into()))
        .show_async()
        .await;
    match shown {
        Ok(handle) => {
            let mut clicked = false;
            handle
                .wait_for_action_async(|r| {
                    clicked = matches!(r, notify_rust::NotificationResponse::Default);
                })
                .await;
            clicked.then_some(n.chat)
        }
        Err(e) => {
            log::warn!("notification not shown: {e}");
            None
        }
    }
}

/// File name for the save dialog; never a path, whatever the sender claims.
fn suggested_name(kind: Kind, claimed: Option<&str>, stored: &std::path::Path) -> String {
    let claimed = claimed
        .filter(|_| kind == Kind::Document)
        .map(|n| n.replace(['/', '\\', '\0'], "_"))
        .map(|n| n.trim_start_matches('.').to_owned())
        .filter(|n| !n.is_empty());
    claimed.unwrap_or_else(|| {
        let ext = stored.extension().and_then(|e| e.to_str()).unwrap_or("bin");
        format!("{}.{ext}", kind.label().to_lowercase())
    })
}

#[cfg(test)]
mod tests;

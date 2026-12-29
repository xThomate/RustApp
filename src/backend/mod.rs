//! Owns the WhatsApp connection. Runs on its own thread and talks to the
//! interface only through `Command` and `Event`.

mod avatars;
pub mod calls;
pub mod convert;
pub mod ingest;
pub mod media;
mod session;
mod sound;
pub mod voice;

use crate::model::Kind;
use crate::store::Store;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub use ingest::Notice;

#[derive(Debug, Clone)]
pub enum Command {
    PairWithPhone(String),
    /// Start over with a new connection, for example after the QR codes ran out.
    Reconnect,
    SendText {
        chat: String,
        text: String,
        reply_to: Option<String>,
    },
    SendFile {
        chat: String,
        path: PathBuf,
        caption: String,
        /// Send a picture as a sticker.
        sticker: bool,
    },
    Call(String),
    Answer,
    /// Also declines a call that is still ringing.
    HangUp,
    Mute(bool),
    Retry {
        chat: String,
        id: String,
    },
    Edit {
        chat: String,
        id: String,
        text: String,
    },
    Delete {
        chat: String,
        id: String,
    },
    React {
        chat: String,
        id: String,
        emoji: String,
    },
    Download {
        chat: String,
        id: String,
    },
    /// The flag says whether the other side may know.
    MarkRead(String, bool),
    Record,
    /// Stop recording; send it to this chat, or throw it away.
    Recorded(Option<String>),
    Play {
        chat: String,
        id: String,
        path: PathBuf,
        from: f32,
        speed: f32,
        /// Let the sender know that it was played.
        tell: bool,
    },
    StopPlaying,
    Forward {
        chat: String,
        id: String,
        to: String,
    },
    Pin(String, bool),
    Archive(String, bool),
    /// Unix time until which it stays silent; 0 ends it, `i64::MAX` never ends.
    Silence(String, i64),
    MarkUnread(String),
    /// Find out whether a phone number uses WhatsApp.
    Lookup(String),
    Schedule {
        chat: String,
        text: String,
        at: i64,
    },
    Unschedule(i64),
    SendScheduled(i64),
    /// The chat was opened: ask to be told when the other side is typing.
    Watch(String),
    Typing {
        chat: String,
        active: bool,
    },
    LoadOlder(String),
    Vote {
        chat: String,
        id: String,
        /// Everything now selected, by name; empty takes the vote back.
        options: Vec<String>,
    },
    CreatePoll {
        chat: String,
        question: String,
        options: Vec<String>,
        multiple: bool,
    },
    /// Ask the phone to send one old message again.
    Recover {
        chat: String,
        id: String,
    },
    /// Fetch these profile pictures if ours are missing or old.
    Avatars(Vec<String>),
    Active(bool),
    Logout,
    Quit,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A saved session exists, so no pairing is needed.
    Resuming,
    Qr(String),
    QrExpired,
    PairCode(String),
    PairFailed(String),
    Online {
        name: String,
    },
    Offline,
    LoggedOut(String),
    /// Something about this chat changed in the store.
    Changed(String),
    ChatsChanged,
    AvatarsChanged,
    /// The current call, or that there is none any more.
    Call(Option<calls::Info>),
    Presence {
        chat: String,
        online: bool,
        seen: Option<i64>,
    },
    Typing {
        chat: String,
        who: String,
        active: bool,
    },
    Notify(Notice),
    /// Length in seconds and current volume; `None` once it has stopped.
    Recording(Option<(f32, f32)>),
    Playing(Option<voice::Playing>),
    /// A voice message was played to its end.
    Played(String, String),
    /// Answer to `Lookup`.
    Found(crate::model::Chat),
    SyncProgress(u32),
    MediaFailed {
        chat: String,
        id: String,
    },
    Error(String),
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Create the data folder, readable only by its owner.
    pub fn create(root: PathBuf) -> Result<Self> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        for dir in [
            &root,
            &root.join("media"),
            &root.join("avatars"),
            &root.join("session"),
        ] {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { root })
    }

    pub fn messages(&self) -> PathBuf {
        self.root.join("messages.db")
    }
    pub fn media(&self) -> PathBuf {
        self.root.join("media")
    }
    pub fn avatars(&self) -> PathBuf {
        self.root.join("avatars")
    }
    fn session_dir(&self) -> PathBuf {
        self.root.join("session")
    }
    pub fn wallpaper(&self) -> PathBuf {
        self.root.join("wallpaper")
    }
    /// Folders and looks of chats.
    pub fn own(&self) -> PathBuf {
        self.root.join("folders-and-looks")
    }
    pub fn own_wallpaper(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    /// Lets a second start of the program show the window of the first.
    pub fn wake(&self) -> PathBuf {
        self.root.join("wake")
    }
    /// Remove pictures left over from earlier pasting.
    fn clear_pasted(&self) {
        let old = std::fs::read_dir(self.media()).into_iter().flatten();
        delete_files(old.flatten().filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            name.starts_with("pasted-")
                .then(|| f.path().to_string_lossy().into_owned())
        }));
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings")
    }
}

/// The write side of the store. Never hold the guard across an await.
#[derive(Clone)]
pub struct Shared(Arc<Mutex<Store>>);

impl Shared {
    pub fn new(store: Store) -> Self {
        Self(Arc::new(Mutex::new(store)))
    }

    pub fn with<T>(&self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        f(&self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Delete everything inside one of our own folders.
fn clear_dir(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn delete_files(files: impl IntoIterator<Item = String>) {
    for f in files {
        if let Err(e) = std::fs::remove_file(&f)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not delete a media file: {e}");
        }
    }
}

pub fn spawn(paths: Paths) -> Result<(UnboundedSender<Command>, UnboundedReceiver<Event>)> {
    let store = Store::open(&paths.messages())?;
    store.fail_pending()?;
    paths.clear_pasted();
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (ev_tx, ev_rx) = unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("backend".into())
        .spawn(move || {
            let tx = ev_tx.clone();
            if let Err(e) = runtime.block_on(session::run(paths, Shared::new(store), cmd_rx, ev_tx))
            {
                log::error!("backend stopped: {e:#}");
                let _ = tx.send(Event::Error(format!("Connection stopped: {e:#}")));
            }
            let _ = tx.send(Event::Stopped);
            runtime.shutdown_timeout(std::time::Duration::from_secs(1));
        })?;
    Ok((cmd_tx, ev_rx))
}

/// Media the interface may fetch on its own; the rest waits for a click.
pub fn auto_download(kind: Kind, size: Option<u64>) -> bool {
    let most = match kind {
        Kind::Image | Kind::Sticker | Kind::Gif => 8,
        Kind::Audio => 2,
        _ => return false,
    };
    size.unwrap_or(0) <= most * 1024 * 1024
}

//! Plain data types shared by the store, the backend and the interface.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Image,
    Video,
    Audio,
    Document,
    Sticker,
    /// Something this client cannot show; `text` says what it is.
    Notice,
    /// Encrypted content whose key has not arrived yet; replaced on retry.
    Waiting,
    /// `text` is the question.
    Poll,
    /// A silent MP4 that plays by itself.
    Gif,
}

impl Kind {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(v: i64) -> Self {
        match v {
            0 => Self::Text,
            1 => Self::Image,
            2 => Self::Video,
            3 => Self::Audio,
            4 => Self::Document,
            5 => Self::Sticker,
            7 => Self::Waiting,
            8 => Self::Poll,
            9 => Self::Gif,
            _ => Self::Notice,
        }
    }

    pub fn is_media(self) -> bool {
        matches!(
            self,
            Self::Image | Self::Video | Self::Audio | Self::Document | Self::Sticker | Self::Gif
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Photo",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Document => "Document",
            Self::Sticker => "Sticker",
            Self::Poll => "Poll",
            Self::Gif => "GIF",
            _ => "Message",
        }
    }
}

/// Delivery state of our own messages. Ordered, so it only ever moves up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Failed,
    Pending,
    Sent,
    Delivered,
    Read,
}

impl Status {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(v: i64) -> Self {
        match v {
            0 => Self::Failed,
            1 => Self::Pending,
            2 => Self::Sent,
            3 => Self::Delivered,
            _ => Self::Read,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub id: String,
    pub sender: String,
    pub text: String,
}

/// The displayable part of a message, independent of who sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    pub kind: Kind,
    pub text: String,
    pub file_name: Option<String>,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub thumb: Option<Vec<u8>>,
    pub quote: Option<Quote>,
    /// Only filled while saving; reading goes through `Row::poll`.
    pub poll: Option<PollDef>,
}

impl Content {
    pub fn new(kind: Kind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            file_name: None,
            mime: None,
            size: None,
            thumb: None,
            quote: None,
            poll: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Message {
    /// Canonical chat id (see `Store::canon`).
    pub chat: String,
    pub id: String,
    /// Canonical sender id; empty for our own messages.
    pub sender: String,
    /// Addresses exactly as the server used them, needed to act on the message.
    pub raw_chat: String,
    pub raw_sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub content: Content,
    pub status: Status,
    pub edited: bool,
    pub deleted: bool,
    pub media_path: Option<String>,
    /// Encoded protobuf, used to quote the message or download its media.
    pub raw: Vec<u8>,
    pub expires_at: Option<i64>,
}

/// A poll as its author defined it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollDef {
    pub options: Vec<PollOptionDef>,
    /// How many options one person may pick; 0 means any number.
    pub selectable: u32,
    /// Key material for reading and casting votes.
    pub secret: Vec<u8>,
    pub hide_names: bool,
    pub ends_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollOptionDef {
    pub name: String,
    /// Votes name options by this hash.
    pub hash: Vec<u8>,
}

/// A poll with its current result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Poll {
    pub def: PollDef,
    /// Per option: names of the voters, ours as "You".
    pub votes: Vec<Vec<String>>,
    /// Indexes of the options we picked.
    pub mine: Vec<usize>,
    pub voters: usize,
}

impl Poll {
    pub fn single(&self) -> bool {
        self.def.selectable == 1
    }

    pub fn open(&self, now: i64) -> bool {
        self.def.secret.len() == 32 && self.def.ends_at.is_none_or(|t| now < t)
    }

    /// Our selection after clicking option `i`, or `None` if over the limit.
    pub fn toggled(&self, i: usize) -> Option<Vec<String>> {
        let mut picks = self.mine.clone();
        if let Some(at) = picks.iter().position(|p| *p == i) {
            picks.remove(at);
        } else if self.single() {
            picks = vec![i];
        } else if self.def.selectable > 0 && picks.len() >= self.def.selectable as usize {
            return None;
        } else {
            picks.push(i);
        }
        picks
            .into_iter()
            .map(|p| self.def.options.get(p).map(|o| o.name.clone()))
            .collect()
    }
}

/// A message plus what the interface needs to draw it.
#[derive(Debug, Clone)]
pub struct Row {
    pub msg: Message,
    pub sender_name: String,
    pub quote_name: String,
    /// (emoji, count, includes ours)
    pub reactions: Vec<(String, usize, bool)>,
    pub poll: Option<Poll>,
}

#[derive(Debug, Clone, Default)]
pub struct Chat {
    pub jid: String,
    pub name: String,
    pub last_ts: i64,
    pub last_text: String,
    pub unread: u32,
    pub pinned: bool,
    pub archived: bool,
    pub muted: bool,
}

impl Chat {
    pub fn is_group(&self) -> bool {
        is_group(&self.jid)
    }
}

/// A message waiting for its time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Later {
    pub id: i64,
    pub chat: String,
    pub text: String,
    pub at: i64,
}

impl Later {
    /// "Good morning" should not arrive in the evening.
    pub fn missed(&self, now: i64) -> bool {
        now - self.at > 30 * 60
    }
}

pub fn is_group(jid: &str) -> bool {
    jid.ends_with("@g.us")
}

/// Drop the device part: `123:4@lid` becomes `123@lid`.
pub fn bare(jid: &str) -> String {
    match jid.split_once('@') {
        Some((user, server)) => {
            let user = user.split([':', '.']).next().unwrap_or(user);
            format!("{user}@{server}")
        }
        None => jid.to_owned(),
    }
}

/// Name to show when we know nothing better than the address.
pub fn fallback_name(jid: &str) -> String {
    let user = jid.split('@').next().unwrap_or(jid);
    if jid.ends_with("@s.whatsapp.net") {
        format!("+{user}")
    } else if is_group(jid) {
        "Group".into()
    } else {
        "Unknown contact".into()
    }
}

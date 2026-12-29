//! Drawing. Reads `App`, never changes it.

use super::custom::{Do, Folder};
use super::icons::{Icon, icon};
use super::prefs::Wallpaper;
use super::theme::{self, Extra, extra};
use super::{App, COMPOSER, Draft, Filter, Link, MESSAGES, Msg, PICKER, SEARCH, Set, Tray, format};
use crate::backend::calls::{Info, Stage};
use crate::model::*;
use crate::store::preview;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row as RowW, Space, button, column, container, hover, image, mouse_area, opaque,
    qr_code, rich_text, row, rule, scrollable, span, stack, text, text_editor, text_input, toggler,
    tooltip,
};
use iced::{Color, Element, Fill, FillPortion, Font, Length, Theme, font, keyboard, padding};

pub(super) type El<'a> = Element<'a, Msg>;

pub(super) const BOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..super::FONT
};
/// Named, because the automatic choice is often a black-and-white font.
const EMOJI: Font = Font::with_name("Noto Color Emoji");
/// Geist has no italics.
const ITALIC: Font = Font {
    style: font::Style::Italic,
    ..Font::with_name("Noto Sans")
};
/// Newer emoji than this are missing in the emoji font of older systems.
const EMOJI_VERSION: emojis::EmojiVersion = emojis::EmojiVersion::new(15, 1);
/// Bars drawn for a voice message.
const BARS: usize = 44;
const QUICK: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];
/// Messages stay in a readable column however wide the window is.
const COLUMN: f32 = 840.0;
/// Messages closer together than this share one time.
const GROUP_GAP: i64 = 5 * 60;

fn tone(pick: fn(Extra) -> Color) -> impl Fn(&Theme) -> text::Style {
    move |t| text::Style {
        color: Some(pick(extra(t))),
    }
}

fn soft(mine: bool) -> impl Fn(&Theme) -> text::Style {
    move |t| text::Style {
        color: Some(theme::soft(t, mine)),
    }
}

pub(super) fn small<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(13).style(tone(|e| e.muted))
}

/// A single line that is cut off, not wrapped, when space runs out.
pub(super) fn line<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).wrapping(text::Wrapping::None)
}

pub(super) fn flat<'a>(label: impl Into<El<'a>>) -> button::Button<'a, Msg> {
    button(label).padding([7, 12]).style(theme::ghost)
}

pub(super) fn solid<'a>(label: impl Into<El<'a>>) -> button::Button<'a, Msg> {
    button(label).padding([10, 20]).style(theme::solid)
}

/// Icons on a coloured button take the colour of its label.
fn strong_on(style: fn(&Theme, button::Status) -> button::Style) -> impl Fn(&Theme) -> Color {
    move |t| style(t, button::Status::Active).text_color
}

pub(super) fn strong(t: &Theme) -> Color {
    t.palette().text
}

pub(super) fn faint(t: &Theme) -> Color {
    extra(t).muted
}

/// Round icon button with a name shown on hover.
pub(super) fn tool<'a>(i: Icon, name: &'a str, msg: Msg) -> El<'a> {
    tooltip(
        button(icon(i, 21.0, strong))
            .padding(9)
            .style(theme::ghost)
            .on_press(msg),
        container(text(name).size(12))
            .padding([5, 9])
            .style(theme::card),
        tooltip::Position::Bottom,
    )
    .into()
}

impl App {
    pub fn view(&self) -> El<'_> {
        let body: El = match self.link {
            Link::Pairing => self.pairing(),
            Link::Starting => centered(text("Starting…").size(18)),
            _ if self.settings => self.settings_page(),
            _ => self.main(),
        };
        let mut page = Column::new();
        if let Some(e) = &self.error {
            page = page.push(
                container(
                    row![
                        icon(Icon::Alert, 18.0, |t| t.palette().danger),
                        text(e).size(14).width(Fill),
                        flat(text("Dismiss").size(13)).on_press(Msg::DismissError)
                    ]
                    .align_y(Vertical::Center)
                    .spacing(12),
                )
                .padding([6, 16])
                .style(theme::fill(|e| e.selected)),
            );
        }
        if let Some(c) = &self.call {
            page = page.push(self.call_bar(c));
        }
        let mut layers = stack![page.push(body)];
        if let Some(id) = &self.viewing {
            layers = layers.push(opaque(self.viewer(id)));
        }
        if self.picker.is_some() {
            layers = layers.push(opaque(self.switcher()));
        }
        layers.into()
    }

    /// One picture over the whole window; the wheel zooms, dragging moves.
    fn viewer<'a>(&'a self, id: &'a str) -> El<'a> {
        let Some(r) = self.row(id) else {
            return Space::new().into();
        };
        let white = |_: &Theme| Color::WHITE;
        let act = |i, name, msg| {
            tooltip(
                button(icon(i, 22.0, white))
                    .padding(11)
                    .style(theme::ghost)
                    .on_press(msg),
                container(text(name).size(12))
                    .padding([5, 9])
                    .style(theme::card),
                tooltip::Position::Bottom,
            )
        };
        let m = &r.msg;
        let who = column![
            line(&r.sender_name).size(16).font(BOLD).color(Color::WHITE),
            line(format!(
                "{}, {}",
                format::day(format::date(m.ts), format::date(crate::store::now())),
                format::time(m.ts)
            ))
            .size(13)
            .color(Color {
                a: 0.7,
                ..Color::WHITE
            })
        ]
        .spacing(3)
        .width(Fill);
        let head = row![
            who,
            act(Icon::Forward, "Forward", Msg::Forward(id.into())),
            act(Icon::Download, "Save", Msg::SaveFile(id.into())),
            act(
                Icon::External,
                "Open in another program",
                Msg::OpenFile(id.into())
            ),
            act(Icon::Close, "Close", Msg::ViewPicture(None)),
        ]
        .spacing(4)
        .align_y(Vertical::Center);
        let picture: El = match self.pictures.get(&(m.chat.clone(), m.id.clone())) {
            Some((_, h)) => image::viewer(h.clone())
                .width(Fill)
                .height(Fill)
                .min_scale(1.0)
                .max_scale(8.0)
                .into(),
            None => Space::new().width(Fill).height(Fill).into(),
        };
        let turn = |i, by| {
            button(icon(i, 24.0, white))
                .padding(12)
                .style(theme::ghost)
                .on_press(Msg::ViewNext(by))
        };
        let middle = row![turn(Icon::Back, -1), picture, turn(Icon::Next, 1)]
            .spacing(8)
            .align_y(Vertical::Center)
            .height(Fill);
        let mut all = column![head, middle].spacing(10);
        if !m.content.text.is_empty() {
            all = all.push(container(emoji_line(&m.content.text, 15.0, white)).center_x(Fill));
        }
        container(all)
            .padding(16)
            .width(Fill)
            .height(Fill)
            .style(theme::shade(0.94))
            .into()
    }

    /// Jump to a chat by name, or choose where to forward something.
    fn switcher(&self) -> El<'_> {
        let Some(p) = &self.picker else {
            return Space::new().into();
        };
        let hint = if p.forward.is_some() {
            "Forward to…"
        } else {
            "Go to a chat…"
        };
        let mut list = Column::new().spacing(2);
        let picks = self.picks();
        for (i, c) in picks.iter().enumerate() {
            list = list.push(
                button(
                    row![self.avatar(&c.jid, &c.name, 34.0), line(&c.name).size(15)]
                        .spacing(12)
                        .align_y(Vertical::Center),
                )
                .padding([7, 10])
                .width(Fill)
                .style(theme::row(i == p.at))
                .on_press(Msg::PickerChoose(Some(i))),
            );
        }
        if picks.is_empty() {
            list = list.push(container(small("Nothing found.")).padding(12));
        }
        let panel = container(
            column![
                text_input(hint, &p.query)
                    .id(PICKER)
                    .on_input(Msg::PickerText)
                    .on_submit(Msg::PickerChoose(None))
                    .size(17)
                    .padding([13, 16])
                    .style(theme::boxed_input),
                list
            ]
            .spacing(10),
        )
        .padding(12)
        .width(460)
        .style(theme::card);
        mouse_area(
            container(opaque(panel))
                .center_x(Fill)
                .height(Fill)
                .padding(padding::top(90))
                .style(theme::shade(0.55)),
        )
        .on_press(Msg::ClosePicker)
        .into()
    }

    fn call_bar<'a>(&self, c: &'a Info) -> El<'a> {
        let state = match c.stage {
            Stage::Ringing => "Incoming voice call".to_owned(),
            Stage::Dialing => "Calling…".to_owned(),
            Stage::Connecting => "Connecting…".to_owned(),
            Stage::Active(t) => {
                let s = (crate::store::now() - t).max(0);
                format!("{}:{:02}", s / 60, s % 60)
            }
        };
        let action = |i, label, style: fn(&Theme, button::Status) -> button::Style, msg| {
            button(
                row![icon(i, 18.0, strong_on(style)), text(label).size(14)]
                    .spacing(8)
                    .align_y(Vertical::Center),
            )
            .padding([9, 16])
            .style(style)
            .on_press(msg)
        };
        let mut bar = row![
            self.avatar(&c.chat, &c.name, 40.0),
            column![line(&c.name).size(16).font(BOLD), small(state)]
                .spacing(3)
                .width(Fill)
        ]
        .spacing(13)
        .align_y(Vertical::Center);
        match c.stage {
            Stage::Ringing => {
                bar = bar
                    .push(action(Icon::HangUp, "Decline", theme::danger, Msg::HangUp))
                    .push(action(Icon::Phone, "Answer", theme::accept, Msg::Answer));
            }
            stage => {
                if matches!(stage, Stage::Active(_)) {
                    let (i, label) = if c.muted {
                        (Icon::MicOff, "Unmute")
                    } else {
                        (Icon::Mic, "Mute")
                    };
                    bar = bar.push(action(i, label, theme::ghost, Msg::Mute(!c.muted)));
                }
                bar = bar.push(action(Icon::HangUp, "Hang up", theme::danger, Msg::HangUp));
            }
        }
        container(bar)
            .padding([10, 20])
            .style(theme::fill(|e| e.selected))
            .into()
    }

    // ---- linking --------------------------------------------------------

    fn pairing(&self) -> El<'_> {
        let code: El = match (&self.qr, self.qr_expired) {
            (Some(d), _) => container(qr_code(d).total_size(264).style(|_| qr_code::Style {
                // Phones read dark on light, whatever the theme.
                cell: Color::BLACK,
                background: Color::WHITE,
            }))
            .padding(12)
            .style(|_| container::background(Color::WHITE))
            .into(),
            (None, true) => column![
                text("The code has expired."),
                solid("Show a new code").on_press(Msg::NewCode)
            ]
            .spacing(12)
            .align_x(Horizontal::Center)
            .into(),
            _ => text("Loading the code…").into(),
        };
        let steps = column![
            text("Link your phone").size(26).font(BOLD),
            text("1. Open WhatsApp on your phone."),
            text("2. Go to Settings, then Linked devices."),
            text("3. Tap Link a device and scan this code."),
        ]
        .spacing(10);
        let by_phone: El = match &self.pair_code {
            Some(c) => {
                let shown = if c.len() == 8 && c.is_ascii() {
                    format!("{}-{}", &c[..4], &c[4..])
                } else {
                    c.clone()
                };
                column![
                    text("On your phone, choose “Link with phone number” and type:"),
                    text(shown).size(30).font(Font::MONOSPACE),
                ]
                .spacing(8)
                .into()
            }
            None => column![
                text("Or link with your phone number"),
                row![
                    text_input("+44 7700 900123", &self.phone)
                        .on_input(Msg::Phone)
                        .on_submit(Msg::PairWithPhone)
                        .style(theme::boxed_input)
                        .padding(11)
                        .width(210),
                    solid(if self.pair_busy {
                        "Asking…"
                    } else {
                        "Get a code"
                    })
                    .on_press_maybe((!self.pair_busy).then_some(Msg::PairWithPhone)),
                ]
                .spacing(8)
                .align_y(Vertical::Center)
            ]
            .spacing(8)
            .into(),
        };
        let note =
            small("This is an unofficial client. WhatsApp may restrict accounts that use one.");
        centered(
            row![
                container(code).center_x(288).center_y(288),
                column![steps, by_phone, note].spacing(26).width(390)
            ]
            .spacing(48)
            .align_y(Vertical::Center),
        )
    }

    // ---- main window ----------------------------------------------------

    fn main(&self) -> El<'_> {
        let right: El = match (self.chat(), &self.poll) {
            (Some(_), Some(draft)) => poll_editor(draft),
            (Some(c), None) => {
                iced::widget::themer(Some(self.chat_theme()), self.conversation(c)).into()
            }
            (None, _) => centered(
                column![
                    icon(Icon::Chat, 44.0, faint),
                    text("Choose a chat to start").style(tone(|e| e.muted))
                ]
                .spacing(14)
                .align_x(Horizontal::Center),
            ),
        };
        let page = row![
            container(self.sidebar())
                .width(u32::from(self.prefs.sidebar))
                .height(Fill)
                .style(theme::panel),
            rule::vertical(1).style(hairline),
            right
        ];
        // Behind the whole window: not every renderer cuts pictures to size,
        // and there it can cover nothing.
        match self.backdrop() {
            (Wallpaper::Picture, Some(h)) => stack![
                cropped(image(h), Fill, Fill, 0),
                container(Space::new())
                    .width(Fill)
                    .height(Fill)
                    .style(theme::veil(self.prefs.dim)),
                page
            ]
            .into(),
            _ => page.into(),
        }
    }

    fn sidebar(&self) -> El<'_> {
        let mut title = column![text("Chats").size(22).font(BOLD)].spacing(2);
        match (&self.link, self.sync) {
            (Link::Online, Some(p)) => {
                title = title.push(small(format!("Syncing messages, {p}%")));
            }
            (Link::Online, None) => {}
            _ => title = title.push(small("Connecting…")),
        }
        let head = row![
            container(title).width(Fill),
            tool(Icon::Settings, "Settings", Msg::Settings(true))
        ]
        .align_y(Vertical::Center);
        let search = container(
            row![
                icon(Icon::Search, 18.0, faint),
                text_input("Search", &self.search)
                    .id(SEARCH)
                    .on_input(Msg::Search)
                    .size(15)
                    .padding([10, 0])
                    .style(theme::bare_input)
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        )
        .padding([0, 16])
        .style(theme::field);

        let query = self.search.trim().to_lowercase();
        let mut chips = RowW::new().spacing(6);
        for (f, name) in [
            (Filter::All, "All"),
            (Filter::Unread, "Unread"),
            (Filter::Groups, "Groups"),
            (Filter::Archived, "Archived"),
        ] {
            chips = chips.push(
                button(text(name).size(13))
                    .padding([5, 12])
                    .style(theme::chip(self.filter == f))
                    .on_press(Msg::Filter(f)),
            );
        }

        let mut list = Column::new().spacing(2).padding([0, 8]);
        let today = format::date(crate::store::now());
        let mut any = false;
        for c in &self.chats {
            let show = if query.is_empty() {
                self.in_filter(c)
            } else {
                c.name.to_lowercase().contains(&query) || c.jid.starts_with(&query)
            };
            if show {
                any = true;
                list = list.push(self.chat_row(c, today));
            }
        }
        if !self.people.is_empty() {
            list = list.push(container(small("Start a chat")).padding([8, 10]));
            for c in &self.people {
                any = true;
                list = list.push(
                    button(
                        row![self.avatar(&c.jid, &c.name, 38.0), line(&c.name).size(15)]
                            .spacing(12)
                            .align_y(Vertical::Center),
                    )
                    .padding([7, 10])
                    .width(Fill)
                    .style(theme::row(false))
                    .on_press(Msg::OpenNew(c.clone())),
                );
            }
        }
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let number = query
            .chars()
            .all(|c| c.is_ascii_digit() || "+ -()/".contains(c));
        if number && digits.len() >= 8 && self.link == Link::Online {
            any = true;
            // "0049…" and "+49…" mean the same.
            let full = digits.trim_start_matches("00").to_owned();
            list = list.push(
                button(
                    row![
                        icon(Icon::Chat, 20.0, strong),
                        text(format!("Write to +{full}")).size(15)
                    ]
                    .spacing(12)
                    .align_y(Vertical::Center),
                )
                .padding([12, 14])
                .width(Fill)
                .style(theme::row(false))
                .on_press(Msg::Lookup(full)),
            );
        }
        if !self.hits.is_empty() {
            list = list.push(container(small("Messages")).padding([8, 10]));
            for m in &self.hits {
                any = true;
                let name = self
                    .chats
                    .iter()
                    .find(|c| c.jid == m.chat)
                    .map_or_else(|| fallback_name(&m.chat), |c| c.name.clone());
                let c = &m.content;
                let found = preview(c.kind, &c.text, c.file_name.as_deref(), false);
                list = list.push(
                    button(
                        column![
                            row![
                                container(line(name).size(15).font(BOLD))
                                    .width(Fill)
                                    .clip(true),
                                small(format::short(m.ts, today)).size(12)
                            ]
                            .spacing(8),
                            container(emoji_line(&found, 14.0, faint)).clip(true)
                        ]
                        .spacing(3),
                    )
                    .padding([8, 10])
                    .width(Fill)
                    .style(theme::row(false))
                    .on_press(Msg::OpenAt(m.chat.clone(), m.id.clone())),
                );
            }
        }
        if !any {
            let why = match (query.is_empty(), self.filter) {
                (false, _) => "Nothing found.",
                (_, Filter::Unread) => "You have read everything.",
                (_, Filter::Archived) => "No archived chats.",
                (_, Filter::Groups) => "No groups.",
                (_, Filter::Folder(_)) => {
                    "Right-click a chat under All to put it into this folder."
                }
                _ => "Your chats appear here as your phone sends them.",
            };
            list = list.push(container(small(why)).padding(12));
        }
        let mut top = column![container(head).padding(padding::left(8)), search].spacing(12);
        if query.is_empty() {
            top = top.push(self.folder_chips(chips));
        }
        column![
            container(top).padding(padding::all(12).bottom(2)),
            thin(list).height(Fill).width(Fill)
        ]
        .spacing(8)
        .into()
    }

    fn chat_row<'a>(&'a self, c: &'a Chat, today: chrono::NaiveDate) -> El<'a> {
        let last: El = match self.typing.get(&c.jid) {
            Some((who, _)) => line(if c.is_group() {
                format!("{who} is typing…")
            } else {
                "typing…".into()
            })
            .size(14)
            .style(text::primary)
            .into(),
            None => emoji_line(&format::plain(&c.last_text), 14.0, faint),
        };
        let mut below = row![container(last).width(Fill).clip(true)]
            .spacing(6)
            .align_y(Vertical::Center);
        for (on, i) in [(c.muted, Icon::Muted), (c.pinned, Icon::Pin)] {
            if on {
                below = below.push(icon(i, 15.0, faint));
            }
        }
        if c.unread > 0 {
            below = below.push(
                container(text(c.unread).size(12).font(BOLD))
                    .padding([1, 7])
                    .style(theme::badge),
            );
        }
        let compact = self.prefs.compact;
        let (side, pad) = if compact { (34.0, 5) } else { (46.0, 9) };
        let main = button(
            row![
                self.avatar(&c.jid, &c.name, side),
                column![
                    row![
                        container(line(&c.name).font(BOLD).size(15))
                            .width(Fill)
                            .clip(true),
                        small(format::short(c.last_ts, today)).size(12)
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                    below
                ]
                .spacing(if compact { 1 } else { 4 })
            ]
            .spacing(12)
            .align_y(Vertical::Center),
        )
        .padding([pad, 10])
        .width(Fill)
        .style(theme::row(self.open.as_deref() == Some(&c.jid)))
        .on_press(Msg::Open(c.jid.clone()));
        let open = self.chat_menu.as_deref() == Some(&c.jid);
        let main = mouse_area(main).on_right_press(Msg::ChatMenu((!open).then(|| c.jid.clone())));
        if open {
            column![main, chat_menu(c, &self.own.folders)]
                .spacing(2)
                .into()
        } else {
            main.into()
        }
    }

    /// The profile picture, or initials when there is none.
    fn avatar<'a>(&self, jid: &str, name: &str, side: f32) -> El<'a> {
        match self.avatars.get(jid) {
            Some((_, h)) => image(h).width(side).height(side).into(),
            None => container(text(format::initials(name)).size(side * 0.36).font(BOLD))
                .center_x(side)
                .center_y(side)
                .style(theme::avatar(jid))
                .into(),
        }
    }

    // ---- conversation ---------------------------------------------------

    fn conversation<'a>(&'a self, c: &'a Chat) -> El<'a> {
        let now = crate::store::now();
        let today = format::date(now);
        let status: El = match (self.typing.get(&c.jid), self.presence.get(&c.jid)) {
            (Some((who, _)), _) if c.is_group() => small(format!("{who} is typing…"))
                .style(text::primary)
                .into(),
            (Some(_), _) => small("typing…").style(text::primary).into(),
            (_, Some((true, _))) => row![
                container(Space::new()).width(8).height(8).style(theme::dot),
                small("Online")
            ]
            .spacing(7)
            .align_y(Vertical::Center)
            .into(),
            (_, Some((_, Some(t)))) => small(format!(
                "Last seen {} at {}",
                format::day(format::date(*t), today),
                format::time(*t)
            ))
            .into(),
            _ if c.is_group() => small("Group").into(),
            _ => small(
                c.jid
                    .strip_suffix("@s.whatsapp.net")
                    .map(|n| format!("+{n}"))
                    .unwrap_or_default(),
            )
            .into(),
        };
        let head = row![
            self.avatar(&c.jid, &c.name, 40.0),
            container(column![line(&c.name).size(17).font(BOLD), status].spacing(3))
                .width(Fill)
                .clip(true)
        ]
        .push(
            (!c.is_group() && self.call.is_none() && self.link == Link::Online)
                .then(|| tool(Icon::Phone, "Voice call", Msg::Call(c.jid.clone()))),
        )
        .push({
            let open = self.chat_menu.as_deref() == Some(&c.jid);
            tool(
                Icon::More,
                "Chat options",
                Msg::ChatMenu((!open).then(|| c.jid.clone())),
            )
        })
        .spacing(13)
        .align_y(Vertical::Center);

        let gap = if self.prefs.compact { 2 } else { 5 };
        let mut list = Column::new().spacing(gap).width(Fill);
        list = list.push(
            container(flat(small("Load earlier messages")).on_press(Msg::Older)).center_x(Fill),
        );
        for (i, r) in self.rows.iter().enumerate() {
            let d = format::date(r.msg.ts);
            let above = i.checked_sub(1).map(|i| &self.rows[i]);
            if above.is_none_or(|p| format::date(p.msg.ts) != d) {
                list = list.push(
                    container(small(format::day(d, today)).font(BOLD))
                        .center_x(Fill)
                        .padding([16, 0]),
                );
            }
            if self.new_from.as_deref() == Some(&r.msg.id) {
                list = list.push(
                    row![
                        rule::horizontal(1).style(hairline),
                        text("New messages")
                            .size(13)
                            .font(BOLD)
                            .style(text::primary),
                        rule::horizontal(1).style(hairline)
                    ]
                    .spacing(12)
                    .padding([10, 0])
                    .align_y(Vertical::Center),
                );
            }
            let first = above.is_none_or(|p| !grouped(p, r));
            let last = self.rows.get(i + 1).is_none_or(|n| !grouped(r, n));
            list = list.push(self.message(r, c.is_group(), first, last));
        }
        let messages = container(list.max_width(COLUMN))
            .center_x(Fill)
            .padding([12, 24]);
        let scroll = thin(messages)
            .id(MESSAGES)
            .anchor_bottom()
            .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y, v.relative_offset().y))
            .height(Fill)
            .width(Fill);
        let mut reading = stack![scroll];
        if self.far {
            reading = reading.push(
                container(
                    button(icon(Icon::Down, 22.0, strong))
                        .padding(10)
                        .style(theme::floating)
                        .on_press(Msg::Newest),
                )
                .align_x(Horizontal::Right)
                .align_y(Vertical::Bottom)
                .padding(16)
                .width(Fill)
                .height(Fill),
            );
        }
        let look = self
            .look_text
            .as_ref()
            .map(|t| container(self.look_panel(t)).padding(padding::all(12).top(0)));
        let page = column![
            container(head).padding([12, 20]).width(Fill),
            Column::new().push(look),
            reading,
            container(container(self.composer_bar()).max_width(COLUMN))
                .center_x(Fill)
                .padding(padding::all(24).top(8).bottom(18))
        ];
        let w = self.backdrop().0;
        let page = container(page)
            .width(Fill)
            .height(Fill)
            .style(theme::backdrop(w == Wallpaper::Gradient));
        page.into()
    }

    fn message<'a>(&'a self, r: &'a Row, group: bool, first: bool, last: bool) -> El<'a> {
        let m = &r.msg;
        let mine = m.from_me;
        let highlight = self.highlight.as_deref() == Some(&m.id);
        let menu_open = self.menu.as_deref() == Some(&m.id);
        let side = if mine {
            Horizontal::Right
        } else {
            Horizontal::Left
        };

        let mut parts = Column::new().spacing(5).align_x(side);
        if group && first && !mine {
            let jid = m.sender.clone();
            parts =
                parts.push(
                    container(text(&r.sender_name).size(13).font(BOLD).style(move |t| {
                        text::Style {
                            color: Some(theme::name(t, &jid)),
                        }
                    }))
                    .padding(padding::left(5).top(4)),
                );
        }
        // Photos stand on their own; their caption is a bubble below.
        let framed = m.deleted || !self.has_picture(m);
        if !framed {
            parts = parts.push(self.picture(m));
        }
        let large = m.content.kind == Kind::Text
            && !m.deleted
            && m.content.quote.is_none()
            && format::only_emoji(&m.content.text);
        if large {
            parts = parts.push(text(m.content.text.trim()).size(52).font(EMOJI));
        } else if framed || !m.content.text.is_empty() || m.content.quote.is_some() {
            parts = parts.push(
                container(self.bubble_body(r, framed))
                    .padding(if self.prefs.compact {
                        [7, 14]
                    } else {
                        [11, 18]
                    })
                    .max_width(560)
                    .style(theme::bubble(mine, last, highlight, self.prefs.corner)),
            );
        }

        let content: El = if m.deleted {
            parts.into()
        } else {
            // The button sits beside the bubble and appears while pointing at it.
            let gap = || Space::new().width(38);
            let more = container(
                button(icon(Icon::More, 18.0, faint))
                    .padding(7)
                    .style(theme::ghost)
                    .on_press(Msg::Menu((!menu_open).then(|| m.id.clone()))),
            )
            .align_x(if mine {
                Horizontal::Left
            } else {
                Horizontal::Right
            })
            .align_y(Vertical::Center)
            .width(Fill)
            .height(Fill);
            let base = if mine {
                row![gap(), parts]
            } else {
                row![parts, gap()]
            };
            mouse_area(hover(base, more))
                .on_right_press(Msg::Menu((!menu_open).then(|| m.id.clone())))
                .into()
        };

        let mut whole = Column::new().spacing(4).align_x(side).push(content);
        if !r.reactions.is_empty() {
            let mut all = RowW::new().spacing(4);
            for (emoji, n, ours) in &r.reactions {
                let label = if *n > 1 {
                    format!("{emoji} {n}")
                } else {
                    emoji.clone()
                };
                all = all.push(
                    button(emoji_line(&label, 14.0, strong))
                        .padding([3, 10])
                        .style(theme::row(*ours))
                        .on_press(Msg::React(m.id.clone(), emoji.clone())),
                );
            }
            whole = whole.push(container(all).padding(2).style(theme::card));
        }
        if menu_open {
            whole = whole.push(self.menu_bar(r));
        }
        let failed = mine && m.status == Status::Failed && !m.deleted;
        if failed {
            whole = whole.push(
                row![
                    icon(Icon::Alert, 15.0, |t| t.palette().danger),
                    text("Not sent").size(13).style(text::danger),
                    flat(text("Try again").size(13)).on_press(Msg::Retry(m.id.clone())),
                    flat(text("Remove").size(13)).on_press(Msg::Delete(m.id.clone()))
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            );
        } else if last || m.edited {
            let mut foot = RowW::new().spacing(5).align_y(Vertical::Center);
            if m.edited && !m.deleted {
                foot = foot.push(small("Edited"));
            }
            foot = foot.push(small(format::time(m.ts)));
            if mine && !m.deleted {
                foot = foot.push(ticks(m.status));
            }
            whole = whole.push(container(foot).padding([1, 5]));
        }

        let body: El = if group && !mine {
            let face: El = if first {
                self.avatar(&m.sender, &r.sender_name, 32.0)
            } else {
                Space::new().width(32).into()
            };
            row![
                // Level with the bubble, below the name.
                container(face).padding(padding::top(if first { 31 } else { 0 })),
                whole
            ]
            .spacing(9)
            .into()
        } else {
            whole.into()
        };
        container(body)
            .width(Fill)
            .align_x(side)
            .padding(padding::top(if first { 12 } else { 0 }))
            .into()
    }

    fn bubble_body<'a>(&'a self, r: &'a Row, framed: bool) -> El<'a> {
        let m = &r.msg;
        let mine = m.from_me;
        if m.deleted {
            return row![
                icon(Icon::Blocked, 17.0, move |t| theme::soft(t, mine)),
                text("This message was deleted").size(15).style(soft(mine))
            ]
            .spacing(8)
            .align_y(Vertical::Center)
            .into();
        }
        let mut body = Column::new().spacing(8);
        if let Some(q) = &m.content.quote {
            body = body.push(
                button(
                    container(
                        column![
                            text(&r.quote_name).size(13).font(BOLD),
                            emoji_line(&q.text, 14.0, move |t| theme::soft(t, mine))
                        ]
                        .spacing(3),
                    )
                    .padding([8, 12])
                    .style(move |t| container::Style {
                        text_color: Some(theme::ink(t, mine)),
                        ..theme::inset(mine)(t)
                    }),
                )
                .padding(0)
                .style(theme::plain)
                .on_press(Msg::OpenAt(m.chat.clone(), q.id.clone())),
            );
        }
        match m.content.kind {
            Kind::Poll => return body.push(poll_card(r)).into(),
            Kind::Notice if m.content.text.starts_with("Poll.") => {
                let busy = self.recovering.contains(&m.id);
                return body
                    .push(
                        row![
                            icon(Icon::Poll, 19.0, move |t| theme::ink(t, mine)),
                            text("Poll").font(BOLD),
                            button(
                                text(if busy {
                                    "Asking your phone…"
                                } else {
                                    "Load poll"
                                })
                                .size(14)
                            )
                            .padding([6, 14])
                            .style(theme::chip(false))
                            .on_press_maybe((!busy).then(|| Msg::Recover(m.id.clone())))
                        ]
                        .spacing(10)
                        .align_y(Vertical::Center),
                    )
                    .into();
            }
            Kind::Waiting => {
                return body
                    .push(
                        text("Waiting for this message. It appears once your phone is online.")
                            .size(15)
                            .style(soft(mine)),
                    )
                    .into();
            }
            Kind::Audio if self.sound(m).is_some() => body = body.push(self.voice(m)),
            k if k.is_media() && framed => body = body.push(self.file(m)),
            _ => {}
        }
        if !m.content.text.is_empty() {
            body = body.push(linked(&m.content.text, mine, self.prefs.text));
        }
        body.into()
    }

    fn menu_bar<'a>(&self, r: &'a Row) -> El<'a> {
        let m = &r.msg;
        let id = || m.id.clone();
        let item = |i, label: &'static str, msg| {
            flat(
                row![icon(i, 16.0, strong), text(label).size(13)]
                    .spacing(6)
                    .align_y(Vertical::Center),
            )
            .on_press(msg)
        };
        let mut bar = RowW::new().align_y(Vertical::Center);
        let sent = m.status >= Status::Sent;
        if sent && m.content.kind != Kind::Waiting {
            for e in QUICK {
                bar = bar.push(
                    button(text(e).size(19).font(EMOJI))
                        .padding([5, 6])
                        .style(theme::ghost)
                        .on_press(Msg::React(id(), e.into())),
                );
            }
            bar = bar.push(
                button(icon(Icon::Plus, 18.0, strong))
                    .padding(8)
                    .style(theme::ghost)
                    .on_press(Msg::ReactMore(id())),
            );
            bar = bar.push(item(Icon::Reply, "Reply", Msg::Reply(id())));
            if !matches!(m.content.kind, Kind::Notice | Kind::Poll) {
                bar = bar.push(item(Icon::Forward, "Forward", Msg::Forward(id())));
            }
        }
        if !m.content.text.is_empty() {
            bar = bar.push(item(Icon::Copy, "Copy", Msg::Copy(id())));
        }
        if m.content.kind.is_media() && m.media_path.is_some() {
            bar = bar.push(item(Icon::Download, "Save", Msg::SaveFile(id())));
        }
        if self.can_edit(m) {
            bar = bar.push(item(Icon::Edit, "Edit", Msg::Edit(id())));
        }
        if m.from_me && sent {
            bar = bar.push(
                flat(
                    row![
                        icon(Icon::Trash, 16.0, |t| t.palette().danger),
                        text("Delete for everyone").size(13).style(text::danger)
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                )
                .on_press(Msg::Delete(id())),
            );
        }
        container(bar.wrap()).padding(5).style(theme::card).into()
    }

    // ---- attachments ----------------------------------------------------

    fn has_picture(&self, m: &Message) -> bool {
        let key = (m.chat.clone(), m.id.clone());
        self.pictures.contains_key(&key) || matches!(self.clips.get(&key), Some(Some(_)))
    }

    /// (what a click does, short description of the state)
    fn media_action(&self, m: &Message) -> (Option<Msg>, &'static str) {
        let key = (m.chat.clone(), m.id.clone());
        let id = m.id.clone();
        if m.media_path.is_some() {
            return match m.content.kind {
                Kind::Document => (Some(Msg::SaveFile(id)), "Save"),
                _ => (Some(Msg::OpenFile(id)), "Open"),
            };
        }
        if self.busy_media.contains(&key) {
            (None, "Downloading…")
        } else if self.failed_media.contains(&key) {
            (Some(Msg::Download(id)), "Not available. Try again")
        } else {
            (Some(Msg::Download(id)), "Download")
        }
    }

    fn sound(&self, m: &Message) -> Option<&super::Sound> {
        self.sounds.get(&(m.chat.clone(), m.id.clone()))
    }

    /// A voice message with its own play button. Clicking a bar jumps there.
    fn voice<'a>(&'a self, m: &'a Message) -> El<'a> {
        let mine = m.from_me;
        let Some(s) = self.sound(m) else {
            return Space::new().into();
        };
        let running = self
            .playing
            .as_ref()
            .filter(|p| p.id == m.id && p.chat == m.chat);
        let key = (m.chat.clone(), m.id.clone());
        let at = running
            .map(|p| p.at)
            .or_else(|| self.paused.get(&key).copied());
        let share = at.map_or(0.0, |at| at / s.seconds.max(0.1));
        let ready = m.media_path.is_some();
        let (i, press) = if running.is_some() {
            (Icon::Pause, Some(Msg::Play(m.id.clone(), None)))
        } else if ready {
            (Icon::Play, Some(Msg::Play(m.id.clone(), None)))
        } else if self.busy_media.contains(&key) {
            (Icon::Clock, None)
        } else {
            (Icon::Download, Some(Msg::Download(m.id.clone())))
        };
        let toggle = button(
            container(icon(i, 21.0, move |t| theme::ink(t, mine)))
                .center_x(42)
                .center_y(42)
                .style(theme::inset(mine)),
        )
        .padding(0)
        .style(theme::plain)
        .on_press_maybe(press);
        let mut bars = RowW::new().height(34).align_y(Vertical::Center);
        for b in 0..BARS {
            let level = s.bars.get(b * s.bars.len() / BARS).copied().unwrap_or(12);
            let start = b as f32 / BARS as f32;
            let bar = container(
                container(Space::new())
                    .width(3)
                    .height(4.0 + f32::from(level.min(100)) * 0.26)
                    .style(theme::beat(mine, at.is_some() && start < share)),
            )
            .width(5)
            .height(34)
            .align_y(Vertical::Center);
            bars = bars.push(if ready {
                El::from(mouse_area(bar).on_press(Msg::Play(m.id.clone(), Some(start))))
            } else {
                bar.into()
            });
        }
        let time = match at {
            Some(at) => format!("{} / {}", format::clock(at), format::clock(s.seconds)),
            None => format::clock(s.seconds),
        };
        let mut below = RowW::new()
            .push(text(time).size(13).style(soft(mine)))
            .spacing(8)
            .align_y(Vertical::Center);
        if !s.recorded {
            below = below.push(text("Audio").size(13).style(soft(mine)));
        }
        let speed = button(
            container(
                text(format!("{}×", self.speed))
                    .size(13)
                    .font(BOLD)
                    .style(move |t| text::Style {
                        color: Some(theme::ink(t, mine)),
                    }),
            )
            .center_x(42)
            .padding([5, 0])
            .style(theme::inset(mine)),
        )
        .padding(0)
        .style(theme::plain)
        .on_press(Msg::Speed);
        row![toggle, column![bars, below].spacing(3), speed]
            .spacing(13)
            .align_y(Vertical::Center)
            .into()
    }

    fn picture<'a>(&'a self, m: &'a Message) -> El<'a> {
        let key = (m.chat.clone(), m.id.clone());
        if let Some(Some(clip)) = self.clips.get(&key) {
            let sticker = m.content.kind == Kind::Sticker;
            let (side, round) = if sticker { (150.0, 0) } else { (300.0, 20) };
            let shown = container(
                image(clip.at(self.clock))
                    .content_fit(iced::ContentFit::Contain)
                    .border_radius(round),
            )
            .max_width(side)
            .max_height(side);
            return button(shown)
                .padding(0)
                .style(theme::plain)
                .on_press_maybe((!sticker).then(|| Msg::OpenFile(m.id.clone())))
                .into();
        }
        let Some((_, handle)) = self.pictures.get(&key) else {
            return Space::new().into();
        };
        let (action, hint) = self.media_action(m);
        let full = m.media_path.is_some() && !matches!(m.content.kind, Kind::Video | Kind::Gif);
        let shown: El = if full {
            let side = if m.content.kind == Kind::Sticker {
                150.0
            } else {
                352.0
            };
            container(
                image(handle)
                    .content_fit(iced::ContentFit::ScaleDown)
                    .border_radius(if m.content.kind == Kind::Sticker {
                        0
                    } else {
                        20
                    }),
            )
            .max_width(side)
            .max_height(side)
            .into()
        } else {
            // The embedded preview is tiny, so scale it to a useful size.
            let i = if matches!(m.content.kind, Kind::Video | Kind::Gif) && m.media_path.is_some() {
                Icon::Play
            } else {
                Icon::Download
            };
            stack![
                cropped(image(handle), 320, 220, 20),
                container(
                    container(
                        row![icon(i, 17.0, strong), text(hint).size(13)]
                            .spacing(7)
                            .align_y(Vertical::Center)
                    )
                    .padding([8, 14])
                    .style(theme::card)
                )
                .center_x(320)
                .center_y(220)
            ]
            .into()
        };
        button(shown)
            .padding(0)
            .style(theme::plain)
            .on_press_maybe(action)
            .into()
    }

    fn file<'a>(&self, m: &'a Message) -> El<'a> {
        let mine = m.from_me;
        let c = &m.content;
        let (action, hint) = self.media_action(m);
        let i = match c.kind {
            Kind::Image | Kind::Sticker => Icon::Photo,
            Kind::Video | Kind::Gif => Icon::Play,
            Kind::Audio => Icon::Audio,
            _ => Icon::Document,
        };
        let title = c.file_name.clone().unwrap_or_else(|| c.kind.label().into());
        let detail = match c.size {
            Some(n) => format!("{}  ·  {hint}", format::size(n)),
            None => hint.to_owned(),
        };
        button(
            row![
                container(icon(i, 21.0, move |t| theme::ink(t, mine)))
                    .center_x(42)
                    .center_y(42)
                    .style(theme::inset(mine)),
                column![
                    text(title).font(BOLD).size(15).style(move |t| text::Style {
                        color: Some(theme::ink(t, mine))
                    }),
                    text(detail).size(13).style(soft(mine))
                ]
                .spacing(3)
                .max_width(320)
            ]
            .spacing(12)
            .align_y(Vertical::Center),
        )
        .padding(0)
        .style(theme::plain)
        .on_press_maybe(action)
        .into()
    }

    // ---- writing --------------------------------------------------------

    fn composer_bar(&self) -> El<'_> {
        let mut all = Column::new().spacing(8);
        for l in &self.scheduled {
            all = all.push(scheduled(l));
        }
        if let Some((seconds, levels)) = &self.recording {
            return all.push(recorder(*seconds, levels)).into();
        }
        if self.add_menu {
            let item = |i, label, msg| {
                button(
                    row![icon(i, 19.0, strong), text(label).size(15)]
                        .spacing(12)
                        .align_y(Vertical::Center),
                )
                .padding([10, 14])
                .width(190)
                .style(theme::row(false))
                .on_press(msg)
            };
            all = all.push(
                container(column![
                    item(Icon::Attach, "Photo or file", Msg::Attach),
                    item(Icon::Sticker, "Sticker", Msg::Tray(Some(Tray::Stickers))),
                    item(Icon::Gif, "GIF", Msg::Tray(Some(Tray::Gifs))),
                    item(Icon::Poll, "Poll", Msg::PollOpen(true)),
                    item(Icon::Clock, "Send later", Msg::Later(true))
                ])
                .padding(6)
                .style(theme::card),
            );
        }
        if let Some(t) = self.tray {
            all = all.push(self.tray_panel(t));
        }
        if let Some(typed) = &self.later {
            all = all.push(later_panel(typed, !self.composer.text().trim().is_empty()));
        }
        if !self.files.is_empty() {
            all = all.push(attachments(&self.files));
        }
        let context = if self.editing.is_some() {
            Some((
                Icon::Edit,
                "Edit message",
                String::new(),
                Msg::CancelContext,
            ))
        } else {
            self.reply_to.as_ref().and_then(|id| self.row(id)).map(|r| {
                let c = &r.msg.content;
                let quoted = preview(c.kind, &c.text, c.file_name.as_deref(), r.msg.deleted);
                let who = format!("{}: {quoted}", r.sender_name);
                (Icon::Reply, "Reply to", who, Msg::CancelContext)
            })
        };
        if let Some((i, what, detail, cancel)) = context {
            all = all.push(
                container(
                    row![
                        icon(i, 17.0, |t| t.palette().primary),
                        text(what).size(14).font(BOLD),
                        container(emoji_line(&detail, 14.0, faint))
                            .width(Fill)
                            .clip(true),
                        button(icon(Icon::Close, 17.0, faint))
                            .padding(6)
                            .style(theme::ghost)
                            .on_press(cancel)
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                )
                .padding(padding::all(5).left(18).right(10))
                .style(theme::card),
            );
        }
        let hint = if !self.files.is_empty() {
            "Add a caption"
        } else {
            "Write a message"
        };
        let enter_sends = self.prefs.enter_sends;
        let input = text_editor(&self.composer)
            .id(COMPOSER)
            .placeholder(hint)
            .on_action(Msg::Compose)
            .size(u32::from(self.prefs.text))
            .padding([13, 6])
            .min_height(22)
            .max_height(170)
            .height(Length::Shrink)
            .style(theme::bare_editor)
            .key_binding(move |press| {
                use keyboard::key::{Key, Named};
                let focused = matches!(press.status, text_editor::Status::Focused { .. });
                match press.key.as_ref() {
                    Key::Named(Named::Enter) if focused => {
                        let send = if enter_sends {
                            !press.modifiers.shift()
                        } else {
                            press.modifiers.command()
                        };
                        Some(if send {
                            text_editor::Binding::Custom(Msg::Send)
                        } else {
                            text_editor::Binding::Enter
                        })
                    }
                    // Pictures can be pasted too.
                    Key::Character("v") if focused && press.modifiers.command() => {
                        Some(text_editor::Binding::Custom(Msg::Paste))
                    }
                    _ => text_editor::Binding::from_key_press(press),
                }
            });
        let ready = !self.files.is_empty() || !self.composer.text().trim().is_empty();
        let go = if self.editing.is_some() {
            Icon::Check
        } else {
            Icon::Send
        };
        let bar = container(
            row![
                button(icon(Icon::Plus, 22.0, strong))
                    .padding(13)
                    .style(theme::ghost)
                    .on_press(Msg::AddMenu(!self.add_menu)),
                input,
                button(icon(Icon::Smile, 22.0, strong))
                    .padding(13)
                    .style(theme::ghost)
                    .on_press(Msg::Tray(match self.tray {
                        None => Some(Tray::Emoji),
                        Some(_) => None,
                    })),
                if ready {
                    button(icon(go, 22.0, theme::on_accent))
                        .padding(13)
                        .style(theme::solid)
                        .on_press(Msg::Send)
                } else {
                    button(icon(Icon::Mic, 22.0, strong))
                        .padding(13)
                        .style(theme::ghost)
                        .on_press_maybe((self.link == Link::Online).then_some(Msg::Record))
                }
            ]
            .spacing(6)
            .align_y(Vertical::Bottom),
        )
        .padding(6)
        .style(theme::field);
        all.push(bar).into()
    }

    fn tray_panel(&self, tray: Tray) -> El<'_> {
        let mut head = RowW::new().spacing(6).align_y(Vertical::Center);
        let tabs: &[_] = if self.react_to.is_some() {
            head = head.push(text("Choose a reaction").size(15).font(BOLD));
            &[]
        } else {
            &[
                (Tray::Emoji, "Emoji"),
                (Tray::Stickers, "Stickers"),
                (Tray::Gifs, "GIFs"),
            ]
        };
        for &(t, name) in tabs {
            head = head.push(
                button(text(name).size(14))
                    .padding([6, 14])
                    .style(theme::chip(tray == t))
                    .on_press(Msg::Tray(Some(t))),
            );
        }
        head = head.push(Space::new().width(Fill));
        if tray != Tray::Emoji {
            let label = match tray {
                Tray::Stickers => "From a picture",
                _ => "From a file",
            };
            head = head.push(
                flat(
                    row![icon(Icon::Plus, 16.0, strong), text(label).size(14)]
                        .spacing(6)
                        .align_y(Vertical::Center),
                )
                .on_press(Msg::TrayFile),
            );
        }
        head = head.push(
            button(icon(Icon::Close, 17.0, faint))
                .padding(6)
                .style(theme::ghost)
                .on_press(Msg::Tray(None)),
        );
        if tray == Tray::Emoji {
            return container(column![head, self.emoji_panel()].spacing(10))
                .padding(12)
                .max_height(360)
                .style(theme::card)
                .into();
        }
        let body: El = if self.tray_items.is_empty() {
            container(small(match tray {
                Tray::Stickers => "Stickers you send or receive are collected here.",
                _ => "GIFs you send or receive are collected here.",
            }))
            .padding([24, 10])
            .into()
        } else {
            let items = self.tray_items.iter().map(|(path, shown)| {
                button(match tray {
                    Tray::Stickers => image(shown)
                        .width(84)
                        .height(84)
                        .content_fit(iced::ContentFit::Contain)
                        .into(),
                    _ => cropped(image(shown), 124, 88, 10),
                })
                .padding(5)
                .style(theme::row(false))
                .on_press(Msg::TraySend(tray, path.clone()))
                .into()
            });
            thin(RowW::with_children(items).spacing(4).wrap())
                .height(Length::Shrink)
                .width(Fill)
                .into()
        };
        container(column![head, body].spacing(8))
            .padding(12)
            .max_height(300)
            .style(theme::card)
            .into()
    }

    fn emoji_panel(&self) -> El<'_> {
        let q = self.emoji_query.trim().to_lowercase();
        let known = |e: &&'static emojis::Emoji| e.emoji_version() <= EMOJI_VERSION;
        let mut tabs = RowW::new().spacing(2);
        for (i, g) in emojis::Group::iter().enumerate() {
            let face = g.emojis().next().map_or("?", |e| e.as_str());
            tabs = tabs.push(
                button(text(face).size(19).font(EMOJI))
                    .padding([5, 8])
                    .style(theme::row(q.is_empty() && self.emoji_group == i))
                    .on_press(Msg::EmojiGroup(i)),
            );
        }
        let find = text_input("Search emoji", &self.emoji_query)
            .on_input(Msg::EmojiSearch)
            .size(14)
            .padding([8, 12])
            .style(theme::boxed_input);
        let shown: Vec<&str> = if q.is_empty() {
            emojis::Group::iter()
                .nth(self.emoji_group)
                .into_iter()
                .flat_map(|g| g.emojis().collect::<Vec<_>>())
                .filter(known)
                .map(|e| e.as_str())
                .collect()
        } else {
            emojis::iter()
                .filter(known)
                .filter(|e| {
                    // The start of a word: "cat" should not find "identification".
                    let words = |s: &str| {
                        s.to_lowercase()
                            .split([' ', '_', '-'])
                            .any(|w| w.starts_with(&q))
                    };
                    e.name().to_lowercase().contains(&format!(" {q}"))
                        || words(e.name())
                        || e.shortcodes().any(|s| words(s) || s.starts_with(&q))
                })
                .take(120)
                .map(|e| e.as_str())
                .collect()
        };
        let cell = |e: &str| -> El<'_> {
            button(
                container(text(e.to_owned()).size(25).font(EMOJI))
                    .center_x(32)
                    .center_y(32),
            )
            .padding(3)
            .style(theme::row(false))
            .on_press(Msg::Emoji(e.to_owned()))
            .into()
        };
        let mut all = Column::new().spacing(6);
        if q.is_empty() && !self.prefs.emoji.is_empty() {
            let recent = self.prefs.emoji.iter().map(|e| cell(e));
            all = all
                .push(small("Recently used"))
                .push(RowW::with_children(recent).wrap())
                .push(small("All"));
        }
        if shown.is_empty() {
            all = all.push(container(small("Nothing found.")).padding(12));
        }
        all = all.push(RowW::with_children(shown.into_iter().map(cell)).wrap());
        column![
            row![tabs, find].spacing(12).align_y(Vertical::Center),
            thin(all).height(Length::Shrink).width(Fill)
        ]
        .spacing(10)
        .into()
    }

    // ---- settings -------------------------------------------------------

    fn settings_page(&self) -> El<'_> {
        let p = &self.prefs;
        let now = self.scheme().colors[theme::ACCENT];
        let mut accents = RowW::new()
            .spacing(10)
            .align_y(Vertical::Center)
            .extend(swatches(Some(now), |c| Msg::Set(Set::Accent(c))));
        accents = accents.push(
            text_input("#2447e0", &self.accent_text)
                .on_input(Msg::AccentText)
                .size(14)
                .padding([8, 12])
                .width(100)
                .style(theme::boxed_input),
        );
        let mut walls = choices(Wallpaper::ALL.map(|(w, n)| (n, w)), p.wallpaper, |w| {
            Set::Wallpaper(w)
        });
        walls = walls.push(flat(text("Choose a picture…").size(14)).on_press(Msg::WallpaperFile));
        let sample = |mine, s| {
            container(linked(s, mine, p.text))
                .padding(if p.compact { [7, 14] } else { [11, 18] })
                .style(theme::bubble(mine, true, false, p.corner))
        };
        let preview = container(
            column![
                sample(false, "This is how messages *look*"),
                container(sample(true, "Nice, I like it 🎨"))
                    .width(Fill)
                    .align_x(Horizontal::Right)
            ]
            .spacing(8),
        )
        .padding(18)
        .width(Fill)
        .style(theme::backdrop(p.wallpaper == Wallpaper::Gradient));
        let mut look = column![
            preview,
            self.theme_cards(),
            setting("Colour", accents),
            setting("Background", walls),
        ]
        .spacing(16);
        if p.wallpaper == Wallpaper::Picture {
            look = look.push(setting(
                "Cover the picture",
                choices(
                    [("Lightly", 40), ("Medium", 60), ("Strongly", 80)],
                    p.dim,
                    Set::Dim,
                ),
            ));
        }
        look = look
            .push(setting(
                "Bubbles",
                choices(
                    [("Square", 4), ("Soft", 12), ("Round", 22)],
                    p.corner,
                    Set::Corner,
                ),
            ))
            .push(setting(
                "Message text",
                choices(
                    [("Small", 14), ("Normal", 16), ("Large", 19), ("Huge", 23)],
                    p.text,
                    Set::Text,
                ),
            ))
            .push(setting(
                "Interface size",
                choices(
                    [
                        ("80 %", 80),
                        ("90 %", 90),
                        ("100 %", 100),
                        ("115 %", 115),
                        ("130 %", 130),
                    ],
                    p.zoom,
                    Set::Zoom,
                ),
            ))
            .push(setting(
                "Chat list",
                choices(
                    [("Narrow", 280), ("Normal", 340), ("Wide", 430)],
                    p.sidebar,
                    Set::Sidebar,
                ),
            ))
            .push(switch(
                "Compact: more chats and messages at once",
                p.compact,
                Set::Compact,
            ));
        let mut start = column![
            switch(
                "Enter sends (otherwise Ctrl+Enter)",
                p.enter_sends,
                Set::EnterSends
            ),
            switch(
                "Keep running in the tray when the window is closed",
                p.background,
                Set::Background
            ),
        ]
        .spacing(14);
        start = start.push(
            toggler(self.autostart)
                .label("Start in the tray when I log in")
                .spacing(12)
                .style(theme::toggle)
                .on_toggle(Msg::Autostart),
        );
        let keys = [
            ("Ctrl+K", "Go to a chat"),
            ("Ctrl+F", "Search"),
            ("Alt+↑ / Alt+↓", "Previous or next chat"),
            ("Ctrl+V", "Paste text or a picture"),
            ("Ctrl+,", "Settings"),
            ("Esc", "Close or cancel"),
            ("*bold*  _italic_  ~struck~  `code`", "Format text"),
            (":tada:", "Emoji by name"),
        ];
        let mut help = Column::new().spacing(8);
        for (k, what) in keys {
            help = help.push(row![text(k).size(14).font(BOLD).width(270), small(what)]);
        }
        let account: El = if self.confirm_logout {
            column![
                text("Log out and delete all messages and files stored on this computer? Your phone keeps its copy."),
                row![
                    button("Log out and delete")
                        .padding([9, 18])
                        .style(theme::danger)
                        .on_press(Msg::Logout),
                    flat("Cancel").on_press(Msg::AskLogout(false))
                ]
                .spacing(8)
                .align_y(Vertical::Center)
            ]
            .spacing(14)
            .into()
        } else {
            row![
                text(if self.me.is_empty() {
                    "Linked to your phone".into()
                } else {
                    format!("Linked as {}", self.me)
                })
                .width(Fill),
                flat(text("Log out").style(text::danger)).on_press(Msg::AskLogout(true))
            ]
            .align_y(Vertical::Center)
            .into()
        };
        let page = column![
            row![
                tool(Icon::Back, "Back", Msg::Settings(false)),
                text("Settings").size(24).font(BOLD)
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            section("Appearance", look.into()),
            section(
                "Privacy",
                column![
                    switch("Tell others when I have read or played something", p.receipts, Set::Receipts),
                    switch("Show others when I am typing", p.typing, Set::Typing),
                    switch("Show others when I am online", p.online, Set::Online),
                    small("These apply to this computer; your phone has its own settings. While you are hidden, WhatsApp may not show you when others are online.")
                ]
                .spacing(14)
                .into(),
            ),
            section(
                "Notifications",
                column![
                    switch("Show a notification for new messages", p.notifications, Set::Notifications),
                    switch("Include the text of the message", p.previews, Set::Previews),
                ]
                .spacing(14)
                .into(),
            ),
            section("Program", start.into()),
            section("Keyboard", help.into()),
            section("Account", account),
        ]
        .spacing(18)
        .max_width(680);
        thin(container(page).center_x(Fill).padding(32))
            .height(Fill)
            .width(Fill)
            .into()
    }
}

/// The ready-made accent colours as round buttons.
pub(super) fn swatches<'a>(
    now: Option<Color>,
    msg: impl Fn(Color) -> Msg + 'a,
) -> impl Iterator<Item = El<'a>> {
    theme::ACCENTS.into_iter().map(move |(name, c)| {
        tooltip(
            button(Space::new().width(34).height(34))
                .padding(0)
                .style(theme::swatch(c, now == Some(c)))
                .on_press(msg(c)),
            container(text(name).size(12))
                .padding([5, 9])
                .style(theme::card),
            tooltip::Position::Bottom,
        )
        .into()
    })
}

/// One of several values, as a row of pills.
fn choices<'a, T: Copy + PartialEq, const N: usize>(
    all: [(&'a str, T); N],
    now: T,
    set: impl Fn(T) -> Set,
) -> RowW<'a, Msg> {
    let mut out = RowW::new().spacing(6);
    for (name, v) in all {
        out = out.push(
            button(text(name).size(14))
                .padding([7, 14])
                .style(theme::chip(v == now))
                .on_press(Msg::Set(set(v))),
        );
    }
    out
}

pub(super) fn setting<'a>(name: &'a str, body: RowW<'a, Msg>) -> El<'a> {
    row![small(name).size(14).width(130), body.wrap()]
        .align_y(Vertical::Center)
        .into()
}

fn switch<'a>(label: &'a str, on: bool, set: fn(bool) -> Set) -> El<'a> {
    toggler(on)
        .label(label)
        .spacing(12)
        .style(theme::toggle)
        .on_toggle(move |v| Msg::Set(set(v)))
        .into()
}

fn chat_menu<'a>(c: &'a Chat, folders: &'a [Folder]) -> El<'a> {
    let jid = || c.jid.clone();
    let now = crate::store::now();
    let item = |i, label: &'static str, msg| {
        flat(
            row![icon(i, 16.0, strong), text(label).size(13)]
                .spacing(7)
                .align_y(Vertical::Center),
        )
        .on_press(msg)
        .into()
    };
    let mut all: Vec<El> = vec![item(
        Icon::Pin,
        if c.pinned { "Unpin" } else { "Pin" },
        Msg::Pin(jid(), !c.pinned),
    )];
    all.push(if c.unread > 0 {
        item(Icon::Checks, "Mark as read", Msg::MarkRead(jid()))
    } else {
        item(Icon::Unread, "Mark as unread", Msg::MarkUnread(jid()))
    });
    all.push(item(
        Icon::Archive,
        if c.archived { "Unarchive" } else { "Archive" },
        Msg::Archive(jid(), !c.archived),
    ));
    if c.muted {
        all.push(item(Icon::Bell, "Unmute", Msg::Silence(jid(), 0)));
    } else {
        for (label, until) in [
            ("Mute 8 hours", now + 8 * 3600),
            ("Mute a week", now + 7 * 86_400),
            ("Mute always", i64::MAX),
        ] {
            all.push(item(Icon::Muted, label, Msg::Silence(jid(), until)));
        }
    }
    all.push(item(
        Icon::Palette,
        "Colour and background",
        Msg::Custom(Do::Look(Some(jid()))),
    ));
    for (i, f) in folders.iter().enumerate() {
        let inside = f.chats.contains(&c.jid);
        let mark = if inside { Icon::Check } else { Icon::Folder };
        all.push(
            flat(
                row![icon(mark, 16.0, strong), text(&f.name).size(13)]
                    .spacing(7)
                    .align_y(Vertical::Center),
            )
            .on_press(Msg::Custom(Do::FolderChat(i, jid())))
            .into(),
        );
    }
    all.push(item(
        Icon::Plus,
        "New folder",
        Msg::Custom(Do::Folder(None, Some(jid()))),
    ));
    container(RowW::with_children(all).wrap())
        .padding(5)
        .width(Fill)
        .style(theme::card)
        .into()
}

// ---- above the message box ----------------------------------------------

fn scheduled(l: &Later) -> El<'_> {
    let now = crate::store::now();
    let when = if l.missed(now) {
        "Not sent, the program was closed:".to_owned()
    } else {
        let day = match (format::date(l.at) - format::date(now)).num_days() {
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            _ => format::day(
                format::date(l.at),
                format::date(l.at) + chrono::Days::new(9),
            ),
        };
        format!("{day}, {}", format::time(l.at))
    };
    container(
        row![
            icon(Icon::Clock, 17.0, |t| t.palette().primary),
            text(when).size(14).font(BOLD),
            container(emoji_line(&l.text.replace('\n', " "), 14.0, faint))
                .width(Fill)
                .clip(true),
            flat(text("Send now").size(13)).on_press(Msg::LaterNow(l.id)),
            button(icon(Icon::Close, 17.0, faint))
                .padding(6)
                .style(theme::ghost)
                .on_press(Msg::LaterCancel(l.id))
        ]
        .spacing(10)
        .align_y(Vertical::Center),
    )
    .padding(padding::all(5).left(18).right(10))
    .style(theme::card)
    .into()
}

fn later_panel(typed: &str, has_text: bool) -> El<'_> {
    let now = chrono::Local::now();
    let mut quick = RowW::new().spacing(6);
    for (name, at) in format::later(now) {
        quick = quick.push(
            button(text(name).size(14))
                .padding([7, 14])
                .style(theme::chip(false))
                .on_press_maybe(has_text.then_some(Msg::LaterAt(at))),
        );
    }
    let at = format::moment(typed, now).filter(|_| has_text);
    let hint = if !has_text {
        "Write the message below first."
    } else {
        "The program has to be running at that time, the tray is enough."
    };
    container(
        column![
            row![
                text("Send later").size(15).font(BOLD).width(Fill),
                button(icon(Icon::Close, 17.0, faint))
                    .padding(6)
                    .style(theme::ghost)
                    .on_press(Msg::Later(false))
            ]
            .align_y(Vertical::Center),
            quick.wrap(),
            row![
                text_input("18:30 or 31.12. 18:30", typed)
                    .on_input(Msg::LaterText)
                    .on_submit_maybe(at.map(Msg::LaterAt))
                    .size(14)
                    .padding([9, 12])
                    .width(220)
                    .style(theme::boxed_input),
                button(text("Schedule").size(14))
                    .padding([9, 18])
                    .style(theme::solid)
                    .on_press_maybe(at.map(Msg::LaterAt)),
                small(hint)
            ]
            .spacing(10)
            .align_y(Vertical::Center)
        ]
        .spacing(10),
    )
    .padding(14)
    .style(theme::card)
    .into()
}

fn attachments(files: &[std::path::PathBuf]) -> El<'_> {
    let items = files.iter().enumerate().map(|(i, p)| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let picture = crate::backend::media::classify(p).0 == Kind::Image;
        let face: El = if picture {
            image(p)
                .width(64)
                .height(64)
                .content_fit(iced::ContentFit::Contain)
                .into()
        } else {
            container(icon(Icon::Document, 24.0, strong))
                .center_x(44)
                .center_y(44)
                .into()
        };
        container(
            row![
                face,
                container(line(name).size(14)).max_width(180).clip(true),
                button(icon(Icon::Close, 16.0, faint))
                    .padding(6)
                    .style(theme::ghost)
                    .on_press(Msg::CancelFile(i))
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        )
        .padding(8)
        .style(theme::card)
        .into()
    });
    RowW::with_children(items).spacing(8).wrap().into()
}

/// Replaces the message box while the microphone is on.
fn recorder(seconds: f32, levels: &[f32]) -> El<'_> {
    let bars = levels.iter().map(|l| {
        container(Space::new())
            .width(3)
            .height(4.0 + l * 30.0)
            .style(theme::beat(false, true))
            .into()
    });
    container(
        row![
            button(icon(Icon::Trash, 22.0, |t| t.palette().danger))
                .padding(13)
                .style(theme::ghost)
                .on_press(Msg::Recorded(false)),
            container(Space::new())
                .width(10)
                .height(10)
                .style(theme::live),
            text(format::clock(seconds)).size(16).font(BOLD),
            container(
                RowW::with_children(bars)
                    .spacing(2)
                    .height(36)
                    .align_y(Vertical::Center)
            )
            .width(Fill)
            .clip(true),
            button(icon(Icon::Send, 22.0, theme::on_accent))
                .padding(13)
                .style(theme::solid)
                .on_press(Msg::Recorded(true))
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    )
    .padding(6)
    .style(theme::field)
    .into()
}

/// Whether `b` continues the run of messages that `a` is part of.
fn grouped(a: &Row, b: &Row) -> bool {
    a.msg.from_me == b.msg.from_me
        && a.msg.sender == b.msg.sender
        && b.msg.ts - a.msg.ts < GROUP_GAP
        && format::date(a.msg.ts) == format::date(b.msg.ts)
        && (a.msg.status == Status::Failed) == (b.msg.status == Status::Failed)
}

// ---- polls --------------------------------------------------------------

fn poll_card<'a>(r: &'a Row) -> El<'a> {
    let m = &r.msg;
    let mine = m.from_me;
    let ink = move |t: &Theme| theme::ink(t, mine);
    let mut all = Column::new()
        .spacing(12)
        .width(340)
        .push(linked_bold(&m.content.text));
    let Some(p) = &r.poll else {
        return all
            .push(
                text("This poll could not be read.")
                    .size(14)
                    .style(soft(mine)),
            )
            .into();
    };
    let open = p.open(crate::store::now());
    let rule = match (open, p.single(), p.def.selectable) {
        (false, ..) => "Voting is closed".to_owned(),
        (_, true, _) => "Choose one".to_owned(),
        (_, _, 0) => "Choose one or more".to_owned(),
        (_, _, n) if n as usize >= p.def.options.len() => "Choose one or more".to_owned(),
        (_, _, n) => format!("Choose up to {n}"),
    };
    all = all.push(text(rule).size(13).style(soft(mine)));
    for (i, o) in p.def.options.iter().enumerate() {
        let names = &p.votes[i];
        let on = p.mine.contains(&i);
        let check: El = if on {
            icon(Icon::Check, 14.0, move |t| {
                if mine {
                    theme::accent(t)
                } else {
                    t.palette().background
                }
            })
            .into()
        } else {
            Space::new().into()
        };
        let share = (names.len() * 100 / p.voters.max(1)).min(100) as u16;
        let mut track = RowW::new().height(6);
        if share > 0 {
            track = track.push(
                container(Space::new())
                    .width(FillPortion(share))
                    .height(6)
                    .style(theme::bar(mine)),
            );
        }
        if share < 100 {
            track = track.push(Space::new().width(FillPortion(100 - share)));
        }
        let option = button(
            row![
                container(check)
                    .center_x(20)
                    .center_y(20)
                    .style(theme::mark(mine, on, p.single())),
                column![
                    row![
                        container(emoji_line(&o.name, 15.0, ink)).width(Fill),
                        text(names.len()).size(14).style(soft(mine))
                    ]
                    .spacing(8),
                    container(track).style(theme::inset(mine))
                ]
                .spacing(7)
            ]
            .spacing(11),
        )
        .padding([2, 0])
        .style(theme::plain)
        .on_press_maybe(open.then(|| Msg::Vote(m.id.clone(), i)));
        all = all.push(if names.is_empty() || p.def.hide_names {
            El::from(option)
        } else {
            tooltip(
                option,
                container(text(names.join(", ")).size(13))
                    .padding([7, 11])
                    .max_width(300)
                    .style(theme::card),
                tooltip::Position::Bottom,
            )
            .into()
        });
    }
    let total = match p.voters {
        0 => "No votes yet".to_owned(),
        1 => "1 person voted".to_owned(),
        n => format!("{n} people voted"),
    };
    all.push(text(total).size(13).style(soft(mine))).into()
}

fn poll_editor(d: &Draft) -> El<'_> {
    let input = |hint, value| {
        text_input(hint, value)
            .padding([12, 16])
            .size(16)
            .style(theme::boxed_input)
    };
    let mut options = Column::new().spacing(8);
    for (i, o) in d.options.iter().enumerate() {
        options = options.push(input("Option", o).on_input(move |s| Msg::PollOption(i, s)));
    }
    let problem = d.problem();
    let form = column![
        row![
            tool(Icon::Back, "Back", Msg::PollOpen(false)),
            text("New poll").size(24).font(BOLD)
        ]
        .spacing(8)
        .align_y(Vertical::Center),
        column![
            small("Question"),
            input("What do you want to ask?", &d.question).on_input(Msg::PollQuestion)
        ]
        .spacing(8),
        column![small("Options"), options].spacing(8),
        toggler(d.multiple)
            .label("Allow several answers")
            .spacing(12)
            .style(theme::toggle)
            .on_toggle(Msg::PollMultiple),
        row![
            solid("Send poll").on_press_maybe(problem.is_none().then_some(Msg::PollCreate)),
            small(problem.unwrap_or_default())
        ]
        .spacing(14)
        .align_y(Vertical::Center)
    ]
    .spacing(22)
    .max_width(520);
    thin(container(form).center_x(Fill).padding(32))
        .height(Fill)
        .width(Fill)
        .into()
}

// ---- small pieces -------------------------------------------------------

/// A picture that fills its place; what does not fit is cut off.
fn cropped<'a>(
    picture: image::Image<image::Handle>,
    width: impl Into<Length>,
    height: impl Into<Length>,
    round: u32,
) -> El<'a> {
    picture
        .width(width)
        .height(height)
        .content_fit(iced::ContentFit::Cover)
        .border_radius(round)
        .into()
}

fn thin<'a>(body: impl Into<El<'a>>) -> scrollable::Scrollable<'a, Msg> {
    let bar = scrollable::Scrollbar::new()
        .width(6)
        .scroller_width(6)
        .margin(3);
    scrollable(body)
        .direction(scrollable::Direction::Vertical(bar))
        .style(theme::scroll)
}

fn centered<'a>(body: impl Into<El<'a>>) -> El<'a> {
    container(body).center(Fill).padding(24).into()
}

fn section<'a>(name: &'static str, body: El<'a>) -> El<'a> {
    container(column![text(name).font(BOLD).size(15), body].spacing(14))
        .padding(20)
        .width(Fill)
        .style(theme::card)
        .into()
}

fn hairline(t: &Theme) -> rule::Style {
    rule::Style {
        color: extra(t).line,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

fn ticks<'a>(s: Status) -> El<'a> {
    match s {
        Status::Failed => Space::new().into(),
        Status::Pending => icon(Icon::Clock, 14.0, faint).into(),
        Status::Sent => icon(Icon::Check, 15.0, faint).into(),
        Status::Delivered => icon(Icon::Checks, 17.0, faint).into(),
        Status::Read => icon(Icon::Checks, 17.0, |t| t.palette().primary).into(),
    }
}

fn linked<'a>(body: &'a str, mine: bool, size: u16) -> El<'a> {
    let mut spans = Vec::new();
    for (piece, look) in format::markup(body) {
        let dress = |s: text::Span<'a, String>| {
            let s = s.strikethrough(look.strike);
            if s.font.is_some() {
                return s;
            }
            match (look.code, look.bold, look.italic) {
                (true, ..) => s.font(Font::MONOSPACE),
                (_, bold, true) => s.font(Font {
                    weight: if bold {
                        font::Weight::Bold
                    } else {
                        font::Weight::Normal
                    },
                    ..ITALIC
                }),
                (_, true, _) => s.font(BOLD),
                _ => s,
            }
        };
        for (part, is_link) in format::links(piece) {
            if is_link {
                spans.push(dress(span(part).link(part.to_owned()).underline(true)));
            } else {
                spans.extend(emoji_spans(part).map(dress));
            }
        }
    }
    rich_text(spans)
        .size(u32::from(size))
        .on_link_click(Msg::OpenLink)
        .style(move |t| text::Style {
            color: Some(theme::ink(t, mine)),
        })
        .into()
}

fn linked_bold<'a>(body: &'a str) -> El<'a> {
    let spans: Vec<_> = emoji_spans(body)
        .map(|s| if s.font.is_some() { s } else { s.font(BOLD) })
        .collect();
    rich_text(spans)
        .size(16)
        .on_link_click(Msg::OpenLink)
        .into()
}

fn emoji_spans<'a>(s: &'a str) -> impl Iterator<Item = text::Span<'a, String>> {
    format::emoji_runs(s).into_iter().map(|(part, emoji)| {
        if emoji {
            span(part).font(EMOJI)
        } else {
            span(part)
        }
    })
}

/// One line with emoji in colour.
fn emoji_line<'a>(s: &str, size: f32, color: impl Fn(&Theme) -> Color + 'a) -> El<'a> {
    let spans: Vec<text::Span<'a, String>> = format::emoji_runs(s)
        .into_iter()
        .map(|(part, emoji)| {
            let t = span(part.to_owned());
            if emoji { t.font(EMOJI) } else { t }
        })
        .collect();
    rich_text(spans)
        .size(size)
        .wrapping(text::Wrapping::None)
        .on_link_click(Msg::OpenLink)
        .style(move |t| text::Style {
            color: Some(color(t)),
        })
        .into()
}

//! What the user arranges: own themes, the look of single chats and folders.

use super::icons::{Icon, icon};
use super::prefs::{self, Wallpaper};
use super::theme::{self, Choice, Scheme, clean};
use super::view::{El, flat, line, setting, small, solid, strong, swatches, tool};
use super::{App, Filter, Msg, Set};
use crate::backend;
use crate::model::Chat;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Space, button, column, container, image, row, slider, stack, text, text_input,
};
use iced::{Color, Fill, Task};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// How one chat differs from the rest. What is `None` follows the settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    pub accent: Option<Color>,
    pub wallpaper: Option<Wallpaper>,
    /// File name of the chat's own background picture.
    pub picture: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub name: String,
    pub chats: Vec<String>,
}

/// Kept apart from the settings, because it names chats.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Own {
    pub looks: BTreeMap<String, Look>,
    pub folders: Vec<Folder>,
}

const PICTURE: &str = "wallpaper-";

impl Own {
    pub fn parse(s: &str) -> Self {
        let mut own = Self::default();
        for (key, v) in s.lines().filter_map(|l| l.split_once('=')) {
            let mut parts = v.split('|');
            let first = parts.next().unwrap_or_default();
            if first.is_empty() {
                continue;
            }
            match key {
                "folder" => own.folders.push(Folder {
                    name: clean(first),
                    chats: parts.map(Into::into).collect(),
                }),
                "look" => {
                    let mut next = || parts.next().unwrap_or_default();
                    let look = Look {
                        accent: prefs::color(next()),
                        wallpaper: Wallpaper::from_name(next()),
                        picture: Some(next())
                            .filter(|p| p.starts_with(PICTURE) && !p.contains('/'))
                            .map(Into::into),
                    };
                    own.looks.insert(first.into(), look);
                }
                _ => {}
            }
        }
        own
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for f in &self.folders {
            let chats: String = f.chats.iter().map(|c| format!("|{c}")).collect();
            out += &format!("folder={}{chats}\n", f.name);
        }
        for (jid, l) in &self.looks {
            out += &format!(
                "look={jid}|{}|{}|{}\n",
                l.accent.map(prefs::hex).unwrap_or_default(),
                l.wallpaper.map(Wallpaper::name).unwrap_or_default(),
                l.picture.as_deref().unwrap_or_default()
            );
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.looks.is_empty() && self.folders.is_empty()
    }

    /// A chat is known by another address now.
    fn rename(&mut self, from: &str, to: &str) {
        if let Some(l) = self.looks.remove(from) {
            self.looks.entry(to.into()).or_insert(l);
        }
        for f in &mut self.folders {
            if let Some(i) = f.chats.iter().position(|c| c == from) {
                f.chats.remove(i);
                if !f.chats.iter().any(|c| c == to) {
                    f.chats.push(to.into());
                }
            }
        }
    }
}

/// The colour being adjusted. Hue and saturation are kept here, because a
/// black or grey colour cannot hold them.
pub struct Edit {
    pub slot: usize,
    hsv: [f32; 3],
    hex: String,
    name: String,
    /// "Delete" was pressed once.
    sure: bool,
}

pub struct FolderEdit {
    at: Option<usize>,
    /// The chat to put into the new folder.
    chat: Option<String>,
    name: String,
}

#[derive(Debug, Clone)]
pub enum Do {
    Pick(Scheme),
    Edit(bool),
    Slot(usize),
    /// Hue, saturation or brightness was moved.
    Slide(usize, f32),
    Slid,
    Hex(String),
    Name(String),
    Forget,
    Import,
    Imported(Option<PathBuf>),
    Export,
    Exported(Option<PathBuf>),
    /// Show or hide the look of this chat.
    Look(Option<String>),
    LookAccent(Option<Color>),
    LookHex(String),
    LookWall(Option<Wallpaper>),
    LookFile,
    LookPicked(String, Option<PathBuf>),
    LookReset,
    Folder(Option<usize>, Option<String>),
    FolderName(String),
    FolderSave,
    FolderDelete,
    FolderCancel,
    /// Put a chat into a folder or take it out.
    FolderChat(usize, String),
}

impl App {
    /// The colours in use.
    pub(crate) fn scheme(&self) -> Scheme {
        let p = &self.prefs;
        match p.theme {
            Choice::Custom => p.scheme.clone(),
            c => c.scheme(self.system, p.accent),
        }
    }

    fn look(&self) -> Option<&Look> {
        self.own.looks.get(self.open.as_deref()?)
    }

    pub(crate) fn chat_theme(&self) -> iced::Theme {
        let mut s = self.scheme();
        if let Some(c) = self.look().and_then(|l| l.accent) {
            s.set_accent(c);
        }
        theme::build(&s)
    }

    /// The background of the open chat.
    pub(crate) fn backdrop(&self) -> (Wallpaper, Option<&image::Handle>) {
        match self.look().and_then(|l| l.wallpaper) {
            Some(Wallpaper::Picture) => {
                let own = self.chat_wall.as_ref().map(|(_, h)| h);
                (Wallpaper::Picture, own.or(self.wallpaper.as_ref()))
            }
            Some(w) => (w, None),
            None => (self.prefs.wallpaper, self.wallpaper.as_ref()),
        }
    }

    pub(crate) fn load_chat_wall(&mut self) {
        let name = self.look().and_then(|l| l.picture.clone());
        if name.as_ref() == self.chat_wall.as_ref().map(|w| &w.0) {
            return;
        }
        self.chat_wall = name.and_then(|n| {
            let bytes = std::fs::read(self.paths.own_wallpaper(&n)).ok()?;
            Some((n, image::Handle::from_bytes(bytes)))
        });
    }

    fn save_own(&mut self) {
        let text = self.own.text();
        if let Err(e) = backend::media::save(&self.paths.own(), text.as_bytes()) {
            self.error = Some(format!("Could not save this: {e:#}"));
        }
    }

    /// Follow chats to their new address, and forget everything after the
    /// chats were deleted by logging out.
    pub(crate) fn tidy_own(&mut self) {
        if self.own.is_empty() {
            return;
        }
        if self.chats.is_empty() {
            for name in self.own.looks.values().filter_map(|l| l.picture.as_ref()) {
                let _ = std::fs::remove_file(self.paths.own_wallpaper(name));
            }
            self.own = Own::default();
            self.chat_wall = None;
            self.filter = Filter::All;
            self.save_own();
            return;
        }
        let known = |j: &str| self.chats.iter().any(|c| c.jid == j);
        let looks = self.own.looks.keys();
        let missing: Vec<String> = looks
            .chain(self.own.folders.iter().flat_map(|f| &f.chats))
            .filter(|j| !known(j))
            .cloned()
            .collect();
        let mut moved = false;
        for old in missing {
            if let Ok(new) = self.store.canon(&old)
                && new != old
            {
                self.own.rename(&old, &new);
                moved = true;
            }
        }
        if moved {
            self.save_own();
        }
    }

    pub(crate) fn in_filter(&self, c: &Chat) -> bool {
        match self.filter {
            Filter::All => !c.archived,
            Filter::Unread => !c.archived && c.unread > 0,
            Filter::Groups => !c.archived && c.is_group(),
            Filter::Archived => c.archived,
            Filter::Folder(i) => self
                .own
                .folders
                .get(i)
                .is_some_and(|f| f.chats.contains(&c.jid)),
        }
    }

    fn name_taken(&self, name: &str) -> bool {
        theme::presets()
            .chain(self.prefs.saved.iter().cloned())
            .any(|s| s.name == name)
            || Choice::BASIC.iter().any(|c| c.name() == name)
    }

    fn free_name(&self, wish: &str) -> String {
        let short: String = wish.chars().take(theme::NAME - 4).collect();
        std::iter::once(clean(wish))
            .chain((2..).map(|n| format!("{} {n}", short.trim())))
            .find(|n| !self.name_taken(n))
            .unwrap_or_default()
    }

    fn is_own(&self) -> bool {
        let p = &self.prefs;
        p.theme == Choice::Custom && p.saved.iter().any(|s| s.name == p.scheme.name)
    }

    /// Change the theme in use. The ready-made ones stay as they are; a copy
    /// is changed instead.
    pub(crate) fn change_theme(&mut self, change: impl FnOnce(&mut Scheme)) {
        if !self.is_own() {
            let mut s = self.scheme();
            s.name = self.free_name(&match self.prefs.theme {
                Choice::Custom => format!("My {}", s.name),
                _ => "My theme".into(),
            });
            self.add_theme(s);
        }
        let p = &mut self.prefs;
        let old = p.scheme.name.clone();
        change(&mut p.scheme);
        if let Some(s) = p.saved.iter_mut().find(|s| s.name == old) {
            *s = p.scheme.clone();
        }
    }

    fn add_theme(&mut self, s: Scheme) {
        self.prefs.saved.push(s.clone());
        self.use_theme(s);
    }

    fn use_theme(&mut self, s: Scheme) {
        self.accent_text = prefs::hex(s.colors[theme::ACCENT]);
        self.prefs.scheme = s;
        self.prefs.theme = Choice::Custom;
    }

    fn edit_slot(&mut self, slot: usize) {
        let c = self.prefs.scheme.colors[slot];
        self.edit = Some(Edit {
            slot,
            hsv: theme::hsv(c),
            hex: prefs::hex(c),
            name: self.prefs.scheme.name.clone(),
            sure: false,
        });
    }

    fn put_color(&mut self, c: Color) {
        if let Some(slot) = self.edit.as_ref().map(|e| e.slot) {
            self.change_theme(|s| s.colors[slot] = c);
            self.accent_text = prefs::hex(self.prefs.scheme.colors[theme::ACCENT]);
        }
    }

    fn change_look(&mut self, change: impl FnOnce(&mut Look)) {
        let Some(jid) = self.open.clone() else {
            return;
        };
        let mut look = self.own.looks.remove(&jid).unwrap_or_default();
        let old = look.picture.clone();
        change(&mut look);
        if old != look.picture
            && let Some(old) = old
        {
            let _ = std::fs::remove_file(self.paths.own_wallpaper(&old));
        }
        if look != Look::default() {
            self.own.looks.insert(jid, look);
        }
        self.load_chat_wall();
        self.save_own();
    }

    pub(crate) fn custom(&mut self, what: Do) -> Task<Msg> {
        match what {
            Do::Pick(s) => {
                self.edit = None;
                self.use_theme(s);
                self.save_settings();
            }
            Do::Edit(false) => self.edit = None,
            Do::Edit(true) => {
                self.change_theme(|_| ());
                self.edit_slot(theme::MINE);
                self.save_settings();
            }
            Do::Slot(i) => self.edit_slot(i),
            Do::Slide(i, v) => {
                if let Some(e) = &mut self.edit {
                    e.hsv[i] = v;
                    let c = theme::from_hsv(e.hsv);
                    e.hex = prefs::hex(c);
                    self.put_color(c);
                }
            }
            Do::Slid => self.save_settings(),
            Do::Hex(t) => {
                if let Some(e) = &mut self.edit {
                    let c = prefs::color(&t);
                    e.hex = t;
                    if let Some(c) = c {
                        e.hsv = theme::hsv(c);
                        self.put_color(c);
                        self.save_settings();
                    }
                }
            }
            Do::Name(t) => {
                let name = clean(&t);
                if !name.is_empty() && !self.name_taken(&name) {
                    self.change_theme(|s| s.name = name);
                    self.save_settings();
                }
                if let Some(e) = &mut self.edit {
                    e.name = t;
                }
            }
            Do::Forget => {
                if let Some(e) = &mut self.edit
                    && !e.sure
                {
                    e.sure = true;
                } else {
                    self.edit = None;
                    let p = &mut self.prefs;
                    p.saved.retain(|s| s.name != p.scheme.name);
                    p.theme = Choice::Dark;
                    p.scheme = Choice::Dark.scheme(self.system, p.accent);
                    self.accent_text = prefs::hex(p.accent);
                    self.save_settings();
                }
            }
            Do::Import => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Import a theme")
                            .add_filter("Themes", &["rustapp-theme", "txt"])
                            .pick_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    |f| Msg::Custom(Do::Imported(f)),
                );
            }
            Do::Imported(None) | Do::Exported(None) | Do::LookPicked(_, None) => {}
            Do::Imported(Some(path)) => match read_theme(&path) {
                Ok(mut s) => {
                    self.edit = None;
                    s.name = self.free_name(&s.name);
                    self.add_theme(s);
                    self.save_settings();
                }
                Err(e) => self.error = Some(format!("Could not import: {e:#}")),
            },
            Do::Export => {
                let name = self.scheme().name.replace('/', "-");
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("Export this theme")
                            .set_file_name(format!("{name}.rustapp-theme"))
                            .save_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    |f| Msg::Custom(Do::Exported(f)),
                );
            }
            Do::Exported(Some(path)) => {
                if let Err(e) = std::fs::write(path, self.scheme().file()) {
                    self.error = Some(format!("Could not export: {e}"));
                }
            }
            Do::Look(None) => self.look_text = None,
            Do::Look(Some(jid)) => {
                let task = if self.open.as_ref() == Some(&jid) {
                    Task::none()
                } else {
                    self.open_chat(jid, super::PAGE)
                };
                self.chat_menu = None;
                self.settings = false;
                let c = self.look().and_then(|l| l.accent);
                self.look_text = Some(c.map(prefs::hex).unwrap_or_default());
                return task;
            }
            Do::LookAccent(c) => {
                self.look_text = Some(c.map(prefs::hex).unwrap_or_default());
                self.change_look(|l| l.accent = c);
            }
            Do::LookHex(t) => {
                if let Some(c) = prefs::color(&t) {
                    self.change_look(|l| l.accent = Some(c));
                }
                self.look_text = Some(t);
            }
            Do::LookWall(w) => self.change_look(|l| l.wallpaper = w),
            Do::LookFile => {
                let Some(jid) = self.open.clone() else {
                    return Task::none();
                };
                return Task::perform(super::choose_picture(), move |f| {
                    Msg::Custom(Do::LookPicked(jid.clone(), f))
                });
            }
            Do::LookPicked(jid, Some(path)) => {
                // Another chat may have been opened in the meantime.
                if self.open.as_ref() != Some(&jid) {
                    return Task::none();
                }
                let name = format!("{PICTURE}{}", chrono::Utc::now().timestamp_micros());
                match super::save_wallpaper(&path, &self.paths.own_wallpaper(&name)) {
                    Ok(()) => self.change_look(|l| {
                        l.picture = Some(name);
                        l.wallpaper = Some(Wallpaper::Picture);
                    }),
                    Err(e) => self.error = Some(format!("Could not use this picture: {e:#}")),
                }
            }
            Do::LookReset => {
                self.look_text = Some(String::new());
                self.change_look(|l| *l = Look::default());
            }
            Do::Folder(at, chat) => {
                let name = at.and_then(|i| self.own.folders.get(i));
                self.folder_edit = Some(FolderEdit {
                    at,
                    chat,
                    name: name.map(|f| f.name.clone()).unwrap_or_default(),
                });
                self.chat_menu = None;
                return iced::widget::operation::focus(FOLDER);
            }
            Do::FolderName(t) => {
                if let Some(e) = &mut self.folder_edit {
                    e.name = t.chars().take(theme::NAME).collect();
                }
            }
            Do::FolderSave => {
                let Some(e) = self.folder_edit.take_if(|e| !clean(&e.name).is_empty()) else {
                    return Task::none();
                };
                let name = clean(&e.name);
                match e.at.and_then(|i| self.own.folders.get_mut(i)) {
                    Some(f) => f.name = name,
                    None => {
                        self.own.folders.push(Folder {
                            name,
                            chats: e.chat.into_iter().collect(),
                        });
                        self.filter = Filter::Folder(self.own.folders.len() - 1);
                    }
                }
                self.save_own();
            }
            Do::FolderDelete => {
                if let Some(i) = self.folder_edit.take().and_then(|e| e.at)
                    && i < self.own.folders.len()
                {
                    self.own.folders.remove(i);
                    self.filter = Filter::All;
                    self.save_own();
                }
            }
            Do::FolderCancel => self.folder_edit = None,
            Do::FolderChat(i, jid) => {
                if let Some(f) = self.own.folders.get_mut(i) {
                    match f.chats.iter().position(|c| *c == jid) {
                        Some(at) => {
                            f.chats.remove(at);
                        }
                        None => f.chats.push(jid),
                    }
                    self.save_own();
                }
            }
        }
        Task::none()
    }

    // ---- drawing ----------------------------------------------------------

    pub(crate) fn theme_cards(&self) -> El<'_> {
        let p = &self.prefs;
        let mut all = Row::new().spacing(12);
        for c in Choice::BASIC {
            let s = c.scheme(self.system, p.accent);
            all = all.push(card(s, p.theme == c, Msg::Set(Set::Theme(c))));
        }
        for s in theme::presets().chain(p.saved.iter().cloned()) {
            let on = p.theme == Choice::Custom && s.name == p.scheme.name;
            all = all.push(card(s.clone(), on, Msg::Custom(Do::Pick(s))));
        }
        let mut actions = Row::new().spacing(4);
        for (i, label, what) in [
            (Icon::Palette, "Change the colours", Do::Edit(true)),
            (Icon::Download, "Import…", Do::Import),
            (Icon::External, "Export…", Do::Export),
        ] {
            if self.edit.is_none() || !matches!(what, Do::Edit(_)) {
                actions = actions.push(
                    flat(
                        row![icon(i, 17.0, strong), text(label).size(14)]
                            .spacing(8)
                            .align_y(Vertical::Center),
                    )
                    .on_press(Msg::Custom(what)),
                );
            }
        }
        let mut out = column![all.wrap().vertical_spacing(12), actions.wrap()].spacing(12);
        if let Some(e) = &self.edit {
            out = out.push(self.editor(e));
        }
        out.into()
    }

    fn editor<'a>(&'a self, e: &'a Edit) -> El<'a> {
        let colors = self.prefs.scheme.colors;
        let mut slots = Row::new().spacing(6);
        for (i, (name, _)) in theme::SLOTS.iter().enumerate() {
            let dot = container(Space::new())
                .width(16)
                .height(16)
                .style(theme::sample(colors[i], false));
            slots = slots.push(
                button(
                    row![dot, text(*name).size(13)]
                        .spacing(8)
                        .align_y(Vertical::Center),
                )
                .padding([6, 12])
                .style(theme::chip(e.slot == i))
                .on_press(Msg::Custom(Do::Slot(i))),
            );
        }
        let [h, s, v] = e.hsv;
        let hues = (0..=6).map(|i| theme::from_hsv([i as f32 / 6.0, 1.0, 1.0]));
        let ends = |a, b| vec![theme::from_hsv(a), theme::from_hsv(b)];
        let bars = column![
            bar("Colour", 0, h, hues.collect(), [h, 1.0, 1.0]),
            bar("Strength", 1, s, ends([h, 0.0, v], [h, 1.0, v]), e.hsv),
            bar("Brightness", 2, v, ends([h, s, 0.0], [h, s, 1.0]), e.hsv),
        ]
        .spacing(12);
        let field = |hint, value, f: fn(String) -> Do| {
            text_input(hint, value)
                .on_input(move |t| Msg::Custom(f(t)))
                .size(14)
                .padding([8, 12])
                .style(theme::boxed_input)
        };
        let forget = if e.sure {
            "Really delete?"
        } else {
            "Delete theme"
        };
        let names = row![
            small("Name").size(14).width(60),
            field("Name of the theme", &e.name, Do::Name).width(180),
            field("#2447e0", &e.hex, Do::Hex).width(100),
            Space::new().width(Fill),
            flat(text(forget).size(14).style(text::danger)).on_press(Msg::Custom(Do::Forget)),
            solid(text("Done").size(14)).on_press(Msg::Custom(Do::Edit(false)))
        ]
        .spacing(8)
        .align_y(Vertical::Center);
        let warning = self
            .prefs
            .scheme
            .hard_to_read()
            .map(|w| text(w).size(13).style(text::warning));
        container(column![slots.wrap(), bars, names].push(warning).spacing(16))
            .padding(16)
            .width(Fill)
            .style(theme::outline)
            .into()
    }

    pub(crate) fn look_panel<'a>(&'a self, typed: &'a str) -> El<'a> {
        let look = self.look().cloned().unwrap_or_default();
        let choice = |label, on, w| {
            button(text(label).size(14))
                .padding([7, 14])
                .style(theme::chip(on))
                .on_press(Msg::Custom(Do::LookWall(w)))
        };
        let colors = Row::new()
            .spacing(10)
            .align_y(Vertical::Center)
            .push(
                button(text("Like the rest").size(14))
                    .padding([7, 14])
                    .style(theme::chip(look.accent.is_none()))
                    .on_press(Msg::Custom(Do::LookAccent(None))),
            )
            .extend(swatches(look.accent, |c| {
                Msg::Custom(Do::LookAccent(Some(c)))
            }))
            .push(
                text_input("#2447e0", typed)
                    .on_input(|t| Msg::Custom(Do::LookHex(t)))
                    .size(14)
                    .padding([8, 12])
                    .width(100)
                    .style(theme::boxed_input),
            );
        let wall = look.wallpaper;
        let mut walls = Row::new().spacing(6).align_y(Vertical::Center).push(choice(
            "Like the rest",
            wall.is_none(),
            None,
        ));
        for (w, name) in Wallpaper::ALL {
            // Without a picture there would be nothing to show.
            if w != Wallpaper::Picture || look.picture.is_some() {
                walls = walls.push(choice(name, wall == Some(w), Some(w)));
            }
        }
        walls = walls
            .push(flat(text("Choose a picture…").size(14)).on_press(Msg::Custom(Do::LookFile)));
        let head = row![
            text("Look of this chat")
                .size(15)
                .font(super::view::BOLD)
                .width(Fill),
            flat(text("Reset").size(13)).on_press(Msg::Custom(Do::LookReset)),
            tool(Icon::Close, "Close", Msg::Custom(Do::Look(None)))
        ]
        .align_y(Vertical::Center);
        container(
            column![
                head,
                setting("Colour", colors),
                setting("Background", walls),
                small("Only you see this.")
            ]
            .spacing(12),
        )
        .padding(iced::padding::all(18).top(10))
        .width(Fill)
        .style(theme::card)
        .into()
    }

    /// The folders behind the fixed filters.
    pub(crate) fn folder_chips<'a>(&'a self, mut chips: Row<'a, Msg>) -> El<'a> {
        for (i, f) in self.own.folders.iter().enumerate() {
            let unread = self
                .chats
                .iter()
                .filter(|c| c.unread > 0 && !c.muted && f.chats.contains(&c.jid))
                .count();
            let on = self.filter == Filter::Folder(i);
            let mut label = row![text(&f.name).size(13)]
                .spacing(6)
                .align_y(Vertical::Center);
            if unread > 0 {
                label = label.push(
                    container(text(unread).size(11).font(super::view::BOLD))
                        .padding([0, 6])
                        .style(theme::badge),
                );
            }
            chips = chips.push(
                iced::widget::mouse_area(
                    button(label)
                        .padding([5, 12])
                        .style(theme::chip(on))
                        .on_press(Msg::Filter(Filter::Folder(i))),
                )
                .on_right_press(Msg::Custom(Do::Folder(Some(i), None))),
            );
        }
        chips = chips.push(
            button(icon(Icon::Plus, 15.0, super::view::faint))
                .padding([6, 9])
                .style(theme::chip(false))
                .on_press(Msg::Custom(Do::Folder(None, None))),
        );
        let mut out = column![chips.wrap().vertical_spacing(6)].spacing(8);
        if let Some(e) = &self.folder_edit {
            out = out.push(folder_editor(e));
        }
        out.into()
    }
}

const FOLDER: &str = "folder";

fn folder_editor(e: &FolderEdit) -> El<'_> {
    let ready = !clean(&e.name).is_empty();
    let mut actions = row![
        button(text("Save").size(13))
            .padding([6, 14])
            .style(theme::solid)
            .on_press_maybe(ready.then_some(Msg::Custom(Do::FolderSave))),
        flat(text("Cancel").size(13)).on_press(Msg::Custom(Do::FolderCancel))
    ]
    .spacing(4);
    if e.at.is_some() {
        actions = actions.push(Space::new().width(Fill)).push(
            flat(text("Delete").size(13).style(text::danger))
                .on_press(Msg::Custom(Do::FolderDelete)),
        );
    }
    let what = if e.at.is_some() {
        "Rename or delete this folder. Its chats stay."
    } else {
        "Folders are only on this computer."
    };
    container(
        column![
            text_input("Name of the folder", &e.name)
                .id(FOLDER)
                .on_input(|t| Msg::Custom(Do::FolderName(t)))
                .on_submit(Msg::Custom(Do::FolderSave))
                .size(14)
                .padding([8, 12])
                .style(theme::boxed_input),
            small(what),
            actions
        ]
        .spacing(8),
    )
    .padding(10)
    .width(Fill)
    .style(theme::card)
    .into()
}

fn read_theme(path: &std::path::Path) -> anyhow::Result<Scheme> {
    use std::io::Read;
    let mut text = String::new();
    // No theme is larger; this keeps a wrong file from filling the memory.
    std::fs::File::open(path)?
        .take(64 * 1024)
        .read_to_string(&mut text)?;
    Scheme::from_file(&text)
}

/// Two small bubbles on the theme's background.
fn card<'a>(s: Scheme, on: bool, msg: Msg) -> El<'a> {
    let c = s.colors;
    let bubble = |w: u32, color| {
        container(Space::new())
            .width(w)
            .height(11)
            .style(theme::block(color, 5.5))
    };
    let chat = column![
        bubble(38, c[theme::THEIRS]),
        container(bubble(30, c[theme::MINE]))
            .width(Fill)
            .align_x(Horizontal::Right),
        container(Space::new())
            .width(20)
            .height(4)
            .style(theme::block(c[theme::ACCENT], 2.0)),
    ]
    .spacing(6);
    let list = Column::with_children((0..3).map(|_| {
        container(Space::new())
            .width(10)
            .height(10)
            .style(theme::block(c[theme::MUTED], 5.0))
            .into()
    }))
    .spacing(5);
    let sample = container(
        row![
            container(list)
                .padding(5)
                .height(Fill)
                .style(theme::block(c[theme::PANEL], 6.0)),
            container(chat).width(Fill)
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding(6)
    .width(104)
    .height(64)
    .style(theme::sample(c[theme::BACK], on));
    button(
        column![
            sample,
            container(line(s.name).size(12)).width(104).clip(true)
        ]
        .spacing(5),
    )
    .padding(0)
    .style(theme::plain)
    .on_press(msg)
    .into()
}

/// A slider over the colours it leads to.
fn bar<'a>(name: &'a str, i: usize, v: f32, stops: Vec<Color>, now: [f32; 3]) -> El<'a> {
    let track = container(
        container(Space::new())
            .width(Fill)
            .height(14)
            .style(theme::track(stops)),
    )
    .center_y(22)
    .width(Fill);
    let knob = slider(0.0..=1.0, v, move |v| Msg::Custom(Do::Slide(i, v)))
        .step(0.002_f32)
        .height(22)
        .on_release(Msg::Custom(Do::Slid))
        .style(theme::knob(theme::from_hsv(now)));
    row![
        small(name).size(14).width(90),
        stack![track, knob].width(Fill)
    ]
    .align_y(Vertical::Center)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_and_looks_survive_a_restart() {
        let mut own = Own {
            folders: vec![Folder {
                name: "Family = all".into(),
                chats: vec!["a@lid".into(), "b@g.us".into()],
            }],
            ..Default::default()
        };
        let look = Look {
            accent: prefs::color("#112233"),
            wallpaper: Some(Wallpaper::Picture),
            picture: Some("wallpaper-5".into()),
        };
        own.looks.insert("a@lid".into(), look.clone());
        assert_eq!(Own::parse(&own.text()), own);
        own.rename("a@lid", "1@s.whatsapp.net");
        assert_eq!(own.looks["1@s.whatsapp.net"], look);
        assert_eq!(own.folders[0].chats, ["b@g.us", "1@s.whatsapp.net"]);
        // The two addresses of one person do not end up twice.
        own.folders[0].chats.push("c@lid".into());
        own.rename("c@lid", "1@s.whatsapp.net");
        assert_eq!(own.folders[0].chats.len(), 2);
    }

    #[test]
    fn a_picture_name_cannot_leave_the_folder() {
        let own = Own::parse("look=a|||wallpaper-/../../x\nlook=|x\nnonsense\n");
        assert_eq!(own.looks["a"], Look::default());
        assert_eq!(own.looks.len(), 1);
    }
}

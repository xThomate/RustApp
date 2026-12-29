//! Light and dark colours and the few widget styles built on them.

use iced::theme::palette::{Extended, Pair};
use iced::theme::{Mode, Palette};
use iced::widget::{button, container, scrollable, slider, text_editor, text_input, toggler};
use iced::{Background, Border, Color, Theme, border, color};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    System,
    Light,
    #[default]
    Dark,
    /// Pure black, for OLED screens.
    Black,
    /// The colours in `Prefs::scheme`.
    Custom,
}

impl Choice {
    /// The ones that come without colours of their own.
    pub const BASIC: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::Black];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Black => "Black",
            Self::Custom => "Custom",
        }
    }

    pub fn from_name(s: &str) -> Self {
        Self::BASIC
            .into_iter()
            .chain([Self::Custom])
            .find(|c| c.name() == s)
            .unwrap_or_default()
    }

    /// The colours of a basic theme with the chosen accent.
    pub fn scheme(self, system: Mode, accent: Color) -> Scheme {
        let dark = match self {
            Self::System => system == Mode::Dark,
            Self::Light => false,
            Self::Dark | Self::Black | Self::Custom => true,
        };
        let c = match (dark, self) {
            (true, Self::Black) => [0x000000, 0x000000, 0x141518, 0xf1f2f4, 0x9a9ea7, 0x1c1d21],
            (true, _) => [0x0f1013, 0x0f1013, 0x1b1d21, 0xf1f2f4, 0x9a9ea7, 0x23252a],
            _ => [0xffffff, 0xffffff, 0xf4f5f7, 0x15171a, 0x666a73, 0xf0f1f3],
        };
        let [back, panel, field, text, muted, theirs] = c.map(rgb);
        Scheme {
            name: self.name().into(),
            colors: [back, panel, field, text, muted, theirs, accent, accent],
        }
    }
}

fn rgb(n: u32) -> Color {
    Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

/// Places in `Scheme::colors`.
pub const BACK: usize = 0;
pub const PANEL: usize = 1;
pub const FIELD: usize = 2;
pub const TEXT: usize = 3;
pub const MUTED: usize = 4;
pub const THEIRS: usize = 5;
pub const MINE: usize = 6;
pub const ACCENT: usize = 7;

/// How each colour is called on screen and in a theme file.
pub const SLOTS: [(&str, &str); 8] = [
    ("Background", "background"),
    ("Chat list", "list"),
    ("Menus and fields", "surface"),
    ("Text", "text"),
    ("Faint text", "faint"),
    ("Their bubbles", "theirs"),
    ("Your bubbles", "yours"),
    ("Buttons and links", "accent"),
];

/// A complete set of colours. Everything else is worked out from them.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub name: String,
    pub colors: [Color; SLOTS.len()],
}

const PRESETS: [(&str, [u32; SLOTS.len()]); 9] = [
    (
        "Classic green",
        [
            0x0b141a, 0x111b21, 0x202c33, 0xe9edef, 0x8d9ba4, 0x202c33, 0x005c4b, 0x00a884,
        ],
    ),
    (
        "Catppuccin Mocha",
        [
            0x1e1e2e, 0x181825, 0x2a2b3c, 0xcdd6f4, 0xa6adc8, 0x313244, 0xcba6f7, 0xcba6f7,
        ],
    ),
    (
        "Catppuccin Latte",
        [
            0xeff1f5, 0xe6e9ef, 0xe6e9ef, 0x4c4f69, 0x6c6f85, 0xdce0e8, 0x8839ef, 0x8839ef,
        ],
    ),
    (
        "Nord",
        [
            0x2e3440, 0x292e39, 0x3b4252, 0xeceff4, 0xa9b3c6, 0x3b4252, 0x5e81ac, 0x88c0d0,
        ],
    ),
    (
        "Gruvbox",
        [
            0x282828, 0x1d2021, 0x3c3836, 0xebdbb2, 0xa89984, 0x3c3836, 0xd65d0e, 0xfabd2f,
        ],
    ),
    (
        "Dracula",
        [
            0x282a36, 0x21222c, 0x343746, 0xf8f8f2, 0xa0a8cf, 0x44475a, 0xbd93f9, 0xff79c6,
        ],
    ),
    (
        "Tokyo Night",
        [
            0x1a1b26, 0x16161e, 0x24283b, 0xc0caf5, 0x9aa5ce, 0x292e42, 0x3d59a1, 0x7aa2f7,
        ],
    ),
    (
        "Rosé Pine",
        [
            0x191724, 0x1f1d2e, 0x26233a, 0xe0def4, 0x9893b3, 0x2a273f, 0xc4a7e7, 0xebbcba,
        ],
    ),
    (
        "Solarized Light",
        [
            0xfdf6e3, 0xf5eed9, 0xeee8d5, 0x073642, 0x586e75, 0xeee8d5, 0x268bd2, 0x268bd2,
        ],
    ),
];

pub fn presets() -> impl Iterator<Item = Scheme> {
    PRESETS.iter().map(|(name, c)| Scheme {
        name: (*name).into(),
        colors: c.map(rgb),
    })
}

/// Longest name of a theme or folder.
pub const NAME: usize = 30;

/// A name that can be stored on one line, between separators.
pub fn clean(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '|')
        .take(NAME)
        .collect();
    name.trim().to_owned()
}

impl Scheme {
    /// One line for the settings.
    pub fn line(&self) -> String {
        let colors = self.colors.map(super::prefs::hex).join("|");
        format!("{}|{colors}", clean(&self.name))
    }

    pub fn from_line(s: &str) -> Option<Self> {
        let mut parts = s.split('|');
        let name = clean(parts.next()?);
        let colors: Vec<Color> = parts.map(super::prefs::color).collect::<Option<_>>()?;
        Some(Self {
            colors: colors.try_into().ok()?,
            name,
        })
        .filter(|s| !s.name.is_empty())
    }

    /// The text of a theme file, meant to be read and edited by people too.
    pub fn file(&self) -> String {
        let mut out = format!("# RustApp theme\nname = {}\n", clean(&self.name));
        for ((_, key), c) in SLOTS.iter().zip(self.colors) {
            out += &format!("{key} = {}\n", super::prefs::hex(c));
        }
        out
    }

    pub fn from_file(s: &str) -> anyhow::Result<Self> {
        let get = |key: &str| {
            s.lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .filter_map(|l| l.split_once('='))
                .find(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim())
        };
        let mut colors = [Color::BLACK; SLOTS.len()];
        for ((_, key), c) in SLOTS.iter().zip(&mut colors) {
            let Some(v) = get(key) else {
                anyhow::bail!("this is not a RustApp theme: \"{key}\" is missing");
            };
            let Some(v) = super::prefs::color(v) else {
                anyhow::bail!("\"{key}\" is not a colour like #2447e0");
            };
            *c = v;
        }
        let name = clean(get("name").unwrap_or_default());
        Ok(Self {
            name: if name.is_empty() {
                "Imported".into()
            } else {
                name
            },
            colors,
        })
    }

    pub fn set_accent(&mut self, c: Color) {
        self.colors[MINE] = c;
        self.colors[ACCENT] = c;
    }

    /// Which text would be hard to read, if any.
    pub fn hard_to_read(&self) -> Option<&'static str> {
        let c = &self.colors;
        let low = |a: usize, b: usize, min| c[a].relative_contrast(c[b]) < min;
        if low(TEXT, BACK, 4.5) {
            Some("Text is hard to read on the background.")
        } else if low(TEXT, PANEL, 4.5) {
            Some("Text is hard to read in the chat list.")
        } else if low(TEXT, FIELD, 4.5) {
            Some("Text is hard to read in menus and fields.")
        } else if low(TEXT, THEIRS, 4.5) {
            Some("Text is hard to read in their bubbles.")
        } else if low(MUTED, BACK, 3.0) || low(MUTED, PANEL, 3.0) || low(MUTED, FIELD, 3.0) {
            Some("Faint text is hard to read.")
        } else {
            None
        }
    }
}

/// Hue, saturation and brightness, each from 0 to 1.
pub fn hsv(c: Color) -> [f32; 3] {
    let max = c.r.max(c.g).max(c.b);
    let d = max - c.r.min(c.g).min(c.b);
    let hue = if d == 0.0 {
        0.0
    } else if max == c.r {
        ((c.g - c.b) / d).rem_euclid(6.0)
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    [hue / 6.0, if max == 0.0 { 0.0 } else { d / max }, max]
}

pub fn from_hsv([h, s, v]: [f32; 3]) -> Color {
    let part = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        (v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)).clamp(0.0, 1.0)
    };
    // Rounded like a saved colour, so nothing shifts at the next start.
    let [r, g, b] = [5.0, 3.0, 1.0].map(|n| (part(n) * 255.0).round() as u8);
    Color::from_rgb8(r, g, b)
}

/// Ready-made accent colours. Any other can be typed in.
pub const ACCENTS: [(&str, Color); 8] = [
    ("Blue", color!(0x2447e0)),
    ("Green", color!(0x0b7a50)),
    ("Teal", color!(0x0b7285)),
    ("Purple", color!(0x7038d8)),
    ("Pink", color!(0xc22565)),
    ("Red", color!(0xbf3029)),
    ("Orange", color!(0xb0490c)),
    ("Graphite", color!(0x4a4f5a)),
];

fn mix(a: Color, b: Color, k: f32) -> Color {
    let m = |x: f32, y: f32| x + (y - x) * k;
    Color::from_rgb(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// The accent moved towards the text colour until it can be read on `on`.
fn readable(accent: Color, text: Color, on: Color) -> Color {
    (0..=10)
        .map(|i| mix(accent, text, i as f32 / 10.0))
        .find(|c| c.relative_contrast(on) >= 4.6)
        .unwrap_or(text)
}

/// The colours that iced has no name for go into slots of its extended palette
/// which nothing else here uses; `extra` reads them back.
pub fn build(s: &Scheme) -> Theme {
    let [back, panel, field, ink, muted, theirs, mine, accent] = s.colors;
    let dark = Color::WHITE.relative_contrast(back) > Color::BLACK.relative_contrast(back);
    let pick = |d, l| if dark { d } else { l };
    // The link colour has to work on bubbles and on the page.
    let link = readable(readable(accent, ink, theirs), ink, back);
    let palette = Palette {
        background: back,
        text: ink,
        primary: link,
        // There is no other slot for it: filled areas use this one as it is.
        success: accent,
        warning: pick(color!(0xe0a458), color!(0x9a5b00)),
        danger: pick(color!(0xf47f78), color!(0xc2352d)),
    };
    // Steps are harder to see on pure black.
    let step = if back == Color::BLACK { 1.4 } else { 1.0 };
    Theme::custom_with_fn(s.name.clone(), palette, |p| {
        let mut e = Extended::generate(p);
        let pair = |color| Pair { color, text: ink };
        e.background.weakest = pair(panel);
        e.background.weaker = pair(field);
        e.background.weak = pair(theirs);
        e.background.neutral = pair(mix(panel, ink, 0.036 * step));
        e.background.strong = pair(mix(panel, ink, 0.082 * step));
        e.secondary.base = pair(muted);
        e.secondary.weak = pair(mix(back, ink, 0.08 * step));
        e.success.strong = pair(mine);
        e.success.weak = pair(pick(color!(0x34c27b), color!(0x1f9d63)));
        e.is_dark = dark;
        e
    })
}

/// The main button and other filled areas.
pub fn accent(t: &Theme) -> Color {
    t.palette().success
}

/// Sent bubbles.
fn mine_color(t: &Theme) -> Color {
    t.extended_palette().success.strong.color
}

/// Text on a filled area: white unless that would be hard to read.
fn text_on(a: Color) -> Color {
    let dark = color!(0x101114);
    if Color::WHITE.relative_contrast(a) >= 3.6
        || Color::WHITE.relative_contrast(a) > dark.relative_contrast(a)
    {
        Color::WHITE
    } else {
        dark
    }
}

pub fn on_accent(t: &Theme) -> Color {
    text_on(accent(t))
}

/// Behind the chat list.
pub fn panel(t: &Theme) -> container::Style {
    container::Style::default().background(t.extended_palette().background.weakest.color)
}

/// Behind the messages.
pub fn backdrop(gradient: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| {
        if !gradient {
            return container::Style::default();
        }
        let base = t.palette().background;
        let k = if is_dark(t) { 0.30 } else { 0.16 };
        let g = iced::gradient::Linear::new(iced::Radians(2.6))
            .add_stop(0.0, mix(base, accent(t), k))
            .add_stop(0.6, base)
            .add_stop(1.0, mix(base, accent(t), k * 0.5));
        container::Style::default().background(iced::Background::Gradient(g.into()))
    }
}

/// Covers part of a background picture, so text on it stays readable.
pub fn veil(percent: u16) -> impl Fn(&Theme) -> container::Style {
    move |t| {
        let mut c = t.palette().background;
        c.a = f32::from(percent) / 100.0;
        container::Style::default().background(c)
    }
}

/// Behind a photo or a dialog that covers everything.
pub fn shade(strength: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        container::Style::default().background(Color {
            a: strength,
            ..Color::BLACK
        })
    }
}

/// One bar of a voice message.
pub fn beat(mine: bool, played: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style {
        background: Some(
            if played {
                ink(t, mine)
            } else {
                tint(t, mine, 0.35)
            }
            .into(),
        ),
        border: border::rounded(2),
        ..Default::default()
    }
}

/// Sample of a colour that can be chosen.
pub fn swatch(c: Color, on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| button::Style {
        background: Some(c.into()),
        border: Border {
            radius: 17.0.into(),
            width: if on || status == button::Status::Hovered {
                3.0
            } else {
                0.0
            },
            color: if on { t.palette().text } else { extra(t).muted },
        },
        ..Default::default()
    }
}

/// Colours the generated palette has no good slot for.
#[derive(Clone, Copy)]
pub struct Extra {
    pub theirs: Color,
    pub field: Color,
    pub muted: Color,
    pub line: Color,
    pub hover: Color,
    pub selected: Color,
    pub online: Color,
}

pub fn extra(theme: &Theme) -> Extra {
    let p = theme.extended_palette();
    Extra {
        theirs: p.background.weak.color,
        field: p.background.weaker.color,
        muted: p.secondary.base.color,
        line: p.secondary.weak.color,
        hover: p.background.neutral.color,
        selected: p.background.strong.color,
        online: p.success.weak.color,
    }
}

/// Text on a bubble.
pub fn ink(t: &Theme, mine: bool) -> Color {
    if mine {
        text_on(mine_color(t))
    } else {
        t.palette().text
    }
}

/// Secondary text on a bubble.
pub fn soft(t: &Theme, mine: bool) -> Color {
    if mine {
        mix(mine_color(t), ink(t, true), 0.8)
    } else {
        extra(t).muted
    }
}

pub fn is_dark(t: &Theme) -> bool {
    t.extended_palette().is_dark
}

pub fn fill(pick: fn(Extra) -> Color) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style::default().background(pick(extra(t)))
}

/// Fully rounded, except that the last bubble of a group points at its sender.
pub fn bubble(
    mine: bool,
    last: bool,
    highlight: bool,
    corner: u16,
) -> impl Fn(&Theme) -> container::Style {
    move |t| {
        let round = border::radius(f32::from(corner));
        let tail = f32::from(corner.min(6));
        container::Style {
            background: Some(if mine { mine_color(t) } else { extra(t).theirs }.into()),
            text_color: Some(ink(t, mine)),
            border: Border {
                radius: match (last, mine) {
                    (false, _) => round,
                    (true, true) => round.bottom_right(tail),
                    (true, false) => round.bottom_left(tail),
                },
                width: if highlight { 2.0 } else { 0.0 },
                color: if mine {
                    t.palette().text
                } else {
                    t.palette().primary
                },
            },
            ..Default::default()
        }
    }
}

fn tint(t: &Theme, mine: bool, alpha: f32) -> Color {
    let mut c = ink(t, mine);
    c.a = alpha;
    c
}

/// A block inside a bubble: quotes and the track of a poll bar.
pub fn inset(mine: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style {
        background: Some(tint(t, mine, if mine { 0.16 } else { 0.08 }).into()),
        border: border::rounded(10),
        ..Default::default()
    }
}

/// The filled part of a poll bar.
pub fn bar(mine: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style {
        background: Some(
            if mine {
                ink(t, true)
            } else {
                t.palette().primary
            }
            .into(),
        ),
        border: border::rounded(3),
        ..Default::default()
    }
}

/// Round or square selection mark of a poll option.
pub fn mark(mine: bool, on: bool, single: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| {
        let strong = if mine {
            ink(t, true)
        } else {
            t.palette().primary
        };
        container::Style {
            background: on.then(|| strong.into()),
            border: Border {
                radius: if single { 10.0 } else { 5.0 }.into(),
                width: 1.5,
                color: if on { strong } else { soft(t, mine) },
            },
            ..Default::default()
        }
    }
}

/// Floating panel, such as a menu.
pub fn card(t: &Theme) -> container::Style {
    let e = extra(t);
    container::Style {
        background: Some(e.field.into()),
        border: Border {
            radius: 18.0.into(),
            width: 1.0,
            color: e.line,
        },
        ..Default::default()
    }
}

pub fn badge(t: &Theme) -> container::Style {
    container::Style {
        background: Some(accent(t).into()),
        text_color: Some(on_accent(t)),
        border: border::rounded(10),
        ..Default::default()
    }
}

pub fn dot(t: &Theme) -> container::Style {
    container::Style {
        background: Some(extra(t).online.into()),
        border: border::rounded(5),
        ..Default::default()
    }
}

/// Red light of a running recording.
pub fn live(t: &Theme) -> container::Style {
    container::Style {
        background: Some(t.palette().danger.into()),
        ..dot(t)
    }
}

/// Round button lying over the messages.
pub fn floating(t: &Theme, status: button::Status) -> button::Style {
    let e = extra(t);
    button::Style {
        background: lerp(status, Some(e.field), e.selected),
        border: Border {
            radius: 22.0.into(),
            width: 1.0,
            color: e.selected,
        },
        ..ghost(t, status)
    }
}

fn lerp(status: button::Status, rest: Option<Color>, hover: Color) -> Option<Background> {
    match status {
        button::Status::Hovered | button::Status::Pressed => Some(hover.into()),
        _ => rest.map(Into::into),
    }
}

/// Row in a list: flat until hovered or selected.
pub fn row(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| {
        let e = extra(t);
        button::Style {
            background: if selected {
                Some(e.selected.into())
            } else {
                lerp(status, None, e.hover)
            },
            text_color: t.palette().text,
            border: border::rounded(12),
            ..Default::default()
        }
    }
}

/// Text or icon button with no frame; works on any background.
pub fn ghost(t: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: lerp(status, None, tint(t, false, 0.08)),
        text_color: t.palette().text,
        border: border::rounded(20),
        ..Default::default()
    }
}

/// Small pill that can be switched on, like a filter.
pub fn chip(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| {
        let e = extra(t);
        button::Style {
            background: if on {
                Some(t.palette().text.into())
            } else {
                let over = mix(e.selected, t.palette().text, 0.08);
                lerp(status, Some(e.selected), over)
            },
            text_color: if on { t.palette().background } else { e.muted },
            border: border::rounded(16),
            ..Default::default()
        }
    }
}

pub fn solid(t: &Theme, status: button::Status) -> button::Style {
    let e = extra(t);
    let (background, text_color) = match status {
        button::Status::Disabled => (e.selected, e.muted),
        button::Status::Hovered => (mix(accent(t), on_accent(t), 0.12), on_accent(t)),
        _ => (accent(t), on_accent(t)),
    };
    button::Style {
        background: Some(background.into()),
        text_color,
        border: border::rounded(24),
        ..Default::default()
    }
}

/// Green button that accepts a call.
pub fn accept(t: &Theme, status: button::Status) -> button::Style {
    let mut c = color!(0x1b8a4f);
    if status == button::Status::Hovered {
        c = color!(0x239d5c);
    }
    button::Style {
        background: Some(c.into()),
        text_color: Color::WHITE,
        ..solid(t, status)
    }
}

/// Button with no look of its own, for wrapping a whole bubble part.
pub fn plain(t: &Theme, _: button::Status) -> button::Style {
    button::Style {
        text_color: t.palette().text,
        ..Default::default()
    }
}

pub fn danger(t: &Theme, status: button::Status) -> button::Style {
    let mut c = t.palette().danger;
    if status == button::Status::Hovered {
        c.a = 0.88;
    }
    button::Style {
        background: Some(c.into()),
        text_color: if is_dark(t) {
            color!(0x2a0705)
        } else {
            Color::WHITE
        },
        border: border::rounded(20),
        ..Default::default()
    }
}

/// Rounded box behind an input that itself has no frame.
pub fn field(t: &Theme) -> container::Style {
    container::Style {
        background: Some(extra(t).field.into()),
        border: border::rounded(30),
        ..Default::default()
    }
}

fn selection(t: &Theme) -> Color {
    let mut c = t.palette().primary;
    c.a = 0.35;
    c
}

pub fn bare_input(t: &Theme, _: text_input::Status) -> text_input::Style {
    let e = extra(t);
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: e.muted,
        placeholder: e.muted,
        value: t.palette().text,
        selection: selection(t),
    }
}

/// An input with its own background and a ring while it has focus.
pub fn boxed_input(t: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: extra(t).selected.into(),
        border: Border {
            radius: 12.0.into(),
            width: if focused { 1.5 } else { 0.0 },
            color: t.palette().primary,
        },
        ..bare_input(t, status)
    }
}

pub fn bare_editor(t: &Theme, _: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        placeholder: extra(t).muted,
        value: t.palette().text,
        selection: selection(t),
    }
}

pub fn scroll(t: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(t, status);
    let alpha = match status {
        scrollable::Status::Active { .. } => 0.16,
        _ => 0.32,
    };
    style.vertical_rail.background = None;
    style.vertical_rail.border = Border::default();
    style.vertical_rail.scroller.background = tint(t, false, alpha).into();
    style.vertical_rail.scroller.border = border::rounded(3);
    style
}

fn slot(jid: &str) -> usize {
    jid.bytes()
        .fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into()))
        % 6
}

/// Circle behind the initials when there is no picture. The colour depends
/// only on the chat, so it stays the same between runs.
pub fn avatar(jid: &str) -> impl Fn(&Theme) -> container::Style + use<> {
    const COLORS: [Color; 6] = [
        color!(0x2f6f9f),
        color!(0x8a4f7d),
        color!(0x3f7d4e),
        color!(0x9a5a2c),
        color!(0x5a5fa8),
        color!(0xa1483f),
    ];
    let c = COLORS[slot(jid)];
    move |_| container::Style {
        background: Some(c.into()),
        text_color: Some(Color::WHITE),
        border: border::rounded(40),
        ..Default::default()
    }
}

/// The same person's colour, readable as text in a bubble.
pub fn name(t: &Theme, jid: &str) -> Color {
    const LIGHT: [Color; 6] = [
        color!(0x1f6391),
        color!(0x8a3f78),
        color!(0x2c7040),
        color!(0x8c4c1f),
        color!(0x4c51a3),
        color!(0xa03a30),
    ];
    const DARK: [Color; 6] = [
        color!(0x7cc0ec),
        color!(0xe29ad2),
        color!(0x86d39a),
        color!(0xe9ab7b),
        color!(0xaeb3f7),
        color!(0xf29b92),
    ];
    (if is_dark(t) { DARK } else { LIGHT })[slot(jid)]
}

/// A plain filled block, for samples of colours.
pub fn block(c: Color, round: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(c.into()),
        border: border::rounded(round),
        ..Default::default()
    }
}

/// Frame around things that belong together.
pub fn outline(t: &Theme) -> container::Style {
    let e = extra(t);
    container::Style {
        background: Some(t.palette().background.into()),
        border: Border {
            radius: 14.0.into(),
            width: 1.0,
            color: e.selected,
        },
        ..Default::default()
    }
}

/// Miniature of a theme that can be chosen.
pub fn sample(back: Color, on: bool) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style {
        background: Some(back.into()),
        border: Border {
            radius: 12.0.into(),
            width: if on { 2.5 } else { 1.0 },
            color: if on {
                t.palette().primary
            } else {
                extra(t).selected
            },
        },
        ..Default::default()
    }
}

/// Track of a colour slider, from the first colour to the last.
pub fn track(stops: Vec<Color>) -> impl Fn(&Theme) -> container::Style {
    move |t| {
        let mut g = iced::gradient::Linear::new(iced::Degrees(90.0));
        let last = (stops.len() - 1).max(1) as f32;
        for (i, c) in stops.iter().enumerate() {
            g = g.add_stop(i as f32 / last, *c);
        }
        container::Style {
            background: Some(Background::Gradient(g.into())),
            border: Border {
                radius: 8.0.into(),
                width: 1.0,
                color: extra(t).selected,
            },
            ..Default::default()
        }
    }
}

/// A switch that can also be seen while it is off.
pub fn toggle(t: &Theme, status: toggler::Status) -> toggler::Style {
    let on = match status {
        toggler::Status::Active { is_toggled }
        | toggler::Status::Hovered { is_toggled }
        | toggler::Status::Disabled { is_toggled } => is_toggled,
    };
    let e = extra(t);
    let track = if on {
        accent(t)
    } else {
        mix(e.field, t.palette().text, 0.25)
    };
    toggler::Style {
        background: track.into(),
        foreground: if on { on_accent(t) } else { e.field }.into(),
        ..toggler::default(t, status)
    }
}

/// Only the handle: the track is drawn below.
pub fn knob(c: Color) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_, _| slider::Style {
        rail: slider::Rail {
            backgrounds: (Color::TRANSPARENT.into(), Color::TRANSPARENT.into()),
            width: 1.0,
            border: Border::default(),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 10.0 },
            background: c.into(),
            border_width: 3.0,
            border_color: Color::WHITE,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_accent_stays_readable() {
        let odd = [
            Color::BLACK,
            Color::WHITE,
            color!(0xffe600),
            color!(0x00ff66),
        ];
        for a in ACCENTS.iter().map(|a| a.1).chain(odd) {
            let basic = [Choice::Light, Choice::Dark, Choice::Black];
            for s in basic
                .map(|c| c.scheme(Mode::None, a))
                .into_iter()
                .chain(presets())
            {
                let t = build(&s);
                assert!(on_accent(&t).relative_contrast(accent(&t)) >= 3.6, "{s:?}");
                assert!(ink(&t, true).relative_contrast(mine_color(&t)) >= 3.6);
                for back in [t.palette().background, extra(&t).theirs] {
                    let c = t.palette().primary.relative_contrast(back);
                    assert!(c >= 4.4, "{s:?} {c}");
                }
            }
        }
    }

    #[test]
    fn ready_made_themes_are_readable_and_named_once() {
        let mut names = std::collections::HashSet::new();
        for s in presets() {
            assert_eq!(s.hard_to_read(), None, "{}", s.name);
            assert_eq!(Scheme::from_line(&s.line()).as_ref(), Some(&s));
            assert_eq!(Scheme::from_file(&s.file()).unwrap(), s);
            assert!(names.insert(s.name));
        }
        let mut s = presets().next().unwrap();
        s.colors[TEXT] = s.colors[BACK];
        assert!(s.hard_to_read().is_some());
    }

    #[test]
    fn damaged_theme_files_are_refused() {
        let good = presets().next().unwrap().file();
        assert!(Scheme::from_file("").is_err());
        assert!(Scheme::from_file(&good.replace("yours", "nobody")).is_err());
        assert!(Scheme::from_file(&good.replace("#005c4b", "green")).is_err());
        let odd = good.replace("name = Classic green", "name = a|b\u{7}");
        assert_eq!(Scheme::from_file(&odd).unwrap().name, "ab");
        assert_eq!(Scheme::from_line("x|#000000"), None);
    }

    #[test]
    fn hue_and_back() {
        let c = presets()
            .flat_map(|s| s.colors)
            .chain([Color::BLACK, Color::WHITE]);
        for c in c {
            assert_eq!(from_hsv(hsv(c)).into_rgba8(), c.into_rgba8());
        }
    }
}

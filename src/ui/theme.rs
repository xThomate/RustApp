//! Light and dark colours and the few widget styles built on them.

use iced::theme::{Mode, Palette};
use iced::widget::{button, container, scrollable, text_editor, text_input};
use iced::{Background, Border, Color, Theme, border, color};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    System,
    Light,
    #[default]
    Dark,
    /// Pure black, for OLED screens.
    Black,
}

impl Choice {
    pub const ALL: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::Black];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Black => "Black",
        }
    }

    pub fn from_name(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.name() == s)
            .unwrap_or_default()
    }

    pub fn is_dark(self, system: Mode) -> bool {
        match self {
            Self::System => system == Mode::Dark,
            Self::Light => false,
            Self::Dark | Self::Black => true,
        }
    }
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

pub fn build(dark: bool, black: bool, accent: Color) -> Theme {
    let (background, text, bubble) = match (dark, black) {
        (true, true) => (Color::BLACK, color!(0xf1f2f4), color!(0x1c1d21)),
        (true, _) => (color!(0x0f1013), color!(0xf1f2f4), color!(0x23252a)),
        _ => (Color::WHITE, color!(0x15171a), color!(0xf0f1f3)),
    };
    let palette = Palette {
        background,
        text,
        primary: readable(accent, text, bubble),
        // There is no other slot for it: filled areas use this one as it is.
        success: accent,
        warning: if dark {
            color!(0xe0a458)
        } else {
            color!(0x9a5b00)
        },
        danger: if dark {
            color!(0xf47f78)
        } else {
            color!(0xc2352d)
        },
    };
    Theme::custom(if dark { "Dark" } else { "Light" }.to_string(), palette)
}

/// Sent bubbles and the main button.
pub fn accent(t: &Theme) -> Color {
    t.palette().success
}

/// Text on the accent colour: white unless that would be hard to read.
pub fn on_accent(t: &Theme) -> Color {
    let dark = color!(0x101114);
    let a = accent(t);
    if Color::WHITE.relative_contrast(a) >= 3.6
        || Color::WHITE.relative_contrast(a) > dark.relative_contrast(a)
    {
        Color::WHITE
    } else {
        dark
    }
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
    if theme.palette().background == Color::BLACK {
        Extra {
            theirs: color!(0x1c1d21),
            field: color!(0x141518),
            muted: color!(0x9a9ea7),
            line: color!(0x1c1d21),
            hover: color!(0x101114),
            selected: color!(0x1b1c20),
            online: color!(0x34c27b),
        }
    } else if is_dark(theme) {
        Extra {
            theirs: color!(0x23252a),
            field: color!(0x1b1d21),
            muted: color!(0x9a9ea7),
            line: color!(0x212328),
            hover: color!(0x17191c),
            selected: color!(0x212329),
            online: color!(0x34c27b),
        }
    } else {
        Extra {
            theirs: color!(0xf0f1f3),
            field: color!(0xf4f5f7),
            muted: color!(0x666a73),
            line: color!(0xe8eaed),
            hover: color!(0xf6f7f8),
            selected: color!(0xeceef1),
            online: color!(0x1f9d63),
        }
    }
}

/// Text on a bubble.
pub fn ink(t: &Theme, mine: bool) -> Color {
    if mine { on_accent(t) } else { t.palette().text }
}

/// Secondary text on a bubble.
pub fn soft(t: &Theme, mine: bool) -> Color {
    if mine {
        mix(accent(t), on_accent(t), 0.8)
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
            background: Some(if mine { accent(t) } else { extra(t).theirs }.into()),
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
                on_accent(t)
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
            on_accent(t)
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
            for (dark, black) in [(false, false), (true, false), (true, true)] {
                let t = build(dark, black, a);
                let on = on_accent(&t).relative_contrast(accent(&t));
                assert!(on >= 3.6, "{a:?} {on}");
                let e = extra(&t);
                for back in [t.palette().background, e.theirs] {
                    let c = t.palette().primary.relative_contrast(back);
                    assert!(c >= 4.4, "{a:?} {c}");
                }
            }
        }
    }
}

//! Everything the user can adjust, kept as `key=value` lines.

use super::theme::{self, Choice, Scheme};
use iced::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wallpaper {
    Plain,
    Gradient,
    Picture,
}

impl Wallpaper {
    pub const ALL: [(Self, &str); 3] = [
        (Self::Plain, "Plain"),
        (Self::Gradient, "Gradient"),
        (Self::Picture, "Picture"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|w| w.0 == self).map_or("", |w| w.1)
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|w| w.1 == s).map(|w| w.0)
    }
}

/// How many recently used emoji are offered first.
const RECENT: usize = 24;

#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub theme: Choice,
    /// The colours of `Choice::Custom`.
    pub scheme: Scheme,
    /// Themes the user made or imported.
    pub saved: Vec<Scheme>,
    pub accent: Color,
    pub wallpaper: Wallpaper,
    /// How much of the background picture is covered, in percent.
    pub dim: u16,
    /// Size of message text.
    pub text: u16,
    /// Size of the whole interface, in percent.
    pub zoom: u16,
    /// Roundness of the bubbles.
    pub corner: u16,
    pub sidebar: u16,
    pub compact: bool,
    pub enter_sends: bool,
    pub notifications: bool,
    pub previews: bool,
    pub receipts: bool,
    pub typing: bool,
    pub online: bool,
    /// Closing the window leaves the program in the tray.
    pub background: bool,
    pub emoji: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Choice::Dark,
            scheme: Choice::Dark.scheme(Default::default(), theme::ACCENTS[0].1),
            saved: Vec::new(),
            accent: theme::ACCENTS[0].1,
            wallpaper: Wallpaper::Plain,
            dim: 60,
            text: 16,
            zoom: 100,
            corner: 22,
            sidebar: 340,
            compact: false,
            enter_sends: true,
            notifications: true,
            previews: true,
            receipts: true,
            typing: true,
            online: true,
            background: true,
            emoji: Vec::new(),
        }
    }
}

pub fn hex(c: Color) -> String {
    let [r, g, b, _] = c.into_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn color(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

impl Prefs {
    /// Unknown or damaged lines leave the default in place.
    pub fn parse(saved: &str) -> Self {
        let mut p = Self::default();
        for (key, v) in saved.lines().filter_map(|l| l.split_once('=')) {
            let on = v != "off";
            let number = |out: &mut u16, low: u16, high: u16| {
                if let Ok(n) = v.parse::<u16>() {
                    *out = n.clamp(low, high);
                }
            };
            match key {
                "appearance" => p.theme = Choice::from_name(v),
                // Version 0.1 wrote "theme=System" without being asked to, so
                // that value under the old name means nothing.
                "theme" if v != "System" => p.theme = Choice::from_name(v),
                "scheme" => p.scheme = Scheme::from_line(v).unwrap_or(p.scheme),
                "saved" => p.saved.extend(Scheme::from_line(v)),
                "accent" => p.accent = color(v).unwrap_or(p.accent),
                "wallpaper" => {
                    p.wallpaper = Wallpaper::from_name(v).unwrap_or(p.wallpaper);
                }
                "dim" => number(&mut p.dim, 30, 90),
                "text" => number(&mut p.text, 12, 28),
                "zoom" => number(&mut p.zoom, 70, 200),
                "corner" => number(&mut p.corner, 0, 24),
                "sidebar" => number(&mut p.sidebar, 240, 480),
                "compact" => p.compact = on,
                "enter_sends" => p.enter_sends = on,
                "notifications" => p.notifications = on,
                "previews" => p.previews = on,
                "receipts" => p.receipts = on,
                "typing" => p.typing = on,
                "online" => p.online = on,
                "background" => p.background = on,
                "emoji" => p.emoji = v.split_whitespace().map(Into::into).collect(),
                _ => {}
            }
        }
        p
    }

    pub fn text(&self) -> String {
        let onoff = |b| if b { "on" } else { "off" };
        [
            ("appearance", self.theme.name().to_owned()),
            ("accent", hex(self.accent)),
            ("wallpaper", self.wallpaper.name().to_owned()),
            ("dim", self.dim.to_string()),
            ("text", self.text.to_string()),
            ("zoom", self.zoom.to_string()),
            ("corner", self.corner.to_string()),
            ("sidebar", self.sidebar.to_string()),
            ("compact", onoff(self.compact).to_owned()),
            ("enter_sends", onoff(self.enter_sends).to_owned()),
            ("notifications", onoff(self.notifications).to_owned()),
            ("previews", onoff(self.previews).to_owned()),
            ("receipts", onoff(self.receipts).to_owned()),
            ("typing", onoff(self.typing).to_owned()),
            ("online", onoff(self.online).to_owned()),
            ("background", onoff(self.background).to_owned()),
            ("emoji", self.emoji.join(" ")),
        ]
        .into_iter()
        .chain([("scheme", self.scheme.line())])
        .chain(self.saved.iter().map(|s| ("saved", s.line())))
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect()
    }

    pub fn used_emoji(&mut self, e: &str) {
        self.emoji.retain(|x| x != e);
        self.emoji.insert(0, e.to_owned());
        self.emoji.truncate(RECENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_restart() {
        let mut p = Prefs {
            theme: Choice::Custom,
            scheme: theme::presets().nth(3).unwrap(),
            saved: theme::presets().take(2).collect(),
            accent: color("#0b7a50").unwrap(),
            wallpaper: Wallpaper::Picture,
            corner: 6,
            receipts: false,
            compact: true,
            ..Default::default()
        };
        p.used_emoji("🎉");
        p.used_emoji("❤️");
        p.used_emoji("🎉");
        assert_eq!(p.emoji, ["🎉", "❤️"]);
        assert_eq!(Prefs::parse(&p.text()), p);
    }

    #[test]
    fn damaged_settings_fall_back() {
        let p = Prefs::parse("zoom=9999\naccent=red\nwallpaper=?\ntext=\nnonsense\n");
        assert_eq!(p.zoom, 200);
        assert_eq!(
            p,
            Prefs {
                zoom: 200,
                ..Default::default()
            }
        );
    }

    #[test]
    fn old_automatic_theme_setting_becomes_dark() {
        assert!(Prefs::parse("theme=System\nnotifications=on\n").theme == Choice::Dark);
        assert!(Prefs::parse("theme=Light\n").theme == Choice::Light);
        assert!(Prefs::parse("appearance=System\n").theme == Choice::System);
    }
}

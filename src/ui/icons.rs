//! Line icons drawn on a 24 by 24 grid, coloured by the theme.

use iced::widget::svg::{self, Svg};
use iced::{Color, Theme};
use std::collections::HashMap;
use std::sync::LazyLock;

macro_rules! icons {
    ($($name:ident => $body:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon { $($name),* }
        const ALL: &[(Icon, &str)] = &[$((Icon::$name, $body)),*];
    };
}

icons! {
    Search => r#"<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4.5 4.5"/>"#,
    Settings => r#"<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.5"/><circle cx="8" cy="17" r="2.5"/>"#,
    Attach => r#"<path d="M20 11.5l-8 8a5 5 0 0 1-7-7l8.500-8.500a3.300 3.300 0 0 1 4.700 4.700l-8.300 8.300a1.700 1.700 0 0 1-2.400-2.400l7.500-7.500"/>"#,
    Poll => r#"<path d="M4 6h15M4 12h9M4 18h12"/>"#,
    Send => r#"<path d="M12 19V5.500M6 11.500l6-6 6 6"/>"#,
    Phone => r#"<path d="M5.500 4h3.300l1.700 4.200-2.200 1.500a11.500 11.500 0 0 0 6 6l1.500-2.200 4.200 1.700v3.300a1.700 1.700 0 0 1-1.800 1.700A15.500 15.500 0 0 1 3.800 5.800 1.700 1.700 0 0 1 5.500 4z"/>"#,
    HangUp => r#"<path d="M3 13.500c0-5 18-5 18 0v2.300l-4.800-.9v-2.600a13 13 0 0 0-8.400 0v2.600L3 15.800z"/>"#,
    Mic => r#"<rect x="9" y="3.500" width="6" height="11" rx="3"/><path d="M5.500 11.500a6.500 6.500 0 0 0 13 0M12 18v3"/>"#,
    MicOff => r#"<path d="M15 10V6.500a3 3 0 0 0-5.900-.8M9 9v2.500a3 3 0 0 0 4.800 2.400M5.500 11.500a6.500 6.500 0 0 0 10.700 5M18.500 11.500a6.500 6.500 0 0 1-.5 2.500M12 18v3M4 4l16 16"/>"#,
    Sticker => r#"<path d="M20 13V7a3 3 0 0 0-3-3H7a3 3 0 0 0-3 3v10a3 3 0 0 0 3 3h6zM20 13h-4a3 3 0 0 0-3 3v4M9 9.500v.1M15 9.500v.1"/>"#,
    Gif => r#"<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M10 10.200a2.200 2.200 0 1 0 0 3.600V12H8.700M12.800 9.500v5M15.500 14.500v-5h2.700M15.500 12.200h2.200"/>"#,
    Smile => r#"<circle cx="12" cy="12" r="8.500"/><path d="M8.300 14a4.300 4.300 0 0 0 7.400 0M9 9.500v.4M15 9.500v.4"/>"#,
    Forward => r#"<path d="M14 6l6 5.500L14 17v-3.500c-5 0-8 1.500-10 5 .5-6 4-9 10-9z"/>"#,
    Pause => r#"<path d="M8.500 6v12M15.500 6v12" stroke-width="2.600"/>"#,
    Next => r#"<path d="M4 12h15M13 6l6 6-6 6"/>"#,
    External => r#"<path d="M13 5h6v6M19 5l-8 8M10 6H5v13h13v-5"/>"#,
    Bell => r#"<path d="M6.500 16.500h11c-1.200-1.300-1.500-3-1.500-6a4 4 0 0 0-8 0c0 3-.3 4.700-1.500 6zM10.500 19.500h3"/>"#,
    Unread => r#"<path d="M4 5h16v11.500h-9L6.500 20v-3.500H4z"/><path d="M12 10.800v.1" stroke-width="3.500"/>"#,
    Plus => r#"<path d="M12 5v14M5 12h14"/>"#,
    More => r#"<path d="M5.500 12h.01M12 12h.01M18.500 12h.01" stroke-width="2.6"/>"#,
    Down => r#"<path d="M6 9.500l6 6 6-6"/>"#,
    Back => r#"<path d="M20 12H5M11 6l-6 6 6 6"/>"#,
    Close => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
    Check => r#"<path d="M5 12.500l4.500 4.500L19 7.500"/>"#,
    Checks => r#"<path d="M1.500 12.500L6 17l9-9.500M11.500 15.500L13 17l9-9.500"/>"#,
    Clock => r#"<circle cx="12" cy="12" r="8"/><path d="M12 7.500V12l3 2"/>"#,
    Alert => r#"<circle cx="12" cy="12" r="8.500"/><path d="M12 7.500v5.500M12 16.200v.1"/>"#,
    Pin => r#"<path d="M9 4h6l-1 6 3 3.500H7L10 10zM12 13.500V20"/>"#,
    Muted => r#"<path d="M6.500 16.500h11c-1.200-1.300-1.500-3-1.500-6a4 4 0 0 0-8 0c0 3-.3 4.700-1.500 6zM10.500 19.500h3M4 4l16 16"/>"#,
    Archive => r#"<path d="M4 5h16v4H4zM5.500 9v10h13V9M10 13h4"/>"#,
    Reply => r#"<path d="M10 6l-6 5.500L10 17v-3.500c5 0 8 1.500 10 5-.5-6-4-9-10-9z"/>"#,
    Copy => r#"<path d="M9 9h11v11H9zM5.500 15H4V4h11v1.500"/>"#,
    Edit => r#"<path d="M5 19l1-4L16 5l3 3L9 18z"/>"#,
    Trash => r#"<path d="M4.500 7h15M9.500 7V4.500h5V7M6.500 7l1 12.500h9l1-12.500"/>"#,
    Download => r#"<path d="M12 4v11M7 10.500l5 5 5-5M5 20h14"/>"#,
    Document => r#"<path d="M6 3.500h8l4.500 4.500v12.500H6zM14 3.500V8h4.500M9 13h6.500M9 16.500h4.500"/>"#,
    Play => r#"<path d="M8 5.500l10.500 6.500L8 18.500z"/>"#,
    Audio => r#"<path d="M4 10.500v3M8 7v10M12 4v16M16 8v8M20 10.500v3"/>"#,
    Photo => r#"<path d="M4 5h16v14H4zM4 16l5-5 4 4 2.500-2.500L20 17"/><circle cx="15.500" cy="9" r="1.200"/>"#,
    Chat => r#"<path d="M4 5h16v11.500h-9L6.500 20v-3.500H4z"/>"#,
    Folder => r#"<path d="M3.500 6h6l2 2.500h9V19h-17z"/>"#,
    Palette => r#"<path d="M12 3.500a8.500 8.500 0 1 0 0 17c1.500 0 2-1 1.500-2.200-.6-1.500.3-2.800 1.900-2.800h2.100a3 3 0 0 0 3-3c0-5-3.800-9-8.500-9zM8 11v.1M11 7.500v.1M15.500 8.500v.1"/>"#,
    Blocked => r#"<circle cx="12" cy="12" r="8"/><path d="M6.500 6.500l11 11"/>"#,
}

/// Parsed once; iced caches the drawing by handle.
static HANDLES: LazyLock<HashMap<Icon, svg::Handle>> = LazyLock::new(|| {
    ALL.iter()
        .map(|(icon, body)| {
            let doc = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
            );
            (*icon, svg::Handle::from_memory(doc.into_bytes()))
        })
        .collect()
});

pub fn icon<'a>(i: Icon, side: f32, color: impl Fn(&Theme) -> Color + 'a) -> Svg<'a> {
    Svg::new(HANDLES[&i].clone())
        .width(side)
        .height(side)
        .style(move |t, _| svg::Style {
            color: Some(color(t)),
        })
}

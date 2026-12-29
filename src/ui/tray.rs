//! The icon in the system tray. It keeps the program reachable, and so the
//! connection open, while there is no window.

use ksni::TrayMethods;
use ksni::menu::StandardItem;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Show,
    Quit,
}

#[derive(Clone)]
pub struct Handle(ksni::Handle<Item>);

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Tray")
    }
}

impl Handle {
    pub async fn set_unread(self, n: usize) {
        self.0.update(|t| t.unread = n).await;
    }
}

struct Item {
    unread: usize,
    clicks: UnboundedSender<Click>,
}

/// `None` when the desktop has no tray.
pub async fn start(clicks: UnboundedSender<Click>) -> Option<Handle> {
    match (Item { unread: 0, clicks }).spawn().await {
        Ok(h) => Some(Handle(h)),
        Err(e) => {
            log::info!("no tray icon: {e}");
            None
        }
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        crate::APP_ID.into()
    }

    fn title(&self) -> String {
        match self.unread {
            0 => crate::APP_NAME.into(),
            n => format!("{} ({n} unread)", crate::APP_NAME),
        }
    }

    // Sent as pixels: a name could be replaced by the desktop's icon theme.
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        pixels(self.unread > 0).into_iter().collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        let _ = self.clicks.send(Click::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let item = |label: &str, click| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Self, _| {
                    let _ = t.clicks.send(click);
                }),
                ..Default::default()
            }
            .into()
        };
        vec![item("Open", Click::Show), item("Quit", Click::Quit)]
    }
}

fn pixels(unread: bool) -> Option<ksni::Icon> {
    let mut img = image::load_from_memory(include_bytes!("../../assets/tray.png"))
        .ok()?
        .to_rgba8();
    let side = img.width() as f32;
    if unread {
        let (cx, cy, r) = (side * 0.76, side * 0.24, side * 0.22);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            if d < r {
                *p = [235, 64, 52, 255].into();
            } else if d < r + side * 0.05 {
                // A gap, so the dot stands out from the icon.
                p.0[3] = 0;
            }
        }
    }
    let (width, height) = (img.width() as i32, img.height() as i32);
    let data = img
        .pixels()
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    Some(ksni::Icon {
        width,
        height,
        data,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn unread_changes_the_icon() {
        let (a, b) = (super::pixels(false).unwrap(), super::pixels(true).unwrap());
        assert_eq!(a.data.len(), (a.width * a.height * 4) as usize);
        assert!(a.data != b.data);
    }
}

#![recursion_limit = "512"]
// Protobuf messages have too many fields for struct literals to be practical.
#![allow(clippy::field_reassign_with_default)]

mod backend;
mod clip;
mod demo;
mod model;
mod store;
mod ui;

use anyhow::{Context, Result, bail};
use std::cell::RefCell;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const APP_NAME: &str = "RustApp";
/// Must match the installed .desktop file, or Wayland shows no icon.
pub const APP_ID: &str = "rustapp";
/// The app's first name. Kept, so that renaming it lost nobody's login.
const DATA_FOLDER: &str = "whatsapp-desktop";
/// A name no icon theme uses, or theirs would replace ours. No dashes, as KDE also tries the name cut at each dash.
pub const ICON: &str = "rustwhatsappclaw";

const HELP: &str = "\
RustApp, an unofficial WhatsApp client

  rustapp           start
  rustapp --hidden  start in the system tray, without a window
  rustapp --demo    try the interface with made-up chats, offline
  rustapp --demo-pairing   the same, showing the linking screen

Set RUST_LOG=info for diagnostics. Message text is never logged by this app.";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (demo, pairing, hidden) = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => (false, false, false),
        ["--hidden"] => (false, false, true),
        ["--demo"] => (true, false, false),
        ["--demo-pairing"] => (true, true, false),
        ["--help" | "-h"] => {
            println!("{HELP}");
            return Ok(());
        }
        _ => bail!("unknown option; try --help"),
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("error")).init();

    // Kept until the end: dropping it deletes the demo folder.
    let demo_dir = demo.then(tempfile::tempdir).transpose()?;
    let root = match &demo_dir {
        Some(d) => d.path().to_owned(),
        None => dirs::data_dir()
            .context("no home folder")?
            .join(DATA_FOLDER),
    };
    let paths = backend::Paths::create(root)?;

    // Two copies sharing one login would keep disconnecting each other.
    let lock = std::fs::File::create(paths.root.join("lock"))?;
    if lock.try_lock().is_err() {
        // It may only be in the tray, so ask it to show its window.
        if hidden {
            return Ok(());
        }
        let Ok(running) = UnixStream::connect(paths.wake()) else {
            bail!("{APP_NAME} is already running");
        };
        if !takes_over(running) {
            return Ok(());
        }
        // It was older than this one and is quitting, which can take a while.
        let until = Instant::now() + Duration::from_secs(15);
        while lock.try_lock().is_err() {
            if Instant::now() > until {
                bail!("the older {APP_NAME} is still running; quit it from the tray");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    let (commands, events) = if demo {
        demo::spawn(paths.clone(), pairing)?
    } else {
        backend::spawn(paths.clone())?
    };
    let app = ui::App::new(paths, commands, events, hidden)?;
    // iced asks for a function it could call again; it is called once.
    let first = RefCell::new(Some(app));
    // A daemon outlives its window, which may be closed to the tray.
    iced::daemon(
        move || first.borrow_mut().take().expect("started twice"),
        ui::App::update,
        view,
    )
    .default_font(ui::FONT)
    .font(ui::FONT_FILES[0])
    .font(ui::FONT_FILES[1])
    .title(|app: &ui::App, _| app.title())
    .theme(|app: &ui::App, _| app.theme())
    .scale_factor(|app: &ui::App, _| app.zoom())
    .subscription(ui::App::subscription)
    .run()?;
    drop(lock);
    Ok(())
}

/// Whether the running copy makes way for this one.
fn takes_over(mut running: UnixStream) -> bool {
    let mut answer = [0; ui::RESTART.len()];
    running
        .set_read_timeout(Some(Duration::from_secs(5)))
        .is_ok()
        && running.read_exact(&mut answer).is_ok()
        && answer == *ui::RESTART
}

fn view(app: &ui::App, _: iced::window::Id) -> iced::Element<'_, ui::Msg> {
    app.view()
}

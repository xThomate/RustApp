<div align="center">

<img src="packaging/rustapp.svg" width="112" alt="RustApp icon">

# RustApp

**A fast, native WhatsApp client for Linux that looks the way you want.**

![Rust](https://img.shields.io/badge/Rust-1.95%2B-f26411?logo=rust&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-Ubuntu-1c1d21?logo=ubuntu&logoColor=white)
![Status](https://img.shields.io/badge/status-early-8a8f98)

[Features](#features) · [Customise](#make-it-yours) · [Install](#install) · [Limits](#limits) · [Your data](#your-data)

<img src="docs/chat.png" width="860" alt="A chat with a photo, a voice message and a file">

</div>

RustApp links to your phone as an extra device, like WhatsApp Web. It is written
in Rust from the window to the connection, with no embedded browser.

> [!WARNING]
> RustApp is **unofficial**. It is not made or approved by WhatsApp or Meta.
> Using an unofficial client may break their terms and could get an account
> suspended.

## Make it yours

<div align="center">
<img src="docs/themes.gif" width="760" alt="The same chat in nine themes">
</div>

- **13 themes** to start from, including Catppuccin, Nord, Gruvbox, Dracula,
  Tokyo Night, Rosé Pine and Solarized
- **A theme editor** for every colour, with a live preview. Themes are small text
  files, so you can share them
- **A look for each chat:** its own colour and background
- **Folders:** your own tabs next to All, Unread and Groups
- Backgrounds, bubble shapes, text and interface size, list width, compact mode

| Edit every colour | Give each chat its own look |
| :---: | :---: |
| <img src="docs/editor.png" alt="The theme editor"> | <img src="docs/look.png" alt="A chat with its own colour, and the chat menu with folders"> |

<details>
<summary>What a theme file looks like</summary>

```ini
# RustApp theme
name = Nord
background = #2e3440
list = #292e39
surface = #3b4252
text = #eceff4
faint = #a9b3c6
theirs = #3b4252
yours = #5e81ac
accent = #88c0d0
```

Save it as `nord.rustapp-theme` and choose **Settings → Import…**

</details>

## Features

| | |
| --- | --- |
| 💬 **Chats** | Direct and group chats, replies, reactions with any emoji, forwarding, edits, delete for everyone, ticks, typing and online status |
| 🎙️ **Voice** | Voice messages with a waveform at 1×, 1.5× or 2×, and one-to-one voice calls |
| 🖼️ **Media** | Photos with a zooming viewer, video, audio, documents, animated stickers and GIFs, several files at once |
| 📊 **Polls** | Voting, live results and creating new ones |
| ⏰ **Send later** | Messages that go out at a set time, while the program is running |
| 🔎 **Find** | Search in stored messages, and jump to any chat with Ctrl+K |
| 🗂️ **Organise** | Folders, pinning, muting, archiving, marking as unread |
| 🔒 **Privacy** | Switches for read receipts, typing and online status on this computer |
| 🔔 **Desktop** | Notifications that open the chat, and a tray icon that keeps the connection |

It also brings history from the phone, disappearing messages, *bold*, _italic_,
~~struck~~ and `code` text, and emoji by name such as `:tada:`.

## Install

There is no ready-made download yet. Building needs Rust 1.95 or newer, a C and
C++ compiler, and `libopus0`, which Ubuntu desktops already have. Calls and voice
messages use `parec` and `pacat` from `pulseaudio-utils`.

```sh
git clone https://github.com/xThomate/RustApp.git
cd RustApp
./packaging/build-deb.sh
sudo apt install ./dist/rustapp_0.5.0_amd64.deb
```

Then open **RustApp** from the menu and scan the QR code with your phone, or link
it by phone number.

Only want to look? This shows made-up chats and works offline:

```sh
cargo run --release -- --demo
```

## Keyboard

| Keys | |
| --- | --- |
| <kbd>Enter</kbd> / <kbd>Shift</kbd>+<kbd>Enter</kbd> | Send / new line |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Go to a chat |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search |
| <kbd>Alt</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | Previous or next chat |
| <kbd>Ctrl</kbd>+<kbd>V</kbd> | Paste text or a picture |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |
| <kbd>Esc</kbd> | Close or cancel |

Files can also be dropped onto the window. A right click on a chat or a folder
shows what can be done with it.

## Limits

- No video calls or group calls. A video call to you can be answered with voice
- Calls have no echo cancellation of their own, so headphones are better
- No GIF search and no sticker shop; the newest stickers of WhatsApp's own
  animated format (Lottie) show as a still picture or a file
- No status posts, channels, communities, starred messages or @mentions
- The tray icon needs a desktop that shows one, such as KDE or Ubuntu's GNOME.
  Without it, closing the window ends the program
- After an update, opening the app again replaces the copy in the tray, unless
  a call, a recording or unsent text would be lost
- Polls received with version 0.1 were not stored. "Load poll" asks the phone
  for them again, which only works while the phone still has them
- View-once messages can only be opened on the phone
- Groups show two grey ticks for delivered, never blue ones for read by all
- Media that WhatsApp has already removed from its servers cannot be loaded
- Files up to 200 MB. Photos are re-encoded, which removes their location data

## Your data

Everything is in `~/.local/share/whatsapp-desktop` (the app's first name),
readable only by your user:
`messages.db`, `media/`, `avatars/`, your settings, folders and looks of chats, and the
login in `session/`. It is **not encrypted**, so
anyone who can read your files can read your chats and use your login.
Logging out deletes the messages, media, folders, looks and login. Unlinking from the phone
deletes only the login; messages stay for when you link the same number again.

This app does not log message text. `RUST_LOG=info` prints diagnostics, which
may include details from the protocol library.

## Code

The Geist font in `assets/` is under the SIL Open Font License.

| Path | Purpose |
| --- | --- |
| `src/backend/` | Connection (`session.rs`), protocol conversion, media |
| `src/store/` | SQLite message history |
| `src/ui/` | Interface state (`mod.rs`) and drawing (`view.rs`) |
| `src/ui/custom.rs` | Own themes, looks of chats, folders |
| `src/demo.rs` | Demo mode |

    cargo test                  # no network needed
    cargo test -- --ignored     # also fetches a pairing code from WhatsApp

The pictures in `docs/` show the demo mode. To draw them again:

    SCREENSHOTS=/tmp/shots cargo test readme_pictures -- --ignored

The protocol comes from [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust),
the interface from [iced](https://iced.rs). When WhatsApp changes something and
connecting stops working, try `cargo update` first.

---

WhatsApp is a trademark of Meta. This project has no connection to either.

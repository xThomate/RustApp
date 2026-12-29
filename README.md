# RustApp

An unofficial, native WhatsApp client for Linux, written in Rust. It links to
your phone as an extra device, like WhatsApp Web, and uses no embedded browser.

**Account risk:** it is not made or approved by WhatsApp or Meta. Using an
unofficial client may break their terms and could get an account suspended.

## Run

    cargo run --release              # link your phone and chat
    cargo run --release -- --demo    # made-up chats, works offline

To install it with a menu entry, build a package:

    ./packaging/build-deb.sh
    sudo apt install ./dist/rustapp_0.4.4_amd64.deb

Building needs Rust 1.95 or newer and a C and C++ compiler, and `libopus0`,
which Ubuntu desktops already have. Calls use `parec` and `pacat` from
`pulseaudio-utils`.

## What works

- Linking by QR code or phone number, reconnecting, logging out
- Direct and group chats, unread counts, pinned, muted and archived chats
- *Bold*, _italic_, ~struck~ and `code` text, an emoji panel, `:tada:` names
- Text, replies, reactions with any emoji, forwarding, edits, delete for everyone, ticks, typing status
- Photos, video, audio and documents
- Voice messages: recording, and playing with a waveform at 1×, 1.5× or 2×
- Stickers and GIFs, animated: the panel offers the ones you sent or received,
  and new ones can be made from a picture or a GIF file
- One-to-one voice calls
- History from the phone, search in stored messages, disappearing messages
- Polls: voting, live results and creating new ones
- Profile pictures, and who is online
- Pinning, muting, archiving and marking chats as unread (right click)
- Messages to be sent later, as long as the program is running then
- A photo viewer with zoom, pasting pictures, sending several files at once
- Notifications that open the chat, and a tray icon that keeps the connection
- Themes (dark, light, black), any accent colour, backgrounds, bubble shapes,
  text and interface sizes, compact mode
- Switches for read receipts, typing and online status on this computer

Enter sends, Shift+Enter starts a new line, Ctrl+F searches, Ctrl+K goes to a
chat, Alt+Up and Alt+Down to the next one, Esc goes back.
Files can also be dropped onto the window.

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
`messages.db`, `media/`, `avatars/` and the login in `session/`. It is **not encrypted**, so
anyone who can read your files can read your chats and use your login.
Logging out deletes the messages, media and login. Unlinking from the phone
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
| `src/demo.rs` | Demo mode |

    cargo test                  # no network needed
    cargo test -- --ignored     # also fetches a pairing code from WhatsApp

The protocol comes from [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust),
the interface from [iced](https://iced.rs). When WhatsApp changes something and
connecting stops working, try `cargo update` first.

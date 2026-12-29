//! The connection loop: one iteration per login session.

use super::calls::Calls;
use super::ingest::{self, Envelope};
use super::voice::{self, Voice};
use super::{Command, Event, Paths, Shared, clear_dir, convert, delete_files, media};
use crate::clip;
use crate::model::*;
use crate::store::{Store, now};
use anyhow::{Context, Result, anyhow, bail};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc, watch};
use whatsapp_rust::ReceiptVisibility;
use whatsapp_rust::download::DownloadLimits;
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::prelude::{Event as Wa, *};
use whatsapp_rust::protobuf::MessageField;
use whatsapp_rust::types::durability_hook::InboundDurabilityHook;
use whatsapp_rust::types::events::ChannelEventHandler;
use whatsapp_rust::wacore::download::MediaType;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::types::presence::{ChatActivity, ReceiptType};
use whatsapp_rust::waproto::whatsapp as wa;

type Tx = mpsc::UnboundedSender<Event>;

enum Outcome {
    Quit,
    /// Build a new connection with the same saved session.
    Reconnect,
    /// The session is over: forget it and offer pairing again.
    Forget,
}

pub async fn run(
    paths: Paths,
    store: Shared,
    mut commands: mpsc::UnboundedReceiver<Command>,
    tx: Tx,
) -> Result<()> {
    loop {
        let end = persist(&tx, async || {
            login(&paths, &store, &mut commands, &tx).await
        })
        .await;
        match end {
            Outcome::Quit => return Ok(()),
            Outcome::Reconnect => {}
            Outcome::Forget => clear_dir(&paths.session_dir())?,
        }
    }
}

/// Tries until it works. Errors here often pass by themselves: the database
/// can be locked while it recovers from a copy of the app that was killed.
async fn persist<T>(tx: &Tx, mut attempt: impl AsyncFnMut() -> Result<T>) -> T {
    let mut failures = 0;
    loop {
        let e = match attempt().await {
            Ok(v) => return v,
            Err(e) => e,
        };
        log::error!("could not connect: {e:#}");
        failures += 1;
        let _ = tx.send(Event::Offline);
        if failures == 5 {
            let _ = tx.send(Event::Error(format!("Cannot connect, still trying: {e:#}")));
        }
        // What the user asks for meanwhile stays queued. Kept short, as that
        // includes quitting.
        tokio::time::sleep(Duration::from_secs(failures.min(5))).await;
    }
}

/// Saves messages before the server is told we have them, so that a crash
/// leads to redelivery and not to loss.
struct SaveFirst {
    store: Shared,
    tx: Tx,
}

#[whatsapp_rust::async_trait]
impl InboundDurabilityHook for SaveFirst {
    async fn on_messages(
        &self,
        client: Arc<Client>,
        batch: &[InboundMessage],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        save_batch(&self.store, &self.tx, batch)?;
        votes(&self.store, &self.tx, &client, batch).await?;
        Ok(())
    }
}

fn save_batch(store: &Shared, tx: &Tx, batch: &[InboundMessage]) -> Result<()> {
    let saved = store.with(|s| {
        s.batch(|s| {
            batch
                .iter()
                .map(|item| {
                    let src = &item.info.source;
                    if let Some(alt) = &src.sender_alt {
                        s.link(&src.sender.to_string(), &alt.to_string())?;
                    }
                    if let (Some(alt), true) = (&src.recipient_alt, src.is_from_me) {
                        s.link(&src.chat.to_string(), &alt.to_string())?;
                    }
                    let e = envelope(&item.info, item.ephemeral_expiration);
                    let (notice, file) = ingest::live(s, &e, &item.message)?;
                    let fresh = now() - e.ts < 120;
                    Ok((s.canon(&e.chat)?, notice.filter(|_| fresh), file))
                })
                .collect::<Result<Vec<_>>>()
        })
    })?;
    let mut told = Vec::new();
    for (chat, notice, file) in saved {
        delete_files(file);
        if let Some(n) = notice {
            let _ = tx.send(Event::Notify(n));
        }
        if !told.contains(&chat) {
            let _ = tx.send(Event::Changed(chat.clone()));
            told.push(chat);
        }
    }
    Ok(())
}

/// Second pass over a batch: poll votes. The polls themselves may be in the
/// same batch, so they have to be saved first.
async fn votes(store: &Shared, tx: &Tx, client: &Client, batch: &[InboundMessage]) -> Result<()> {
    for item in batch {
        if !item.message.get_base_message().poll_update_message.is_set() {
            continue;
        }
        let convert::Parsed::Vote {
            poll,
            payload,
            iv,
            ts_ms,
        } = convert::parse(&item.message)
        else {
            continue;
        };
        let src = &item.info.source;
        let found = store.with(|s| {
            let chat = s.canon(&src.chat.to_string())?;
            let by = if src.is_from_me {
                String::new()
            } else {
                s.canon(&src.sender.to_string())?
            };
            let known = s.message(&chat, &poll)?.zip(s.poll(&chat, &poll)?);
            Ok(known.map(|(m, p)| (chat, by, m, p)))
        })?;
        let Some((chat, by, m, p)) = found else {
            continue;
        };
        let author = match poll_author(client, &m) {
            Ok(a) => a,
            // Failing here would have the server deliver the batch forever.
            Err(e) => {
                log::warn!("poll without a usable author: {e:#}");
                continue;
            }
        };
        let vote = client
            .polls()
            .decrypt_vote_raw(
                whatsapp_rust::PollVoteCiphertext {
                    enc_payload: &payload,
                    enc_iv: &iv,
                },
                &p.def.secret,
                &poll,
                &author,
                &src.sender,
            )
            .await;
        match vote {
            Ok(hashes) => {
                store.with(|s| s.set_vote(&chat, &poll, &by, ts_ms, &hashes))?;
                let _ = tx.send(Event::Changed(chat));
            }
            // Asking for it again would not make it readable.
            Err(e) => log::warn!("unreadable poll vote: {e}"),
        }
    }
    Ok(())
}

/// The address the poll was made under. Votes are encrypted with it, so our
/// phone number is only a guess for polls saved without one.
fn poll_author(client: &Client, m: &Message) -> Result<Jid> {
    if m.raw_sender.is_empty() {
        Ok(client.pn().context("not linked")?.to_non_ad())
    } else {
        Ok(m.raw_sender.parse()?)
    }
}

fn envelope(info: &MessageInfo, expiration: Option<u32>) -> Envelope {
    Envelope {
        chat: info.source.chat.to_string(),
        sender: info.source.sender.to_string(),
        from_me: info.source.is_from_me,
        id: info.id.to_string(),
        ts: info.timestamp.as_secs(),
        push_name: info.push_name.to_string(),
        expiration: expiration.unwrap_or(0),
    }
}

/// Everything a command needs; cheap to clone into its own task.
#[derive(Clone)]
struct Ctx {
    client: Arc<Client>,
    store: Shared,
    tx: Tx,
    online: watch::Receiver<bool>,
    paths: Paths,
    downloads: Arc<Semaphore>,
    pictures: mpsc::UnboundedSender<String>,
    calls: Calls,
    voice: Voice,
}

async fn login(
    paths: &Paths,
    store: &Shared,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    tx: &Tx,
) -> Result<Outcome> {
    let db = paths.session_dir().join("session.db");
    let backend = SqliteStore::open(db.to_str().context("data folder is not valid UTF-8")?).await?;
    let bot = Bot::builder()
        .with_backend(backend)
        .with_device_props(DevicePropsOverride::new().with_os("Linux"))
        .with_inbound_durability_hook(SaveFirst {
            store: store.clone(),
            tx: tx.clone(),
        })
        .build()
        .await?;
    let client = bot.client();
    // Announce "online" only while the window is in use; otherwise the phone
    // would stop notifying.
    client.set_presence_policy(whatsapp_rust::PresencePolicy::Manual);
    let (handler, events) = ChannelEventHandler::unbounded();
    let _subscription = client.subscribe_handler(handler);

    if client.pn().is_some() {
        let _ = tx.send(Event::Resuming);
    }
    let (online_tx, online) = watch::channel(false);
    let (pictures, picture_queue) = mpsc::unbounded_channel();
    let ctx = Ctx {
        client: client.clone(),
        store: store.clone(),
        tx: tx.clone(),
        online,
        paths: paths.clone(),
        downloads: Arc::new(Semaphore::new(3)),
        pictures,
        calls: Calls::new(client.clone(), store.clone(), tx.clone()),
        voice: Voice::new(tx.clone()),
    };
    if store.with(|s| Ok(s.meta("gifs")?.is_none()))? {
        store.with(|s| {
            s.mark_gifs(convert::is_gif)?;
            s.set_meta("gifs", "1")
        })?;
    }

    // One queue for outgoing messages, so they leave in the order written.
    let (outbox, queue) = mpsc::unbounded_channel();
    let sender = tokio::spawn(send_loop(ctx.clone(), queue));
    let painter = tokio::spawn(super::avatars::run(
        ctx.client.clone(),
        ctx.store.clone(),
        ctx.tx.clone(),
        ctx.online.clone(),
        ctx.paths.avatars(),
        picture_queue,
    ));
    let mut handle = bot.spawn();
    let mut minute = tokio::time::interval(Duration::from_secs(60));
    let mut clock = tokio::time::interval(Duration::from_secs(10));
    let mut active = false;

    let outcome = loop {
        tokio::select! {
                end = &mut handle => {
                    log::warn!("connection loop ended: {end:?}");
                    sender.abort();
        painter.abort();
                    // The reason may still be waiting behind the end of the loop.
                    while let Ok(event) = events.try_recv() {
                        if let Wa::LoggedOut(l) = &*event {
                            let _ = tx.send(Event::LoggedOut(format!("{:?}", l.reason)));
                            return Ok(Outcome::Forget);
                        }
                    }
                    // Never spin if the library gives up at once every time.
                    let _ = tx.send(Event::Offline);
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    return Ok(Outcome::Reconnect);
                }
                event = events.recv() => {
                    let Ok(event) = event else { bail!("event channel closed") };
                    if let Wa::LoggedOut(l) = &*event {
                        let _ = tx.send(Event::LoggedOut(format!("{:?}", l.reason)));
                        break Outcome::Forget;
                    }
                    match &*event {
                        Wa::Connected(_) => { let _ = online_tx.send(true); }
                        Wa::Disconnected(_) => { let _ = online_tx.send(false); }
                        _ => {}
                    }
                    if let Err(e) = ctx.calls.on_event(&event) {
                        log::error!("could not process a call: {e:#}");
                    }
                    if let Err(e) = on_event(&ctx, &event, active) {
                        log::error!("could not process an event: {e:#}");
                        let _ = tx.send(Event::Error(format!("Could not save an update: {e:#}")));
                    }
                }
                command = commands.recv() => match command {
                    None | Some(Command::Quit) => break Outcome::Quit,
                    Some(Command::Reconnect) => break Outcome::Reconnect,
                    Some(Command::Logout) => {
                        ctx.calls.close().await;
                        ctx.voice.cancel();
                        ctx.voice.stop();
                        let report = client.logout().await;
                        log::info!("logged out: {report:?}");
                        store.with(Store::wipe)?;
                        clear_dir(&paths.media())?;
                        clear_dir(&paths.avatars())?;
                        let _ = tx.send(Event::LoggedOut(String::new()));
                        break Outcome::Forget;
                    }
                    Some(Command::Active(on)) => {
                        active = on;
                        set_active(&ctx, on);
                    }
                    Some(c) => dispatch(&ctx, &outbox, c),
                },
                _ = clock.tick() => {
                    if *ctx.online.borrow()
                        && let Err(e) = send_due(&ctx, &outbox)
                    {
                        log::error!("scheduled messages: {e:#}");
                    }
                }
                _ = minute.tick() => {
                    let (count, files) = store.with(Store::purge_expired)?;
                    delete_files(files);
                    if count > 0 {
                        let _ = tx.send(Event::ChatsChanged);
                    }
                }
            }
    };
    ctx.calls.close().await;
    ctx.voice.cancel();
    ctx.voice.stop();
    sender.abort();
    painter.abort();
    if tokio::time::timeout(Duration::from_secs(5), handle.shutdown())
        .await
        .is_err()
    {
        log::warn!("connection did not close in time");
    }
    store.with(Store::fail_pending)?;
    Ok(outcome)
}

fn set_active(ctx: &Ctx, on: bool) {
    if !*ctx.online.borrow() {
        return;
    }
    let client = ctx.client.clone();
    tokio::spawn(async move {
        let result = if on {
            client.presence().set_available().await
        } else {
            client.presence().set_unavailable().await
        };
        if let Err(e) = result {
            log::debug!("presence not sent: {e}");
        }
    });
}

// ---- events from WhatsApp ---------------------------------------------------

fn on_event(ctx: &Ctx, event: &Arc<Wa>, active: bool) -> Result<()> {
    let send = |e| {
        let _ = ctx.tx.send(e);
    };
    let store = &ctx.store;
    match &**event {
        Wa::PairingQrCode(q) => send(Event::Qr(q.code.clone())),
        Wa::PairingQrCodesExhausted(_) => send(Event::QrExpired),
        Wa::PairError(e) => send(Event::PairFailed(e.error.clone())),
        Wa::PairSuccess(p) => {
            let account = bare(&p.id.to_string());
            // Messages stay after an unlink from the phone. If somebody else
            // links now, those messages are not theirs.
            let other = store.with(|s| Ok(s.meta("account")?.is_some_and(|a| a != account)))?;
            if other {
                store.with(Store::wipe)?;
                clear_dir(&ctx.paths.media())?;
                clear_dir(&ctx.paths.avatars())?;
            }
            store.with(|s| {
                s.link(&p.lid.to_string(), &account)?;
                s.set_meta("account", &account)
            })?;
            send(Event::Resuming);
        }
        Wa::Connected(_) => {
            if let Some(pn) = ctx.client.pn() {
                store.with(|s| {
                    if let Some(lid) = ctx.client.lid() {
                        s.link(&lid.to_string(), &pn.to_string())?;
                    }
                    s.set_meta("account", &bare(&pn.to_string()))
                })?;
            }
            send(Event::Online {
                name: ctx.client.push_name(),
            });
            set_active(ctx, active);
            tokio::spawn(refresh_groups(ctx.clone()));
        }
        Wa::Disconnected(_) => send(Event::Offline),
        Wa::StreamReplaced(_) => send(Event::Error(
            "This linked device was opened somewhere else.".into(),
        )),
        Wa::ClientOutdated(_) => send(Event::Error(
            "WhatsApp no longer accepts this version. Update the whatsapp-rust library.".into(),
        )),
        Wa::TemporaryBan(b) => send(Event::Error(format!(
            "WhatsApp has temporarily blocked this account ({:?}).",
            b.code
        ))),
        // Most batches went through `SaveFirst`; a few kinds skip the hook.
        Wa::Messages(b) if !b.hook_committed => {
            save_batch(store, &ctx.tx, &b.messages)?;
            let (ctx, batch) = (ctx.clone(), b.messages.clone());
            tokio::spawn(async move {
                if let Err(e) = votes(&ctx.store, &ctx.tx, &ctx.client, &batch).await {
                    log::error!("could not save a poll vote: {e:#}");
                }
            });
        }
        Wa::PictureUpdate(p) => {
            let jid = store.with(|s| {
                let jid = s.canon(&p.jid.to_string())?;
                // Forget when we last looked, so it is fetched again now.
                if let Some((id, path, _)) = s.avatar(&jid)? {
                    s.set_avatar_unchecked(&jid, &id, &path)?;
                }
                Ok(jid)
            })?;
            let _ = ctx.pictures.send(jid);
        }
        Wa::UndecryptableMessage(u) => {
            let e = envelope(&u.info, None);
            let chat = store.with(|s| {
                ingest::undecryptable(s, &e)?;
                s.canon(&e.chat)
            })?;
            send(Event::Changed(chat));
        }
        Wa::Receipt(r) => receipt(ctx, r)?,
        Wa::HistorySync(h) => {
            // Decompressing can take a while; keep the async workers free.
            tokio::task::block_in_place(|| history(store, h))?;
            if let Some(p) = h.progress() {
                send(Event::SyncProgress(p));
            }
            send(Event::ChatsChanged);
        }
        Wa::Presence(p) => {
            use whatsapp_rust::wacore::types::presence::PresenceStatus;
            send(Event::Presence {
                chat: store.with(|s| s.canon(&p.from.to_string()))?,
                online: matches!(p.status, PresenceStatus::Available),
                seen: p.last_seen.map(|t| t.as_secs()),
            });
        }
        Wa::ChatPresence(p) => {
            let (chat, who) = store.with(|s| {
                Ok((
                    s.canon(&p.source.chat.to_string())?,
                    s.contact_name(&p.source.sender.to_string())?,
                ))
            })?;
            let active = !matches!(p.state, ChatActivity::Idle);
            send(Event::Typing { chat, who, active });
        }
        Wa::ContactUpdate(c) => {
            let jid = c.jid.to_string();
            store.with(|s| {
                for other in [&c.action.lid_jid, &c.action.pn_jid].into_iter().flatten() {
                    s.link(&jid, other)?;
                }
                match c.action.full_name.as_ref().or(c.action.first_name.as_ref()) {
                    Some(name) => s.set_full_name(&jid, name),
                    None => Ok(()),
                }
            })?;
            send(Event::ChatsChanged);
        }
        Wa::GroupUpdate(g) => {
            use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction as Action;
            let jid = g.group_jid.to_string();
            match &*g.action {
                Action::Subject { subject, .. } => {
                    store.with(|s| s.set_chat_name(&jid, subject))?
                }
                Action::Ephemeral { expiration, .. } => {
                    store.with(|s| s.set_ephemeral(&jid, *expiration))?
                }
                _ => return Ok(()),
            }
            send(Event::ChatsChanged);
        }
        Wa::PinUpdate(u) => {
            store.with(|s| s.set_pinned(&u.jid.to_string(), u.action.pinned.unwrap_or(false)))?;
            send(Event::ChatsChanged);
        }
        Wa::ArchiveUpdate(u) => {
            store
                .with(|s| s.set_archived(&u.jid.to_string(), u.action.archived.unwrap_or(false)))?;
            send(Event::ChatsChanged);
        }
        Wa::MuteUpdate(u) => {
            let until = match (u.action.muted, u.action.mute_end_timestamp) {
                (Some(true), end) => ingest::mute_secs(end.unwrap_or(-1)),
                _ => 0,
            };
            store.with(|s| s.set_muted_until(&u.jid.to_string(), until))?;
            send(Event::ChatsChanged);
        }
        Wa::MarkChatAsReadUpdate(u) if !u.from_full_sync => {
            let read = u.action.read.unwrap_or(false);
            store.with(|s| s.set_unread(&u.jid.to_string(), u32::from(!read)))?;
            send(Event::ChatsChanged);
        }
        // During the first sync these describe the past, and history chunks
        // already reflect it.
        Wa::DeleteChatUpdate(u) if !u.from_full_sync => {
            store.with(|s| s.delete_chat(&u.jid.to_string()))?;
            send(Event::ChatsChanged);
        }
        Wa::DeleteMessageForMeUpdate(u) if !u.from_full_sync => {
            let chat = store.with(|s| {
                let chat = s.canon(&u.chat_jid.to_string())?;
                s.remove(&chat, &u.message_id)?;
                Ok(chat)
            })?;
            send(Event::Changed(chat));
        }
        _ => {}
    }
    Ok(())
}

fn receipt(ctx: &Ctx, r: &whatsapp_rust::types::events::Receipt) -> Result<()> {
    let chat = ctx.store.with(|s| s.canon(&r.source.chat.to_string()))?;
    let status = match r.r#type {
        ReceiptType::Delivered => Status::Delivered,
        // One reader of a group is not everybody, so stay at two grey ticks.
        ReceiptType::Read | ReceiptType::Played if is_group(&chat) => Status::Delivered,
        ReceiptType::Read | ReceiptType::Played => Status::Read,
        ReceiptType::ReadSelf => {
            ctx.store.with(|s| s.set_unread(&chat, 0))?;
            let _ = ctx.tx.send(Event::Changed(chat));
            return Ok(());
        }
        _ => return Ok(()),
    };
    let changed = ctx.store.with(|s| {
        s.batch(|s| {
            let mut any = false;
            for id in &r.message_ids {
                any |= s.raise_status(&chat, id, status)?;
            }
            Ok(any)
        })
    })?;
    if changed {
        let _ = ctx.tx.send(Event::Changed(chat));
    }
    Ok(())
}

fn history(store: &Shared, h: &whatsapp_rust::types::events::LazyHistorySync) -> Result<()> {
    let bootstrap = h.sync_type() == 0;
    let mut stream = h.stream();
    // One transaction per conversation, so live messages are never held up long.
    while let Some(c) = stream.next_conversation()? {
        store.with(|s| s.batch(|s| ingest::conversation(s, &c, bootstrap)))?;
    }
    let rest = stream.remainder()?;
    store.with(|s| s.batch(|s| ingest::history_names(s, &rest)))
}

async fn refresh_groups(ctx: Ctx) {
    match ctx.client.groups().list_participating().await {
        Ok(groups) => {
            let saved = ctx.store.with(|s| {
                s.batch(|s| {
                    for g in &groups {
                        if let Some(name) = &g.subject {
                            s.ensure_chat(&g.id.to_string())?;
                            s.set_chat_name(&g.id.to_string(), name)?;
                        }
                    }
                    Ok(())
                })
            });
            if let Err(e) = saved {
                log::error!("could not save group names: {e:#}");
            }
            let _ = ctx.tx.send(Event::ChatsChanged);
        }
        Err(e) => log::warn!("could not list groups: {e}"),
    }
}

// ---- commands from the interface ----------------------------------------------

fn dispatch(ctx: &Ctx, outbox: &mpsc::UnboundedSender<(String, String)>, command: Command) {
    let ctx = ctx.clone();
    match command {
        Command::SendText {
            chat,
            text,
            reply_to,
        } => {
            match ctx
                .store
                .with(|s| queue_text(s, &ctx.client, &chat, &text, reply_to))
            {
                Ok(id) => {
                    let _ = ctx.tx.send(Event::Changed(chat.clone()));
                    let _ = outbox.send((chat, id));
                }
                Err(e) => {
                    let _ = ctx
                        .tx
                        .send(Event::Error(format!("Message not sent: {e:#}")));
                }
            }
        }
        Command::Retry { chat, id } => {
            if let Err(e) = ctx.store.with(|s| s.set_pending(&chat, &id)) {
                let _ = ctx.tx.send(Event::Error(format!("{e:#}")));
                return;
            }
            let _ = ctx.tx.send(Event::Changed(chat.clone()));
            let _ = outbox.send((chat, id));
        }
        Command::SendFile {
            chat,
            path,
            caption,
            sticker,
        } => {
            let outbox = outbox.clone();
            tokio::spawn(async move {
                match upload_file(&ctx, &chat, &path, caption, sticker).await {
                    Ok(id) => {
                        let _ = ctx.tx.send(Event::Changed(chat.clone()));
                        let _ = outbox.send((chat, id));
                    }
                    Err(e) => {
                        let _ = ctx.tx.send(Event::Error(format!("File not sent: {e:#}")));
                    }
                }
            });
        }
        Command::Recorded(Some(chat)) => {
            let Some(samples) = ctx.voice.finish() else {
                return;
            };
            let outbox = outbox.clone();
            tokio::spawn(async move {
                match upload_voice(&ctx, &chat, samples).await {
                    Ok(id) => {
                        let _ = ctx.tx.send(Event::Changed(chat.clone()));
                        let _ = outbox.send((chat, id));
                    }
                    Err(e) => {
                        let _ = ctx
                            .tx
                            .send(Event::Error(format!("Voice message not sent: {e:#}")));
                    }
                }
            });
        }
        Command::Forward { chat, id, to } => match forward(&ctx, &chat, &id, &to) {
            Ok(id) => {
                let _ = ctx.tx.send(Event::Changed(to.clone()));
                let _ = outbox.send((to, id));
            }
            Err(e) => {
                let _ = ctx.tx.send(Event::Error(format!("Not forwarded: {e:#}")));
            }
        },
        Command::SendScheduled(id) => {
            if let Err(e) = send_later(&ctx, outbox, vec![id]) {
                let _ = ctx
                    .tx
                    .send(Event::Error(format!("Message not sent: {e:#}")));
            }
        }
        other => {
            tokio::spawn(async move {
                if let Err(e) = act(&ctx, other).await {
                    log::warn!("command failed: {e:#}");
                    let _ = ctx.tx.send(Event::Error(format!("{e:#}")));
                }
            });
        }
    }
}

/// Our own message, saved before it is sent so it shows at once.
fn own_message(
    s: &Store,
    chat: &str,
    id: String,
    content: Content,
    m: &wa::Message,
) -> Result<Message> {
    let ts = now();
    let timer = s.ephemeral(chat)?;
    let raw_chat = s
        .oldest(chat)?
        .map_or_else(|| chat.to_owned(), |m| m.raw_chat);
    Ok(Message {
        chat: chat.into(),
        id,
        sender: String::new(),
        raw_chat,
        raw_sender: String::new(),
        from_me: true,
        ts,
        content,
        status: Status::Pending,
        edited: false,
        deleted: false,
        media_path: None,
        raw: m.encode_to_vec(),
        expires_at: (timer > 0).then(|| ts + i64::from(timer)),
    })
}

fn queue_text(
    s: &Store,
    client: &Client,
    chat: &str,
    text: &str,
    reply_to: Option<String>,
) -> Result<String> {
    let quoted = match reply_to {
        Some(id) => s.message(chat, &id)?,
        None => None,
    };
    let m = match &quoted {
        Some(q) => {
            let author = if q.from_me {
                client.pn().context("not linked")?.to_non_ad_string()
            } else {
                q.raw_sender.clone()
            };
            let mut ctx = wa::ContextInfo::default();
            ctx.stanza_id = Some(q.id.clone());
            ctx.participant = Some(author);
            let original = wa::Message::decode_from_slice(&q.raw)?;
            ctx.quoted_message = MessageField::from_box(original.prepare_for_quote());
            wa::Message::text_with_context(text, ctx)
        }
        None => wa::Message::text(text),
    };
    let mut content = Content::new(Kind::Text, text);
    content.quote = quoted.map(|q| Quote {
        text: crate::store::preview(
            q.content.kind,
            &q.content.text,
            q.content.file_name.as_deref(),
            q.deleted,
        ),
        id: q.id,
        sender: q.sender,
    });
    let id = client.generate_message_id().to_string();
    s.insert(&own_message(s, chat, id.clone(), content, &m)?)?;
    Ok(id)
}

async fn send_loop(ctx: Ctx, mut queue: mpsc::UnboundedReceiver<(String, String)>) {
    while let Some((chat, id)) = queue.recv().await {
        if let Err(e) = send_saved(&ctx, &chat, &id).await {
            log::warn!("send failed: {e:#}");
            if let Err(e) = ctx.store.with(|s| s.mark_failed(&chat, &id)) {
                log::error!("could not save a failed send: {e:#}");
            }
            let _ = ctx
                .tx
                .send(Event::Error(format!("Message not sent: {e:#}")));
        }
        let _ = ctx.tx.send(Event::Changed(chat));
    }
}

async fn send_saved(ctx: &Ctx, chat: &str, id: &str) -> Result<()> {
    let mut online = ctx.online.clone();
    tokio::time::timeout(Duration::from_secs(60), online.wait_for(|up| *up))
        .await
        .map_err(|_| anyhow!("no connection"))??;
    let (saved, timer) = ctx
        .store
        .with(|s| Ok((s.message(chat, id)?, s.ephemeral(chat)?)))?;
    let saved = saved.context("the message is gone")?;
    let mut options = SendOptions::default().with_message_id(MessageId::new(id)?);
    if timer > 0 {
        options = options.with_ephemeral_expiration(timer);
    }
    let to: Jid = chat.parse()?;
    let m = wa::Message::decode_from_slice(&saved.raw)?;
    let sent = ctx
        .client
        .send(SendRequest::new(&to, m).with_options(options))
        .await?;
    let raw = sent.message.encode_to_vec();
    ctx.store.with(|s| {
        s.set_sent_details(chat, id, &bare(&sent.to.to_string()), &raw)?;
        s.raise_status(chat, id, Status::Sent)?;
        Ok(())
    })
}

/// The media types share field names but no trait.
macro_rules! describe {
    ($t:ident, $up:expr, $mime:expr) => {{
        let (up, mut v) = (&$up, wa::message::$t::default());
        v.url = Some(up.url.clone());
        v.direct_path = Some(up.direct_path.clone());
        v.media_key = Some(up.media_key.to_vec());
        v.file_sha256 = Some(up.file_sha256.to_vec());
        v.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
        v.file_length = Some(up.file_length);
        v.media_key_timestamp = Some(up.media_key_timestamp);
        v.mimetype = Some($mime.to_string());
        v
    }};
}

/// Hand over what is due. Each one leaves the list in the same step that
/// makes it a message, so it can be neither lost nor sent twice.
fn send_due(ctx: &Ctx, outbox: &mpsc::UnboundedSender<(String, String)>) -> Result<()> {
    let due = ctx.store.with(|s| s.due(now()))?;
    send_later(ctx, outbox, due.into_iter().map(|l| l.id).collect())
}

fn send_later(
    ctx: &Ctx,
    outbox: &mpsc::UnboundedSender<(String, String)>,
    due: Vec<i64>,
) -> Result<()> {
    for id in due {
        let queued = ctx.store.with(|s| {
            s.batch(|s| {
                let Some(l) = s.unschedule(id)? else {
                    return Ok(None);
                };
                let id = queue_text(s, &ctx.client, &l.chat, &l.text, None)?;
                Ok(Some((l.chat, id)))
            })
        })?;
        if let Some((chat, id)) = queued {
            let _ = ctx.tx.send(Event::Changed(chat.clone()));
            let _ = outbox.send((chat, id));
        }
    }
    Ok(())
}

/// A copy of a message for another chat, sent like one of our own.
fn forward(ctx: &Ctx, chat: &str, id: &str, to: &str) -> Result<String> {
    let new = ctx.client.generate_message_id().to_string();
    ctx.store.with(|s| {
        let m = s.message(chat, id)?.context("the message is gone")?;
        let forwarded = wa::Message::decode_from_slice(&m.raw)?
            .get_base_message()
            .prepare_for_forward();
        let mut content = m.content.clone();
        content.quote = None;
        let mut copy = own_message(s, to, new.clone(), content, &forwarded)?;
        if let Some(from) = m.media_path.filter(|p| Path::new(p).exists()) {
            let ext = Path::new(&from).extension().and_then(|e| e.to_str());
            let path = media::file_path(&ctx.paths.media(), to, &new, ext.unwrap_or("bin"));
            std::fs::copy(&from, &path)?;
            copy.media_path = Some(path.to_string_lossy().into_owned());
        }
        s.insert(&copy)
    })?;
    Ok(new)
}

async fn upload_voice(ctx: &Ctx, chat: &str, samples: Vec<i16>) -> Result<String> {
    let seconds = voice::seconds(&samples);
    let (file, bars) = tokio::task::spawn_blocking(move || {
        anyhow::Ok((voice::encode(&samples)?, voice::waveform(&samples)))
    })
    .await??;
    let up = ctx
        .client
        .upload(file.clone(), MediaType::Audio, Default::default())
        .await?;
    let mut v = describe!(AudioMessage, up, voice::MIME);
    v.ptt = Some(true);
    v.seconds = Some(seconds);
    v.waveform = Some(bars);
    v.streaming_sidecar = up.streaming_sidecar.clone();
    let mut m = wa::Message::default();
    m.audio_message = MessageField::some(v);
    let convert::Parsed::Content(content) = convert::parse(&m) else {
        bail!("not a voice message");
    };
    let id = ctx.client.generate_message_id().to_string();
    let path = media::file_path(&ctx.paths.media(), chat, &id, "ogg");
    media::save(&path, &file)?;
    ctx.store.with(|s| {
        let mut msg = own_message(s, chat, id.clone(), *content, &m)?;
        msg.media_path = Some(path.to_string_lossy().into_owned());
        s.insert(&msg)
    })?;
    Ok(id)
}

async fn upload_file(
    ctx: &Ctx,
    chat: &str,
    path: &Path,
    caption: String,
    sticker: bool,
) -> Result<String> {
    let size = tokio::fs::metadata(path).await?.len();
    if size > media::MAX_UPLOAD {
        bail!(
            "files over {} MB are not supported",
            media::MAX_UPLOAD >> 20
        );
    }
    let bytes = tokio::fs::read(path).await?;
    let (mut kind, mut mime) = media::classify(path);
    let mut photo = None;
    let mut badge = None;
    let mut gif = None;
    if sticker {
        (kind, mime) = (Kind::Sticker, "image/webp");
        let source = bytes.clone();
        badge = Some(tokio::task::spawn_blocking(move || clip::sticker(&source)).await??);
    } else if kind == Kind::Gif {
        let source = bytes.clone();
        gif = tokio::task::spawn_blocking(move || clip::from_gif(&source)).await??;
        if gif.is_none() {
            (kind, mime) = (Kind::Image, "image/jpeg");
        }
    }
    // Sending a GIF from the panel again: it already is a video.
    if kind == Kind::Video && path.starts_with(ctx.paths.media()) {
        kind = Kind::Gif;
    }
    if kind == Kind::Image {
        let source = bytes.clone();
        match tokio::task::spawn_blocking(move || media::photo(&source)).await? {
            Ok(p) => photo = Some(p),
            // Not really a picture: still sendable as a plain file.
            Err(_) => (kind, mime) = (Kind::Document, "application/octet-stream"),
        }
    }
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let data = match (&photo, &badge, &gif) {
        (Some(p), ..) => p.jpeg.clone(),
        (_, Some(s), _) => s.webp.clone(),
        (.., Some(v)) => v.mp4.clone(),
        _ => bytes,
    };
    let media_type = match kind {
        Kind::Image => MediaType::Image,
        Kind::Video | Kind::Gif => MediaType::Video,
        Kind::Sticker => MediaType::Sticker,
        Kind::Audio => MediaType::Audio,
        _ => MediaType::Document,
    };
    let up = ctx
        .client
        .upload(data.clone(), media_type, Default::default())
        .await?;

    let mut m = wa::Message::default();
    let caption_field = (!caption.is_empty()).then(|| caption.clone());
    let mut content = Content::new(kind, caption.clone());
    content.mime = Some(mime.into());
    content.size = Some(up.file_length);
    match kind {
        Kind::Image => {
            let p = photo.context("photo was not prepared")?;
            let mut v = describe!(ImageMessage, up, mime);
            v.caption = caption_field;
            v.width = Some(p.width);
            v.height = Some(p.height);
            v.jpeg_thumbnail = Some(p.thumb.clone());
            content.thumb = Some(p.thumb);
            m.image_message = MessageField::some(v);
        }
        Kind::Sticker => {
            let mut v = describe!(StickerMessage, up, mime);
            v.width = Some(512);
            v.height = Some(512);
            v.is_animated = Some(badge.is_some_and(|s| s.animated));
            content.text.clear();
            m.sticker_message = MessageField::some(v);
        }
        Kind::Video | Kind::Gif => {
            let mut v = describe!(VideoMessage, up, mime);
            v.gif_playback = (kind == Kind::Gif).then_some(true);
            if let Some(g) = &gif {
                let thumb = media::thumb(&g.first)?;
                v.width = Some(g.width);
                v.height = Some(g.height);
                v.seconds = Some(g.seconds);
                v.jpeg_thumbnail = Some(thumb.clone());
                content.thumb = Some(thumb);
            }
            v.caption = caption_field;
            v.streaming_sidecar = up.streaming_sidecar.clone();
            m.video_message = MessageField::some(v);
        }
        Kind::Audio => {
            let mut v = describe!(AudioMessage, up, mime);
            v.streaming_sidecar = up.streaming_sidecar.clone();
            content.file_name = Some(name);
            content.text.clear();
            m.audio_message = MessageField::some(v);
        }
        _ => {
            let mut v = describe!(DocumentMessage, up, mime);
            v.caption = caption_field;
            v.title = Some(name.clone());
            v.file_name = Some(name.clone());
            content.file_name = Some(name);
            m.document_message = MessageField::some(v);
        }
    }
    let id = ctx.client.generate_message_id().to_string();
    let copy = media::file_path(
        &ctx.paths.media(),
        chat,
        &id,
        convert::extension(kind, Some(mime)),
    );
    media::save(&copy, &data)?;
    ctx.store.with(|s| {
        let mut msg = own_message(s, chat, id.clone(), content, &m)?;
        msg.media_path = Some(copy.to_string_lossy().into_owned());
        s.insert(&msg)?;
        Ok(())
    })?;
    Ok(id)
}

async fn act(ctx: &Ctx, command: Command) -> Result<()> {
    let changed = |chat: String| {
        let _ = ctx.tx.send(Event::Changed(chat));
    };
    let load = |chat: &str, id: &str| {
        ctx.store
            .with(|s| s.message(chat, id))?
            .context("the message is gone")
    };
    match command {
        Command::PairWithPhone(phone) => {
            let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
            let result = ctx
                .client
                .pair_with_code(PairCodeOptions {
                    phone_number: digits,
                    ..Default::default()
                })
                .await;
            let _ = ctx.tx.send(match result {
                Ok(code) => Event::PairCode(code),
                Err(e) => Event::PairFailed(e.to_string()),
            });
        }
        Command::Edit { chat, id, text } => {
            let m = load(&chat, &id)?;
            let to: Jid = m.raw_chat.parse()?;
            let target = MessageRef::new(&to, MessageId::new(&id)?, None, true)?;
            ctx.client
                .edit_message(EditRequest::new(target, wa::Message::text(text.as_str())))
                .await
                .context("Edit failed")?;
            ctx.store.with(|s| s.edit(&chat, &id, "", &text))?;
            changed(chat);
        }
        Command::Delete { chat, id } => {
            let m = load(&chat, &id)?;
            if m.status <= Status::Pending {
                // Never reached anybody, so there is nothing to take back.
                ctx.store.with(|s| s.remove(&chat, &id))?;
                delete_files(m.media_path);
            } else {
                let to: Jid = m.raw_chat.parse()?;
                let target = MessageRef::new(&to, MessageId::new(&id)?, None, true)?;
                ctx.client
                    .revoke_message(&target)
                    .await
                    .context("Delete failed")?;
                delete_files(ctx.store.with(|s| s.revoke(&chat, &id, ""))?);
            }
            changed(chat);
        }
        Command::React { chat, id, emoji } => {
            let m = load(&chat, &id)?;
            let to: Jid = m.raw_chat.parse()?;
            let author: Option<Jid> = match m.from_me {
                true => None,
                false => Some(m.raw_sender.parse()?),
            };
            let target = MessageRef::new(&to, MessageId::new(&id)?, author.as_ref(), m.from_me)?;
            ctx.client
                .send_reaction(&target, &emoji)
                .await
                .context("Reaction failed")?;
            ctx.store.with(|s| s.react(&chat, &id, "", &emoji))?;
            changed(chat);
        }
        Command::Download { chat, id } => {
            let _slot = ctx.downloads.acquire().await?;
            if let Err(e) = download(ctx, load(&chat, &id)?).await {
                log::warn!("download failed: {e:#}");
                let _ = ctx.tx.send(Event::MediaFailed { chat, id });
            } else {
                changed(chat);
            }
        }
        Command::MarkRead(chat, tell) => mark_read(ctx, &chat, tell).await?,
        Command::Record => ctx.voice.record()?,
        Command::Recorded(_) => ctx.voice.cancel(),
        Command::Play {
            chat,
            id,
            path,
            from,
            speed,
            tell,
        } => {
            ctx.voice.play(chat.clone(), id.clone(), path, from, speed);
            let m = load(&chat, &id)?;
            if tell && !m.from_me && *ctx.online.borrow() {
                let (to, by): (Jid, Jid) = (m.raw_chat.parse()?, m.raw_sender.parse()?);
                let by = is_group(&chat).then_some(&by);
                if let Err(e) = ctx.client.mark_as_played(&to, by, &[&id]).await {
                    log::warn!("played receipt not sent: {e}");
                }
            }
        }
        Command::StopPlaying => ctx.voice.stop(),
        Command::Pin(chat, on) => {
            let jid: Jid = ctx.store.with(|s| s.address(&chat))?.parse()?;
            let actions = ctx.client.chat_actions();
            if on {
                actions.pin_chat(&jid).await?;
            } else {
                actions.unpin_chat(&jid).await?;
            }
            ctx.store.with(|s| s.set_pinned(&chat, on))?;
            let _ = ctx.tx.send(Event::ChatsChanged);
        }
        Command::Archive(chat, on) => {
            let jid: Jid = ctx.store.with(|s| s.address(&chat))?.parse()?;
            let actions = ctx.client.chat_actions();
            if on {
                actions.archive_chat(&jid, None).await?;
            } else {
                actions.unarchive_chat(&jid, None).await?;
            }
            ctx.store.with(|s| s.set_archived(&chat, on))?;
            let _ = ctx.tx.send(Event::ChatsChanged);
        }
        Command::Silence(chat, until) => {
            let jid: Jid = ctx.store.with(|s| s.address(&chat))?.parse()?;
            let actions = ctx.client.chat_actions();
            match until {
                0 => actions.unmute_chat(&jid).await?,
                i64::MAX => actions.mute_chat(&jid).await?,
                t => actions.mute_chat_until(&jid, t * 1000).await?,
            }
            ctx.store.with(|s| s.set_muted_until(&chat, until))?;
            let _ = ctx.tx.send(Event::ChatsChanged);
        }
        Command::MarkUnread(chat) => {
            let jid: Jid = ctx.store.with(|s| s.address(&chat))?.parse()?;
            ctx.client
                .chat_actions()
                .mark_chat_as_read(&jid, false, None)
                .await?;
            ctx.store.with(|s| s.set_unread(&chat, 1))?;
            let _ = ctx.tx.send(Event::ChatsChanged);
        }
        Command::Lookup(number) => {
            let jid: Jid = format!("{number}@s.whatsapp.net").parse()?;
            let found = ctx
                .client
                .contacts()
                .is_on_whatsapp(std::slice::from_ref(&jid))
                .await
                .context("Could not look up the number")?;
            let hit = found
                .into_iter()
                .find(|f| f.is_registered)
                .with_context(|| format!("+{number} is not on WhatsApp"))?;
            let pn = hit.pn_jid.as_ref().unwrap_or(&hit.jid).to_string();
            let chat = ctx.store.with(|s| {
                for other in [Some(&hit.jid), hit.lid.as_ref()].into_iter().flatten() {
                    s.link(&other.to_string(), &pn)?;
                }
                let jid = s.canon(&pn)?;
                let name = s.contact_name(&jid)?;
                Ok(Chat {
                    jid,
                    name,
                    ..Default::default()
                })
            })?;
            let _ = ctx.tx.send(Event::Found(chat));
        }
        Command::Schedule { chat, text, at } => {
            ctx.store.with(|s| s.schedule(&chat, &text, at))?;
            changed(chat);
        }
        Command::Unschedule(id) => {
            if let Some(l) = ctx.store.with(|s| s.unschedule(id))? {
                changed(l.chat);
            }
        }
        Command::Watch(chat) => {
            if !is_group(&chat) && *ctx.online.borrow() {
                let jid: Jid = chat.parse()?;
                if let Err(e) = ctx.client.presence().subscribe(&jid).await {
                    log::debug!("no typing updates: {e}");
                }
            }
        }
        Command::Typing { chat, active } => {
            let jid: Jid = chat.parse()?;
            let state = if active {
                ChatActivity::Typing
            } else {
                ChatActivity::Idle
            };
            if let Err(e) = ctx.client.chatstate().send(&jid, state).await {
                log::debug!("typing state not sent: {e}");
            }
        }
        Command::LoadOlder(chat) => {
            let Some(first) = ctx.store.with(|s| s.oldest(&chat))? else {
                return Ok(());
            };
            let jid: Jid = first.raw_chat.parse()?;
            ctx.client
                .fetch_message_history(&jid, &first.id, first.from_me, first.ts * 1000, 50)
                .await
                .context("Could not ask the phone for older messages")?;
        }
        Command::Vote { chat, id, options } => {
            let m = load(&chat, &id)?;
            let poll = ctx
                .store
                .with(|s| s.poll(&chat, &id))?
                .context("not a poll")?;
            let to: Jid = m.raw_chat.parse()?;
            ctx.client
                .polls()
                .vote_raw(
                    &to,
                    &id,
                    &poll_author(&ctx.client, &m)?,
                    &poll.def.secret,
                    &options,
                )
                .await
                .context("Vote not sent")?;
            let hashes: Vec<_> = options
                .iter()
                .map(|o| convert::poll_option(o).hash)
                .collect();
            let ts = chrono::Utc::now().timestamp_millis();
            ctx.store
                .with(|s| s.set_vote(&chat, &id, "", ts, &hashes))?;
            changed(chat);
        }
        Command::CreatePoll {
            chat,
            question,
            options,
            multiple,
        } => {
            let to: Jid = chat.parse()?;
            let most = if multiple { options.len() as u32 } else { 1 };
            let created = ctx
                .client
                .polls()
                .create(&to, &question, &options, most)
                .await
                .context("Poll not sent")?;
            let sent = created.send_result();
            let mut content = Content::new(Kind::Poll, question);
            content.poll = Some(PollDef {
                options: options.iter().map(|o| convert::poll_option(o)).collect(),
                selectable: if multiple { 0 } else { 1 },
                secret: created.secret().as_bytes().to_vec(),
                ..Default::default()
            });
            ctx.store.with(|s| {
                let id = sent.message_id.to_string();
                let mut m = own_message(s, &chat, id, content, &sent.message)?;
                m.raw_chat = bare(&sent.to.to_string());
                m.raw_sender = bare(&created.creator().to_string());
                m.status = Status::Sent;
                s.insert(&m)
            })?;
            changed(chat);
        }
        Command::Recover { chat, id } => {
            let m = load(&chat, &id)?;
            // The phone sends what came before a message, so ask from the next.
            let next = ctx
                .store
                .with(|s| s.next_after(&m))?
                .context("This poll can only be opened on your phone")?;
            let jid: Jid = next.raw_chat.parse()?;
            ctx.client
                .fetch_message_history(&jid, &next.id, next.from_me, next.ts * 1000, 5)
                .await
                .context("Could not ask the phone")?;
        }
        Command::Avatars(list) => {
            for jid in list {
                let _ = ctx.pictures.send(jid);
            }
        }
        Command::Call(chat) => ctx.calls.dial(chat).await?,
        Command::Answer => ctx.calls.answer().await?,
        Command::HangUp => ctx.calls.hang_up().await?,
        Command::Mute(on) => ctx.calls.mute(on).await?,
        // Handled by the callers above.
        Command::SendText { .. }
        | Command::SendFile { .. }
        | Command::Forward { .. }
        | Command::SendScheduled(_)
        | Command::Retry { .. }
        | Command::Reconnect
        | Command::Logout
        | Command::Active(_)
        | Command::Quit => {}
    }
    Ok(())
}

async fn download(ctx: &Ctx, msg: Message) -> Result<()> {
    if msg
        .media_path
        .as_ref()
        .is_some_and(|p| Path::new(p).exists())
    {
        return Ok(());
    }
    let m = wa::Message::decode_from_slice(&msg.raw)?;
    let what = convert::downloadable(&m).context("nothing to download")?;
    let limit = DownloadLimits::new(media::MAX_DOWNLOAD, media::MAX_DOWNLOAD);
    let bytes = ctx.client.download(what, limit).await?;
    let ext = convert::extension(msg.content.kind, msg.content.mime.as_deref());
    let path = media::file_path(&ctx.paths.media(), &msg.chat, &msg.id, ext);
    media::save(&path, &bytes)?;
    ctx.store
        .with(|s| s.set_media_path(&msg.chat, &msg.id, &path.to_string_lossy()))
}

async fn mark_read(ctx: &Ctx, chat: &str, tell: bool) -> Result<()> {
    if !*ctx.online.borrow() {
        // Keep the counter: the interface asks again once connected.
        return Ok(());
    }
    let unread = ctx.store.with(|s| {
        let list = s.unread_messages(chat)?;
        s.set_unread(chat, 0)?;
        Ok(list)
    })?;
    let _ = ctx.tx.send(Event::Changed(chat.to_owned()));
    // One receipt per author, as groups require.
    let mut by_author: std::collections::HashMap<(String, String), Vec<String>> =
        std::collections::HashMap::new();
    for m in unread {
        by_author
            .entry((m.raw_chat, m.raw_sender))
            .or_default()
            .push(m.id);
    }
    for ((to, author), ids) in by_author {
        let (to, author): (Jid, Jid) = (to.parse()?, author.parse()?);
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let sender = is_group(chat).then_some(&author);
        let visibility = if tell {
            ReceiptVisibility::AccountPrivacy
        } else {
            ReceiptVisibility::SelfOnly
        };
        if let Err(e) = ctx
            .client
            .mark_as_read_with_visibility(&to, sender, &ids, visibility)
            .await
        {
            log::warn!("read receipt not sent: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_start_is_tried_again() {
        let (tx, mut events) = mpsc::unbounded_channel();
        let mut tries = 0;
        let end = persist(&tx, async || {
            tries += 1;
            if tries < 3 {
                bail!("database is locked");
            }
            Ok(tries)
        })
        .await;
        assert_eq!(end, 3);
        for _ in 0..2 {
            assert!(matches!(events.try_recv(), Ok(Event::Offline)));
        }
        assert!(events.try_recv().is_err());
    }

    /// Reaches WhatsApp's servers without logging in and shuts down cleanly.
    /// Run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn server_offers_a_pairing_code() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::create(dir.path().to_owned()).unwrap();
        let (cmd, mut events) = crate::backend::spawn(paths).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut wait = async |want: fn(&Event) -> bool| {
                tokio::time::timeout(Duration::from_secs(40), async {
                    loop {
                        let e = events.recv().await.expect("backend ended early");
                        if want(&e) {
                            return;
                        }
                    }
                })
                .await
                .expect("timed out")
            };
            wait(|e| matches!(e, Event::Qr(_))).await;
            cmd.send(Command::Reconnect).unwrap();
            wait(|e| matches!(e, Event::Qr(_))).await;
            cmd.send(Command::Quit).unwrap();
            wait(|e| matches!(e, Event::Stopped)).await;
        });
    }
}

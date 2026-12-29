//! One-to-one voice calls. There is at most one at a time.

use super::sound::{self, Sound};
use super::{Event, Shared};
use crate::model::*;
use crate::store::now;
use anyhow::{Context, Result, bail};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use whatsapp_rust::async_channel;
use whatsapp_rust::prelude::*;
use whatsapp_rust::types::events::Event as Wa;
use whatsapp_rust::voip::{CallEvent, CallHandle};
use whatsapp_rust::wacore::types::call::{CallAction, IncomingCall};

const RING_TIME: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// They are calling us.
    Ringing,
    /// We are calling and they have not answered.
    Dialing,
    Connecting,
    /// Connected since this time.
    Active(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub chat: String,
    pub name: String,
    pub stage: Stage,
    pub muted: bool,
}

struct Current {
    /// Our own number for the call, to tell it from a later one.
    serial: u64,
    /// WhatsApp's id; empty until an outgoing call has one.
    id: String,
    info: Info,
    /// The event holding the offer, needed to answer.
    offer: Option<Arc<Wa>>,
    handle: Option<CallHandle>,
    /// Set to stop a call that is still being set up.
    cancel: watch::Sender<bool>,
    ringing: Option<Sound>,
}

#[derive(Clone)]
pub struct Calls {
    client: Arc<Client>,
    store: Shared,
    tx: mpsc::UnboundedSender<Event>,
    current: Arc<Mutex<Option<Current>>>,
    serial: Arc<std::sync::atomic::AtomicU64>,
}

impl Calls {
    pub fn new(client: Arc<Client>, store: Shared, tx: mpsc::UnboundedSender<Event>) -> Self {
        Self {
            client,
            store,
            tx,
            current: Arc::default(),
            serial: Arc::default(),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Option<Current>) -> R) -> R {
        f(&mut self.current.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn show(&self) {
        let info = self.with(|c| c.as_ref().map(|c| c.info.clone()));
        let _ = self.tx.send(Event::Call(info));
    }

    /// Change the call `serial` if it is still the current one.
    fn update<R>(&self, serial: u64, f: impl FnOnce(&mut Current) -> R) -> Option<R> {
        let r = self.with(|c| c.as_mut().filter(|c| c.serial == serial).map(f));
        self.show();
        r
    }

    fn take(&self, serial: u64) -> Option<Current> {
        let gone = self.with(|c| c.take_if(|c| c.serial == serial));
        self.show();
        gone
    }

    /// Reserve the one place for a call. `None` when there already is one.
    fn begin(&self, info: Info, id: &str, offer: Option<Arc<Wa>>) -> Option<Reserved> {
        let serial = 1 + self
            .serial
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (cancel, cancelled) = watch::channel(false);
        let free = self.with(|c| {
            if c.is_some() {
                return false;
            }
            *c = Some(Current {
                serial,
                id: id.to_owned(),
                info,
                offer,
                handle: None,
                cancel,
                ringing: None,
            });
            true
        });
        if free {
            self.show();
        }
        free.then_some(Reserved { serial, cancelled })
    }

    /// Leave a line about a call in the conversation.
    fn note(&self, chat: &str, id: &str, from_me: bool, text: &str, missed: bool) {
        let saved = self.store.with(|s| {
            let chat = s.canon(chat)?;
            let new = s.insert(&Message {
                chat: chat.clone(),
                id: format!("call-{id}"),
                sender: if from_me { String::new() } else { chat.clone() },
                raw_chat: chat.clone(),
                raw_sender: String::new(),
                from_me,
                ts: now(),
                content: Content::new(Kind::Notice, text),
                status: Status::Sent,
                edited: false,
                deleted: false,
                media_path: None,
                raw: Vec::new(),
                expires_at: None,
            })?;
            Ok((new, s.contact_name(&chat)?, chat))
        });
        match saved {
            Ok((new, title, chat)) => {
                let _ = self.tx.send(Event::Changed(chat.clone()));
                if new && missed {
                    let body = text.to_owned();
                    let _ = self
                        .tx
                        .send(Event::Notify(super::Notice { chat, title, body }));
                }
            }
            Err(e) => log::error!("could not save a call: {e:#}"),
        }
    }

    // ---- calls to us ------------------------------------------------------

    /// Returns quickly; called for every event in order.
    pub fn on_event(&self, event: &Arc<Wa>) -> Result<()> {
        match &**event {
            Wa::IncomingCall(c) => self.signal(event, c)?,
            Wa::MissedCall(m) => {
                self.stop_ringing(&m.call_id);
                self.note(&m.from.to_string(), &m.call_id, false, MISSED, true);
            }
            Wa::CallEndedElsewhere(e) => self.stop_ringing(&e.call_id),
            _ => {}
        }
        Ok(())
    }

    fn signal(&self, event: &Arc<Wa>, c: &IncomingCall) -> Result<()> {
        match &c.action {
            CallAction::Offer {
                call_id,
                caller_pn,
                group_jid,
                ..
            } if !c.offline && !c.call_ended => {
                if let Some(group) = group_jid {
                    let text = "Group call. Join it on your phone.";
                    self.note(&group.to_string(), call_id, false, text, false);
                    return Ok(());
                }
                let (chat, name, quiet) = self.store.with(|s| {
                    if let Some(pn) = caller_pn {
                        s.link(&c.from.to_string(), &pn.to_string())?;
                    }
                    let chat = s.canon(&c.from.to_string())?;
                    let quiet = s.chats()?.iter().any(|c| c.jid == chat && c.muted);
                    let name = s.contact_name(&chat)?;
                    Ok((chat, name, quiet))
                })?;
                let info = Info {
                    chat: chat.clone(),
                    name: name.clone(),
                    stage: Stage::Ringing,
                    muted: false,
                };
                let Some(call) = self.begin(info, call_id, Some(event.clone())) else {
                    // Busy: the caller hears it ringing, we see it as missed.
                    return Ok(());
                };
                if !quiet {
                    self.start_ringing(call.serial, true);
                }
                let _ = self.tx.send(Event::Notify(super::Notice {
                    chat,
                    title: name,
                    body: "Incoming voice call".into(),
                }));
                let calls = self.clone();
                tokio::spawn(async move {
                    // In case the end of the call never reaches us.
                    tokio::time::sleep(RING_TIME + Duration::from_secs(15)).await;
                    let still = calls.with(|c| {
                        c.as_ref()
                            .is_some_and(|c| c.serial == call.serial && c.offer.is_some())
                    });
                    if still && let Some(c) = calls.take(call.serial) {
                        calls.note(&c.info.chat, &c.id, false, MISSED, true);
                    }
                });
            }
            CallAction::Terminate { call_id, .. } => {
                // Once answered, the call's own task notices the end.
                let gone = self.with(|c| c.take_if(|c| c.id == *call_id && c.offer.is_some()));
                if let Some(c) = gone {
                    self.show();
                    self.note(&c.info.chat, call_id, false, MISSED, true);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn stop_ringing(&self, id: &str) {
        self.with(|c| c.take_if(|c| c.id == id && c.offer.is_some()));
        self.show();
    }

    fn start_ringing(&self, serial: u64, incoming: bool) {
        match sound::ring(incoming) {
            Ok(r) => {
                self.update(serial, |c| c.ringing = Some(r));
            }
            Err(e) => log::warn!("no ringing: {e:#}"),
        }
    }

    pub async fn answer(&self) -> Result<()> {
        let taken = self.with(|c| {
            let c = c.as_mut()?;
            let offer = c.offer.take()?;
            c.ringing = None;
            c.info.stage = Stage::Connecting;
            let call = Reserved {
                serial: c.serial,
                cancelled: c.cancel.subscribe(),
            };
            Some((call, offer))
        });
        self.show();
        let Some((call, offer)) = taken else {
            return Ok(());
        };
        let Wa::IncomingCall(incoming) = &*offer else {
            return Ok(());
        };
        let (mic, from_mic) = async_channel::bounded(4);
        let (to_speaker, speaker) = async_channel::bounded(8);
        let voip = self.client.voip();
        let start = voip.accept(incoming).audio(from_mic, to_speaker).start();
        let handle = start.await.context("Could not answer the call");
        self.run(call, handle, mic, speaker, false).await
    }

    // ---- calls from us ----------------------------------------------------

    pub async fn dial(&self, chat: String) -> Result<()> {
        if is_group(&chat) {
            bail!("Group calls are not supported");
        }
        let peer: Jid = chat.parse()?;
        let info = Info {
            name: self.store.with(|s| s.contact_name(&chat))?,
            chat,
            stage: Stage::Dialing,
            muted: false,
        };
        let call = self
            .begin(info, "", None)
            .context("You are already in a call")?;
        self.start_ringing(call.serial, false);
        let (mic, from_mic) = async_channel::bounded(4);
        let (to_speaker, speaker) = async_channel::bounded(8);
        let voip = self.client.voip();
        let start = voip.call(&peer).audio(from_mic, to_speaker).start();
        let handle = start.await.context("Could not call");
        self.run(call, handle, mic, speaker, true).await
    }

    /// Follow a call from setup to its end.
    async fn run(
        &self,
        mut call: Reserved,
        handle: Result<CallHandle>,
        mic: async_channel::Sender<Vec<i16>>,
        speaker: async_channel::Receiver<Vec<i16>>,
        outgoing: bool,
    ) -> Result<()> {
        let handle = match handle {
            Ok(h) => h,
            Err(e) => {
                self.take(call.serial);
                return Err(e);
            }
        };
        self.update(call.serial, |c| {
            c.id = handle.call_id().to_owned();
            c.handle = Some(handle.clone());
        });
        let mut events = handle.take_events();
        let mut check = tokio::time::interval(Duration::from_millis(200));
        let ended = handle.wait_ended();
        tokio::pin!(ended);
        let begun = tokio::time::Instant::now();
        let mut since = None;
        let mut sound = None;
        let mut problem = None;
        loop {
            tokio::select! {
                () = &mut ended => break,
                // Also true when the entry was removed, which drops the sender.
                () = stopped(&mut call.cancelled) => {
                    let report = handle.terminate().await;
                    log::info!("call ended by us: {report:?}");
                    break;
                }
                event = next(&mut events) => match event {
                    CallEvent::MediaSetupFailed(e) => problem = Some(e),
                    CallEvent::RelayAllocateFailed(_) | CallEvent::RelayAllocateTimedOut => {
                        problem = Some("no connection to WhatsApp's call servers".into());
                    }
                    CallEvent::AudioFormatMismatch { .. } => {
                        problem = Some("the other side uses an unknown sound format".into());
                    }
                    e @ (CallEvent::AudioSilent { .. } | CallEvent::AudioReceptionStalled { .. }) => {
                        log::warn!("no sound from the other side: {e:?}");
                    }
                    _ => {}
                },
                _ = check.tick() => {
                    if since.is_none() && handle.media_connected() {
                        // The microphone is off until somebody can hear it.
                        match sound::talk(mic.clone(), speaker.clone()) {
                            Ok(s) => sound = Some(s),
                            Err(e) => {
                                problem = Some(format!("{e:#}"));
                                handle.terminate().await;
                                break;
                            }
                        }
                        let t = now();
                        since = Some(t);
                        self.update(call.serial, |c| {
                            c.ringing = None;
                            c.info.stage = Stage::Active(t);
                        });
                    } else if since.is_none() && begun.elapsed() > RING_TIME {
                        handle.terminate().await;
                        break;
                    }
                }
            }
        }
        drop(sound);
        log::info!("call statistics: {:?}", handle.media_stats());
        if let Some(c) = self.take(call.serial) {
            let text = match since {
                Some(t) => {
                    let s = (now() - t).max(0);
                    format!("Voice call, {}:{:02}", s / 60, s % 60)
                }
                None if outgoing => "Voice call, not answered".into(),
                None => "Voice call, not connected".into(),
            };
            self.note(&c.info.chat, handle.call_id(), outgoing, &text, false);
        }
        match problem {
            Some(p) => bail!("Call failed: {p}"),
            None => Ok(()),
        }
    }

    // ---- controls ---------------------------------------------------------

    /// Hang up, or decline a call that is still ringing.
    pub async fn hang_up(&self) -> Result<()> {
        let declined = self.with(|c| {
            if let Some(c) = c.as_ref() {
                let _ = c.cancel.send(true);
            }
            c.take_if(|c| c.offer.is_some())
        });
        self.show();
        if let Some(c) = declined
            && let Some(Wa::IncomingCall(incoming)) = c.offer.as_deref()
        {
            self.note(&c.info.chat, &c.id, false, "Voice call, declined", false);
            self.client
                .voip()
                .reject(incoming)
                .await
                .context("Could not decline the call")?;
        }
        Ok(())
    }

    pub async fn mute(&self, on: bool) -> Result<()> {
        let handle = self.with(|c| c.as_ref().and_then(|c| Some((c.serial, c.handle.clone()?))));
        let Some((serial, handle)) = handle else {
            return Ok(());
        };
        let told = handle.set_muted(on).await;
        // What matters is whether the microphone is really off.
        let muted = handle.is_muted();
        self.update(serial, |c| c.info.muted = muted);
        told.context("Could not tell the other side about the microphone")
    }

    /// End a call before the connection closes.
    pub async fn close(&self) {
        if self.with(|c| c.is_none()) {
            return;
        }
        let _ = self.hang_up().await;
        for _ in 0..20 {
            if self.with(|c| c.is_none()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

const MISSED: &str = "Missed voice call";

struct Reserved {
    serial: u64,
    cancelled: watch::Receiver<bool>,
}

async fn stopped(cancelled: &mut watch::Receiver<bool>) {
    let _ = cancelled.wait_for(|stop| *stop).await;
}

/// The next event, or never once there are no more.
async fn next(events: &mut Option<whatsapp_rust::voip::CallEvents>) -> CallEvent {
    if let Some(e) = events {
        if let Ok(event) = e.recv().await {
            return event;
        }
        *events = None;
    }
    std::future::pending().await
}

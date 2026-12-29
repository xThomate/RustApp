//! Writes incoming protocol data to the store and reports what changed.

use super::convert::{self, Parsed};
use crate::model::*;
use crate::store::{Store, now, preview};
use anyhow::Result;
use whatsapp_rust::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;

/// Who sent a message and where, with addresses as the server gave them.
#[derive(Debug, Clone, Default)]
pub struct Envelope {
    pub chat: String,
    pub sender: String,
    pub from_me: bool,
    pub id: String,
    pub ts: i64,
    pub push_name: String,
    /// Disappearing-message timer in seconds, 0 for none.
    pub expiration: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub chat: String,
    pub title: String,
    pub body: String,
}

/// Broadcast lists, status posts and channels are out of scope.
pub fn is_chat(jid: &str) -> bool {
    ["@s.whatsapp.net", "@lid", "@g.us"]
        .iter()
        .any(|s| jid.ends_with(s))
}

fn build(
    s: &Store,
    e: &Envelope,
    content: Content,
    raw: Vec<u8>,
    status: Status,
) -> Result<Message> {
    let sender = if e.from_me {
        String::new()
    } else {
        s.canon(&e.sender)?
    };
    Ok(Message {
        chat: s.canon(&e.chat)?,
        id: e.id.clone(),
        sender,
        raw_chat: bare(&e.chat),
        raw_sender: bare(&e.sender),
        from_me: e.from_me,
        ts: e.ts,
        content,
        status,
        edited: false,
        deleted: false,
        media_path: None,
        raw,
        expires_at: (e.expiration > 0).then(|| e.ts + i64::from(e.expiration)),
    })
}

/// Canonical quote author, with our own address turned into "".
fn fix_quote(s: &Store, c: &mut Content) -> Result<()> {
    if let Some(q) = &mut c.quote {
        q.sender = s.canon(&q.sender)?;
        if s.meta("account")?.as_deref() == Some(q.sender.as_str()) {
            q.sender.clear();
        }
    }
    Ok(())
}

pub fn prepare(s: &Store, m: &wa::Message, mut c: Content) -> Result<Content> {
    fix_quote(s, &mut c)?;
    c.text = convert::name_mentions(m, &c.text, |jid| {
        let name = s.contact_name(jid).ok()?;
        (name != "Unknown contact").then_some(name)
    });
    Ok(c)
}

/// Store one live message. Safe to repeat: the server redelivers.
/// Returns media files to delete and a notification to show.
pub fn live(s: &Store, e: &Envelope, m: &wa::Message) -> Result<(Option<Notice>, Option<String>)> {
    if !is_chat(&e.chat) {
        return Ok((None, None));
    }
    if !e.from_me {
        s.set_push_name(&e.sender, &e.push_name)?;
    }
    let chat = s.canon(&e.chat)?;
    let by = if e.from_me {
        String::new()
    } else {
        s.canon(&e.sender)?
    };
    match convert::parse(m) {
        // Votes need the network client to decrypt; see `session::votes`.
        Parsed::Ignore | Parsed::Vote { .. } => {}
        Parsed::Edit { id, text } => {
            s.edit(&chat, &id, &by, &text)?;
        }
        Parsed::Revoke { id } => return Ok((None, s.revoke(&chat, &id, &by)?)),
        Parsed::Reaction { id, emoji } => s.react(&chat, &id, &by, &emoji)?,
        Parsed::Timer { seconds } => {
            s.ensure_chat(&chat)?;
            s.set_ephemeral(&chat, seconds)?;
        }
        Parsed::Content(c) => {
            let c = prepare(s, m, *c)?;
            // View-once media stays unreadable, so do not keep its keys either.
            let raw = match c.kind {
                Kind::Notice => Vec::new(),
                _ => m.encode_to_vec(),
            };
            let line = preview(c.kind, &c.text, c.file_name.as_deref(), false);
            let msg = build(s, e, c, raw, Status::Sent)?;
            let filled = s.message(&chat, &e.id)?.is_some();
            if s.insert(&msg)? && !e.from_me {
                if !filled {
                    s.add_unread(&chat)?;
                }
                return Ok((Some(notice(s, &chat, &by, line)?), None));
            }
            if e.from_me {
                // Answering from the phone means the chat was read there.
                s.set_unread(&chat, 0)?;
            }
        }
    }
    Ok((None, None))
}

fn notice(s: &Store, chat: &str, by: &str, line: String) -> Result<Notice> {
    let who = s.contact_name(by)?;
    if !is_group(chat) {
        return Ok(Notice {
            chat: chat.into(),
            title: who,
            body: line,
        });
    }
    let group = s.chats()?.into_iter().find(|c| c.jid == chat);
    Ok(Notice {
        chat: chat.into(),
        title: group.map_or_else(|| "Group".into(), |g| g.name),
        body: format!("{who}: {line}"),
    })
}

pub fn undecryptable(s: &Store, e: &Envelope) -> Result<()> {
    if !is_chat(&e.chat) || e.from_me {
        return Ok(());
    }
    let msg = build(s, e, Content::new(Kind::Waiting, ""), vec![], Status::Sent)?;
    if s.insert(&msg)? {
        s.add_unread(&msg.chat)?;
    }
    Ok(())
}

/// Store one conversation from history sync.
pub fn conversation(s: &Store, c: &wa::Conversation, bootstrap: bool) -> Result<()> {
    if !is_chat(&c.id) {
        return Ok(());
    }
    for other in [&c.pn_jid, &c.lid_jid].into_iter().flatten() {
        s.link(&c.id, other)?;
    }
    let chat = s.canon(&c.id)?;
    let is_new = s.ensure_chat(&chat)?;
    if is_new || bootstrap {
        s.set_unread(&chat, c.unread_count.unwrap_or(0))?;
        s.set_pinned(&chat, c.pinned.unwrap_or(0) > 0)?;
        s.set_archived(&chat, c.archived.unwrap_or(false))?;
        s.set_muted_until(&chat, mute_secs(c.mute_end_time.unwrap_or(0) as i64))?;
        s.set_ephemeral(&chat, c.ephemeral_expiration.unwrap_or(0))?;
    }
    if let Some(name) = c.name.as_ref().or(c.display_name.as_ref()) {
        s.set_chat_name(&chat, name)?;
    }
    for item in &c.messages {
        if let Some(w) = item.message.as_option() {
            history_message(s, &c.id, w)?;
        }
    }
    let ts = c
        .conversation_timestamp
        .or(c.last_msg_timestamp)
        .unwrap_or(0);
    s.touch(&chat, ts as i64)
}

/// Accept a time in seconds or milliseconds.
pub fn seconds(t: i64) -> i64 {
    if t > 99_999_999_999 { t / 1000 } else { t }
}

/// Mute times arrive in seconds or milliseconds; -1 means forever.
pub fn mute_secs(end: i64) -> i64 {
    match end {
        i64::MIN..=-1 => i64::MAX,
        0..=99_999_999_999 => end,
        _ => end / 1000,
    }
}

fn history_message(s: &Store, chat: &str, w: &wa::WebMessageInfo) -> Result<()> {
    let (Some(key), Some(m)) = (w.key.as_option(), w.message.as_option()) else {
        return Ok(());
    };
    let Some(id) = key.id.clone() else {
        return Ok(());
    };
    let from_me = key.from_me.unwrap_or(false);
    let sender = w
        .participant
        .clone()
        .or_else(|| key.participant.clone())
        .unwrap_or_else(|| if from_me { String::new() } else { chat.into() });
    let e = Envelope {
        chat: chat.into(),
        sender,
        from_me,
        id: id.clone(),
        ts: w.message_timestamp.unwrap_or(0) as i64,
        push_name: w.push_name.clone().unwrap_or_default(),
        expiration: w.ephemeral_duration.unwrap_or(0),
    };
    if !from_me {
        s.set_push_name(&e.sender, &e.push_name)?;
    }
    if e.expiration > 0 && e.ts + i64::from(e.expiration) <= now() {
        return Ok(());
    }
    let canon = s.canon(chat)?;
    match convert::parse(m) {
        Parsed::Content(c) => {
            let mut c = prepare(s, m, *c)?;
            if let Some(p) = c.poll.as_mut().filter(|p| p.secret.is_empty()) {
                p.secret = w.message_secret.clone().unwrap_or_default().to_vec();
            }
            let raw = if c.kind == Kind::Notice {
                vec![]
            } else {
                m.encode_to_vec()
            };
            let status = convert::history_status(w.status);
            s.insert(&build(s, &e, c, raw, status)?)?;
        }
        // Older chunks can arrive after the message they refer to.
        Parsed::Edit { id, text } => {
            let by = if from_me {
                String::new()
            } else {
                s.canon(&e.sender)?
            };
            s.edit(&canon, &id, &by, &text)?;
        }
        _ => {}
    }
    for u in &w.poll_updates {
        let (Some(k), Some(v)) = (u.poll_update_message_key.as_option(), u.vote.as_option()) else {
            continue;
        };
        let by = if k.from_me.unwrap_or(false) {
            String::new()
        } else {
            s.canon(k.participant.as_deref().unwrap_or(chat))?
        };
        let hashes: Vec<Vec<u8>> = v.selected_options.iter().map(|h| h.to_vec()).collect();
        s.set_vote(
            &canon,
            &id,
            &by,
            u.sender_timestamp_ms.unwrap_or(0),
            &hashes,
        )?;
    }
    for r in &w.reactions {
        let Some(k) = r.key.as_option() else { continue };
        let by = if k.from_me.unwrap_or(false) {
            String::new()
        } else {
            s.canon(k.participant.as_deref().unwrap_or(chat))?
        };
        s.react(&canon, &id, &by, r.text.as_deref().unwrap_or(""))?;
    }
    Ok(())
}

pub fn history_names(s: &Store, h: &wa::HistorySync) -> Result<()> {
    for m in &h.phone_number_to_lid_mappings {
        if let (Some(pn), Some(lid)) = (&m.pn_jid, &m.lid_jid) {
            s.link(pn, lid)?;
        }
    }
    for p in &h.pushnames {
        if let (Some(id), Some(name)) = (&p.id, &p.pushname) {
            s.set_push_name(id, name)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::prelude::MessageBuilderExt;
    use whatsapp_rust::protobuf::MessageField;

    const ANA: &str = "15550001@s.whatsapp.net";

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("t.db")).unwrap();
        (d, s)
    }

    fn from_ana(id: &str) -> Envelope {
        Envelope {
            chat: ANA.into(),
            sender: "15550001:3@s.whatsapp.net".into(),
            id: id.into(),
            ts: now(),
            push_name: "Ana".into(),
            ..Default::default()
        }
    }

    #[test]
    fn live_message_notifies_once() {
        let (_d, s) = store();
        let m = wa::Message::text("hello");
        let (n, _) = live(&s, &from_ana("a"), &m).unwrap();
        assert_eq!(
            n,
            Some(Notice {
                chat: ANA.into(),
                title: "Ana".into(),
                body: "hello".into()
            })
        );
        assert_eq!(live(&s, &from_ana("a"), &m).unwrap(), (None, None));
        assert_eq!(s.chats().unwrap()[0].unread, 1);
    }

    #[test]
    fn retry_after_failed_decryption_counts_once() {
        let (_d, s) = store();
        undecryptable(&s, &from_ana("a")).unwrap();
        live(&s, &from_ana("a"), &wa::Message::text("late")).unwrap();
        let c = &s.chats().unwrap()[0];
        assert_eq!((c.unread, c.last_text.as_str()), (1, "late"));
    }

    #[test]
    fn status_posts_and_channels_are_skipped() {
        let (_d, s) = store();
        for chat in ["status@broadcast", "123@newsletter"] {
            let e = Envelope {
                chat: chat.into(),
                ..from_ana("a")
            };
            live(&s, &e, &wa::Message::text("x")).unwrap();
        }
        assert!(s.chats().unwrap().is_empty());
    }

    #[test]
    fn disappearing_messages_get_a_deadline() {
        let (_d, s) = store();
        let e = Envelope {
            expiration: 60,
            ..from_ana("a")
        };
        live(&s, &e, &wa::Message::text("x")).unwrap();
        assert_eq!(
            s.message(ANA, "a").unwrap().unwrap().expires_at,
            Some(e.ts + 60)
        );
    }

    #[test]
    fn history_merges_identities_and_keeps_state() {
        let (_d, s) = store();
        let mut key = wa::MessageKey::default();
        key.id = Some("h1".into());
        key.from_me = Some(true);
        let mut w = wa::WebMessageInfo::default();
        w.key = MessageField::some(key);
        w.message = MessageField::some(wa::Message::text("old"));
        w.message_timestamp = Some(100);
        w.status = Some(wa::web_message_info::Status::READ);
        let mut item = wa::HistorySyncMsg::default();
        item.message = MessageField::some(w);
        let mut c = wa::Conversation::default();
        c.id = "77@lid".into();
        c.pn_jid = Some(ANA.into());
        c.unread_count = Some(3);
        c.pinned = Some(5);
        c.messages = vec![item];
        conversation(&s, &c, true).unwrap();
        // A later chunk must not bring back an unread count already cleared.
        s.set_unread(ANA, 0).unwrap();
        conversation(&s, &c, false).unwrap();
        let chats = s.chats().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(
            (chats[0].jid.as_str(), chats[0].unread, chats[0].pinned),
            (ANA, 0, true)
        );
        assert_eq!(s.message(ANA, "h1").unwrap().unwrap().status, Status::Read);
    }

    #[test]
    fn mute_units() {
        assert_eq!(mute_secs(-1), i64::MAX);
        assert_eq!(mute_secs(0), 0);
        assert_eq!(mute_secs(1_900_000_000), 1_900_000_000);
        assert_eq!(mute_secs(1_900_000_000_000), 1_900_000_000);
    }
}

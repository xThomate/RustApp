//! Local chat history in SQLite. The protocol library keeps its own session
//! database; this one only holds what the interface shows.
//!
//! WhatsApp addresses the same person by phone number (`@s.whatsapp.net`) or
//! by an opaque id (`@lid`). Rows are stored under one canonical address, the
//! phone number once it is known, and merged when a mapping is learned.

use crate::model::*;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row as SqlRow, params};
use std::path::Path;

pub struct Store {
    db: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chats(
  jid TEXT PRIMARY KEY, name TEXT, last_ts INTEGER NOT NULL DEFAULT 0,
  unread INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0,
  archived INTEGER NOT NULL DEFAULT 0, mute_until INTEGER NOT NULL DEFAULT 0,
  ephemeral INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS messages(
  chat TEXT NOT NULL, id TEXT NOT NULL, sender TEXT NOT NULL,
  raw_chat TEXT NOT NULL, raw_sender TEXT NOT NULL,
  from_me INTEGER NOT NULL, ts INTEGER NOT NULL, kind INTEGER NOT NULL,
  text TEXT NOT NULL, folded TEXT NOT NULL, file_name TEXT, mime TEXT, size INTEGER,
  thumb BLOB, quote_id TEXT, quote_sender TEXT, quote_text TEXT,
  status INTEGER NOT NULL, edited INTEGER NOT NULL DEFAULT 0,
  deleted INTEGER NOT NULL DEFAULT 0, media_path TEXT, raw BLOB NOT NULL,
  expires_at INTEGER, PRIMARY KEY(chat, id));
CREATE INDEX IF NOT EXISTS messages_by_time ON messages(chat, ts);
CREATE INDEX IF NOT EXISTS messages_by_id ON messages(id);
CREATE INDEX IF NOT EXISTS messages_expiry ON messages(expires_at) WHERE expires_at IS NOT NULL;
CREATE TABLE IF NOT EXISTS reactions(
  chat TEXT NOT NULL, msg_id TEXT NOT NULL, sender TEXT NOT NULL,
  emoji TEXT NOT NULL, PRIMARY KEY(chat, msg_id, sender));
CREATE TABLE IF NOT EXISTS contacts(jid TEXT PRIMARY KEY, full_name TEXT, push_name TEXT);
CREATE TABLE IF NOT EXISTS lids(lid TEXT PRIMARY KEY, pn TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS polls(
  chat TEXT NOT NULL, msg_id TEXT NOT NULL, selectable INTEGER NOT NULL,
  secret BLOB NOT NULL, hide_names INTEGER NOT NULL, ends_at INTEGER,
  PRIMARY KEY(chat, msg_id));
CREATE TABLE IF NOT EXISTS poll_options(
  chat TEXT NOT NULL, msg_id TEXT NOT NULL, idx INTEGER NOT NULL,
  name TEXT NOT NULL, hash BLOB NOT NULL, PRIMARY KEY(chat, msg_id, idx));
-- hashes: the chosen options' 32-byte hashes, joined; empty after unvoting.
CREATE TABLE IF NOT EXISTS poll_votes(
  chat TEXT NOT NULL, msg_id TEXT NOT NULL, voter TEXT NOT NULL,
  ts INTEGER NOT NULL, hashes BLOB NOT NULL, PRIMARY KEY(chat, msg_id, voter));
CREATE TRIGGER IF NOT EXISTS poll_cleanup AFTER DELETE ON messages BEGIN
  DELETE FROM polls WHERE chat=old.chat AND msg_id=old.id;
  DELETE FROM poll_options WHERE chat=old.chat AND msg_id=old.id;
  DELETE FROM poll_votes WHERE chat=old.chat AND msg_id=old.id;
END;
-- An empty path records that there is no picture we may see.
CREATE TABLE IF NOT EXISTS avatars(
  jid TEXT PRIMARY KEY, pic_id TEXT NOT NULL, path TEXT NOT NULL, checked INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS scheduled(
  id INTEGER PRIMARY KEY, chat TEXT NOT NULL, text TEXT NOT NULL, at INTEGER NOT NULL);
PRAGMA user_version = 4;
";

const MSG_COLS: &str = "chat,id,sender,raw_chat,raw_sender,from_me,ts,kind,text,file_name,mime,\
size,thumb,quote_id,quote_sender,quote_text,status,edited,deleted,media_path,raw,expires_at";

fn read_message(r: &SqlRow) -> rusqlite::Result<Message> {
    let quote_id: Option<String> = r.get(13)?;
    Ok(Message {
        chat: r.get(0)?,
        id: r.get(1)?,
        sender: r.get(2)?,
        raw_chat: r.get(3)?,
        raw_sender: r.get(4)?,
        from_me: r.get(5)?,
        ts: r.get(6)?,
        content: Content {
            kind: Kind::from_i64(r.get(7)?),
            text: r.get(8)?,
            file_name: r.get(9)?,
            mime: r.get(10)?,
            size: r.get::<_, Option<i64>>(11)?.map(|v| v as u64),
            thumb: r.get(12)?,
            quote: match quote_id {
                Some(id) => Some(Quote {
                    id,
                    sender: r.get::<_, Option<String>>(14)?.unwrap_or_default(),
                    text: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
                }),
                None => None,
            },
            poll: None,
        },
        status: Status::from_i64(r.get(16)?),
        edited: r.get(17)?,
        deleted: r.get(18)?,
        media_path: r.get(19)?,
        raw: r.get(20)?,
        expires_at: r.get(21)?,
    })
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "FULL")?;
        // Overwrite deleted rows, so expired and logged-out chats are gone.
        db.pragma_update(None, "secure_delete", "ON")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        db.execute_batch(SCHEMA)?;
        if version < 4 {
            // Earlier versions gave up on some pictures too easily.
            db.execute("UPDATE avatars SET checked=0 WHERE path=''", [])?;
        }
        Ok(Self { db })
    }

    /// Run `f` in one transaction: all of it is saved, or none.
    pub fn batch<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let tx = self.db.unchecked_transaction()?;
        let out = f(self)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)",
            [key, value],
        )?;
        Ok(())
    }

    pub fn wipe(&self) -> Result<()> {
        self.batch(|s| {
            Ok(s.db.execute_batch(
                "DELETE FROM chats; DELETE FROM messages; DELETE FROM reactions;
                 DELETE FROM contacts; DELETE FROM lids; DELETE FROM meta;
                 DELETE FROM polls; DELETE FROM poll_options; DELETE FROM poll_votes;
                 DELETE FROM avatars; DELETE FROM scheduled;",
            )?)
        })?;
        self.db
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    // ---- identity -------------------------------------------------------

    pub fn canon(&self, jid: &str) -> Result<String> {
        let jid = bare(jid);
        if !jid.ends_with("@lid") {
            return Ok(jid);
        }
        Ok(self
            .db
            .prepare_cached("SELECT pn FROM lids WHERE lid=?1")?
            .query_row([&jid], |r| r.get(0))
            .optional()?
            .unwrap_or(jid))
    }

    /// Record that a `@lid` and a phone address are the same person, moving
    /// anything already filed under the lid. Arguments may come in any order.
    pub fn link(&self, a: &str, b: &str) -> Result<()> {
        let (a, b) = (bare(a), bare(b));
        let (lid, pn) = match (a.ends_with("@lid"), b.ends_with("@lid")) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            _ => return Ok(()),
        };
        if !pn.ends_with("@s.whatsapp.net") || self.canon(&lid)? == pn {
            return Ok(());
        }
        let db = &self.db;
        let p = [&lid, &pn];
        db.execute("INSERT OR REPLACE INTO lids(lid,pn) VALUES(?1,?2)", p)?;
        db.execute(
            "INSERT INTO chats(jid,name,last_ts,unread,pinned,archived,mute_until,ephemeral)
             SELECT ?2,name,last_ts,unread,pinned,archived,mute_until,ephemeral FROM chats WHERE jid=?1
             ON CONFLICT(jid) DO UPDATE SET last_ts=max(last_ts,excluded.last_ts),
               unread=unread+excluded.unread, pinned=max(pinned,excluded.pinned),
               ephemeral=max(ephemeral,excluded.ephemeral), name=coalesce(name,excluded.name)",
            p,
        )?;
        db.execute("DELETE FROM chats WHERE jid=?1", [&lid])?;
        for (table, col) in [
            ("messages", "chat"),
            ("messages", "sender"),
            ("messages", "quote_sender"),
            ("reactions", "chat"),
            ("reactions", "sender"),
            ("polls", "chat"),
            ("poll_options", "chat"),
            ("poll_votes", "chat"),
            ("poll_votes", "voter"),
            ("avatars", "jid"),
            ("scheduled", "chat"),
        ] {
            db.execute(
                &format!("UPDATE OR IGNORE {table} SET {col}=?2 WHERE {col}=?1"),
                p,
            )?;
            // Whatever could not move already exists under the phone address.
            db.execute(&format!("DELETE FROM {table} WHERE {col}=?1"), [&lid])?;
        }
        db.execute(
            "INSERT INTO contacts(jid,full_name,push_name)
             SELECT ?2,full_name,push_name FROM contacts WHERE jid=?1
             ON CONFLICT(jid) DO UPDATE SET full_name=coalesce(full_name,excluded.full_name),
               push_name=coalesce(push_name,excluded.push_name)",
            p,
        )?;
        db.execute("DELETE FROM contacts WHERE jid=?1", [&lid])?;
        Ok(())
    }

    pub fn set_push_name(&self, jid: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name == "-" {
            return Ok(());
        }
        self.db.execute(
            "INSERT INTO contacts(jid,push_name) VALUES(?1,?2)
             ON CONFLICT(jid) DO UPDATE SET push_name=excluded.push_name",
            [&self.canon(jid)?, name],
        )?;
        Ok(())
    }

    pub fn set_full_name(&self, jid: &str, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Ok(());
        }
        self.db.execute(
            "INSERT INTO contacts(jid,full_name) VALUES(?1,?2)
             ON CONFLICT(jid) DO UPDATE SET full_name=excluded.full_name",
            [&self.canon(jid)?, name.trim()],
        )?;
        Ok(())
    }

    pub fn contact_name(&self, jid: &str) -> Result<String> {
        let jid = self.canon(jid)?;
        let known: Option<Option<String>> = self
            .db
            .prepare_cached("SELECT coalesce(full_name,push_name) FROM contacts WHERE jid=?1")?
            .query_row([&jid], |r| r.get(0))
            .optional()?;
        Ok(known.flatten().unwrap_or_else(|| fallback_name(&jid)))
    }

    // ---- chats ----------------------------------------------------------

    /// Returns true when the chat did not exist yet.
    pub fn ensure_chat(&self, jid: &str) -> Result<bool> {
        Ok(self
            .db
            .execute("INSERT OR IGNORE INTO chats(jid) VALUES(?1)", [jid])?
            > 0)
    }

    pub fn set_chat_name(&self, jid: &str, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Ok(());
        }
        self.db.execute(
            "UPDATE chats SET name=?2 WHERE jid=?1",
            [&self.canon(jid)?, name.trim()],
        )?;
        Ok(())
    }

    fn set_chat(&self, col: &str, jid: &str, v: i64) -> Result<()> {
        self.db.execute(
            &format!("UPDATE chats SET {col}=?2 WHERE jid=?1"),
            params![self.canon(jid)?, v],
        )?;
        Ok(())
    }

    pub fn set_unread(&self, jid: &str, n: u32) -> Result<()> {
        self.set_chat("unread", jid, n.into())
    }
    pub fn set_pinned(&self, jid: &str, v: bool) -> Result<()> {
        self.set_chat("pinned", jid, v.into())
    }
    pub fn set_archived(&self, jid: &str, v: bool) -> Result<()> {
        self.set_chat("archived", jid, v.into())
    }
    /// Unix seconds; `i64::MAX` means forever and 0 means not muted.
    pub fn set_muted_until(&self, jid: &str, until: i64) -> Result<()> {
        self.set_chat("mute_until", jid, until)
    }
    pub fn set_ephemeral(&self, jid: &str, secs: u32) -> Result<()> {
        self.set_chat("ephemeral", jid, secs.into())
    }

    pub fn ephemeral(&self, jid: &str) -> Result<u32> {
        Ok(self
            .db
            .query_row("SELECT ephemeral FROM chats WHERE jid=?1", [jid], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0))
    }

    /// Make sure a chat with activity but no stored message still sorts.
    pub fn touch(&self, jid: &str, ts: i64) -> Result<()> {
        self.db.execute(
            "UPDATE chats SET last_ts=max(last_ts,?2) WHERE jid=?1",
            params![jid, ts],
        )?;
        Ok(())
    }

    pub fn delete_chat(&self, jid: &str) -> Result<()> {
        let jid = self.canon(jid)?;
        self.db
            .execute("DELETE FROM messages WHERE chat=?1", [&jid])?;
        self.db
            .execute("DELETE FROM reactions WHERE chat=?1", [&jid])?;
        self.db.execute("DELETE FROM chats WHERE jid=?1", [&jid])?;
        Ok(())
    }

    pub fn chats(&self) -> Result<Vec<Chat>> {
        let mut st = self.db.prepare_cached(
            "SELECT c.jid, c.name, k.full_name, k.push_name, c.last_ts, c.unread, c.pinned,
                    c.archived, c.mute_until > ?1,
                    m.kind, m.text, m.from_me, m.sender, m.deleted, m.file_name
             FROM chats c LEFT JOIN contacts k ON k.jid=c.jid
             LEFT JOIN messages m ON m.rowid=(
               SELECT rowid FROM messages WHERE chat=c.jid ORDER BY ts DESC, rowid DESC LIMIT 1)
             WHERE c.last_ts > 0
             ORDER BY c.pinned DESC, c.last_ts DESC",
        )?;
        let rows = st.query_map([now()], |r| {
            let jid: String = r.get(0)?;
            let chat_name: Option<String> = r.get(1)?;
            let full: Option<String> = r.get(2)?;
            let push: Option<String> = r.get(3)?;
            let name = if is_group(&jid) {
                chat_name
            } else {
                full.or(chat_name).or(push)
            };
            let mut last = String::new();
            let mut author = String::new();
            if let Some(kind) = r.get::<_, Option<i64>>(9)? {
                let text: String = r.get(10)?;
                let from_me: bool = r.get(11)?;
                last = preview(
                    Kind::from_i64(kind),
                    &text,
                    r.get::<_, Option<String>>(14)?.as_deref(),
                    r.get(13)?,
                );
                if from_me {
                    author = "You".into();
                } else if is_group(&jid) {
                    author = r.get(12)?;
                }
            }
            let chat = Chat {
                name: name.unwrap_or_else(|| fallback_name(&jid)),
                jid,
                last_ts: r.get(4)?,
                last_text: last,
                unread: r.get(5)?,
                pinned: r.get(6)?,
                archived: r.get(7)?,
                muted: r.get(8)?,
            };
            Ok((chat, author))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (mut chat, author) = row?;
            if !author.is_empty() {
                let who = if author.contains('@') {
                    self.contact_name(&author)?
                } else {
                    author
                };
                chat.last_text = format!("{who}: {}", chat.last_text);
            }
            out.push(chat);
        }
        Ok(out)
    }

    // ---- messages -------------------------------------------------------

    /// Save a message unless we already have it. A `Waiting` placeholder is
    /// replaced by the real content. Returns true if the row is new or filled.
    pub fn insert(&self, m: &Message) -> Result<bool> {
        self.ensure_chat(&m.chat)?;
        let c = &m.content;
        let q = c.quote.as_ref();
        let n = self
            .db
            .prepare_cached(&format!(
                "INSERT INTO messages({MSG_COLS},folded) VALUES
                 (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)
                 ON CONFLICT(chat,id) DO UPDATE SET kind=excluded.kind, text=excluded.text,
                   folded=excluded.folded, file_name=excluded.file_name, mime=excluded.mime,
                   size=excluded.size, thumb=excluded.thumb, quote_id=excluded.quote_id,
                   quote_sender=excluded.quote_sender, quote_text=excluded.quote_text,
                   raw=excluded.raw, expires_at=excluded.expires_at
                 WHERE messages.deleted=0 AND ((messages.kind=7 AND excluded.kind<>7)
                   OR (messages.kind=6 AND excluded.kind=8))"
            ))?
            .execute(params![
                m.chat, m.id, m.sender, m.raw_chat, m.raw_sender, m.from_me, m.ts,
                c.kind.as_i64(), c.text, c.file_name, c.mime, c.size.map(|v| v as i64), c.thumb,
                q.map(|q| &q.id), q.map(|q| &q.sender), q.map(|q| &q.text),
                m.status.as_i64(), m.edited, m.deleted, m.media_path, m.raw, m.expires_at,
                c.text.to_lowercase(),
            ])?;
        if let (true, Some(p)) = (n > 0, &c.poll) {
            self.save_poll(&m.chat, &m.id, p)?;
        }
        self.touch(&m.chat, m.ts)?;
        Ok(n > 0)
    }

    fn save_poll(&self, chat: &str, id: &str, p: &PollDef) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO polls VALUES(?1,?2,?3,?4,?5,?6)",
            params![chat, id, p.selectable, p.secret, p.hide_names, p.ends_at],
        )?;
        for (i, o) in p.options.iter().enumerate() {
            self.db.execute(
                "INSERT OR REPLACE INTO poll_options VALUES(?1,?2,?3,?4,?5)",
                params![chat, id, i as i64, o.name, o.hash],
            )?;
        }
        Ok(())
    }

    /// Replace what `voter` ("" for us) chose, unless we know a newer vote.
    pub fn set_vote(
        &self,
        chat: &str,
        id: &str,
        voter: &str,
        ts: i64,
        hashes: &[Vec<u8>],
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO poll_votes VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(chat,msg_id,voter) DO UPDATE SET ts=excluded.ts, hashes=excluded.hashes
             WHERE excluded.ts>=poll_votes.ts",
            params![chat, id, voter, ts, hashes.concat()],
        )?;
        Ok(())
    }

    pub fn poll(&self, chat: &str, id: &str) -> Result<Option<Poll>> {
        let def = self
            .db
            .prepare_cached(
                "SELECT selectable,secret,hide_names,ends_at FROM polls WHERE chat=?1 AND msg_id=?2",
            )?
            .query_row([chat, id], |r| {
                Ok(PollDef {
                    options: Vec::new(),
                    selectable: r.get(0)?,
                    secret: r.get(1)?,
                    hide_names: r.get(2)?,
                    ends_at: r.get(3)?,
                })
            })
            .optional()?;
        let Some(mut def) = def else {
            return Ok(None);
        };
        def.options = self
            .db
            .prepare_cached(
                "SELECT name,hash FROM poll_options WHERE chat=?1 AND msg_id=?2 ORDER BY idx",
            )?
            .query_map([chat, id], |r| {
                Ok(PollOptionDef {
                    name: r.get(0)?,
                    hash: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut poll = Poll {
            votes: vec![Vec::new(); def.options.len()],
            def,
            ..Default::default()
        };
        let mut st = self.db.prepare_cached(
            "SELECT voter,hashes FROM poll_votes WHERE chat=?1 AND msg_id=?2 ORDER BY ts",
        )?;
        let votes = st.query_map([chat, id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        for vote in votes {
            let (voter, hashes) = vote?;
            let mut counted = false;
            for (i, o) in poll.def.options.iter().enumerate() {
                if hashes.chunks(32).any(|h| h == o.hash) {
                    counted = true;
                    if voter.is_empty() {
                        poll.mine.push(i);
                        poll.votes[i].push("You".into());
                    } else {
                        poll.votes[i].push(self.contact_name(&voter)?);
                    }
                }
            }
            poll.voters += usize::from(counted);
        }
        Ok(Some(poll))
    }

    /// The message right after this one, used to ask the phone for it again.
    pub fn next_after(&self, m: &Message) -> Result<Option<Message>> {
        Ok(self
            .db
            .query_row(
                &format!(
                    "SELECT {MSG_COLS} FROM messages WHERE chat=?1 AND ts>?2 ORDER BY ts LIMIT 1"
                ),
                params![m.chat, m.ts],
                read_message,
            )
            .optional()?)
    }

    pub fn set_avatar(&self, jid: &str, pic_id: &str, path: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO avatars VALUES(?1,?2,?3,?4)",
            params![jid, pic_id, path, now()],
        )?;
        Ok(())
    }

    /// Keep the picture we have, but look for a new one at the next chance.
    pub fn set_avatar_unchecked(&self, jid: &str, pic_id: &str, path: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO avatars VALUES(?1,?2,?3,0)",
            [jid, pic_id, path],
        )?;
        Ok(())
    }

    /// A group this person has written in.
    pub fn shared_group(&self, jid: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT chat FROM messages WHERE sender=?1 AND from_me=0
                 AND chat LIKE '%@g.us' ORDER BY ts DESC LIMIT 1",
            )?
            .query_row([jid], |r| r.get(0))
            .optional()?)
    }

    /// (picture id, path, when last checked)
    pub fn avatar(&self, jid: &str) -> Result<Option<(String, String, i64)>> {
        Ok(self
            .db
            .query_row(
                "SELECT pic_id,path,checked FROM avatars WHERE jid=?1",
                [jid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    pub fn avatars(&self) -> Result<Vec<(String, String)>> {
        Ok(self
            .db
            .prepare_cached("SELECT jid,path FROM avatars WHERE path<>''")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    // ---- messages to send later ------------------------------------------

    pub fn schedule(&self, chat: &str, text: &str, at: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO scheduled(chat,text,at) VALUES(?1,?2,?3)",
            params![chat, text, at],
        )?;
        Ok(())
    }

    fn later(&self, filter: &str, value: &dyn rusqlite::ToSql) -> Result<Vec<Later>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT id,chat,text,at FROM scheduled WHERE {filter} ORDER BY at,id"
            ))?
            .query_map([value], |r| {
                Ok(Later {
                    id: r.get(0)?,
                    chat: r.get(1)?,
                    text: r.get(2)?,
                    at: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn scheduled(&self, chat: &str) -> Result<Vec<Later>> {
        self.later("chat=?1", &chat)
    }

    /// Everything to be sent now. Whatever is long overdue, because the
    /// program was not running, is left for the user to decide.
    pub fn due(&self, now: i64) -> Result<Vec<Later>> {
        let mut due = self.later("at<=?1", &now)?;
        due.retain(|l| !l.missed(now));
        Ok(due)
    }

    /// Take one out of the list; `None` if it is gone already.
    pub fn unschedule(&self, id: i64) -> Result<Option<Later>> {
        let l = self.later("id=?1", &id)?.pop();
        self.db.execute("DELETE FROM scheduled WHERE id=?1", [id])?;
        Ok(l)
    }

    /// The address the server last used for this chat.
    pub fn address(&self, chat: &str) -> Result<String> {
        Ok(self
            .db
            .query_row(
                "SELECT raw_chat FROM messages WHERE chat=?1 AND from_me=0
                 ORDER BY ts DESC, rowid DESC LIMIT 1",
                [chat],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| chat.to_owned()))
    }

    pub fn add_unread(&self, chat: &str) -> Result<()> {
        self.db
            .execute("UPDATE chats SET unread=unread+1 WHERE jid=?1", [chat])?;
        Ok(())
    }

    pub fn message(&self, chat: &str, id: &str) -> Result<Option<Message>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT {MSG_COLS} FROM messages WHERE chat=?1 AND id=?2"
            ))?
            .query_row([chat, id], read_message)
            .optional()?)
    }

    /// The newest `limit` messages, oldest first.
    pub fn messages(&self, chat: &str, limit: usize) -> Result<Vec<Row>> {
        let mut st = self.db.prepare_cached(&format!(
            "SELECT * FROM (SELECT {MSG_COLS}, rowid AS n FROM messages WHERE chat=?1
             ORDER BY ts DESC, n DESC LIMIT ?2) ORDER BY ts, n"
        ))?;
        let msgs = st
            .query_map(params![chat, limit as i64], read_message)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut names = std::collections::HashMap::new();
        let mut name = |jid: &str| -> Result<String> {
            if jid.is_empty() {
                return Ok("You".into());
            }
            if let Some(n) = names.get(jid) {
                return Ok(String::clone(n));
            }
            let n = self.contact_name(jid)?;
            names.insert(jid.to_owned(), n.clone());
            Ok(n)
        };
        let mut reactions = self
            .db
            .prepare_cached("SELECT emoji,sender FROM reactions WHERE chat=?1 AND msg_id=?2")?;
        msgs.into_iter()
            .map(|msg| {
                let mut grouped: Vec<(String, usize, bool)> = Vec::new();
                for r in reactions.query_map([&msg.chat, &msg.id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })? {
                    let (emoji, who) = r?;
                    match grouped.iter_mut().find(|g| g.0 == emoji) {
                        Some(g) => {
                            g.1 += 1;
                            g.2 |= who.is_empty();
                        }
                        None => grouped.push((emoji, 1, who.is_empty())),
                    }
                }
                Ok(Row {
                    sender_name: name(&msg.sender)?,
                    quote_name: match &msg.content.quote {
                        Some(q) => name(&q.sender)?,
                        None => String::new(),
                    },
                    reactions: grouped,
                    poll: match msg.content.kind {
                        Kind::Poll => self.poll(&msg.chat, &msg.id)?,
                        _ => None,
                    },
                    msg,
                })
            })
            .collect()
    }

    pub fn oldest(&self, chat: &str) -> Result<Option<Message>> {
        Ok(self
            .db
            .query_row(
                &format!(
                    "SELECT {MSG_COLS} FROM messages WHERE chat=?1 ORDER BY ts, rowid LIMIT 1"
                ),
                [chat],
                read_message,
            )
            .optional()?)
    }

    /// Incoming messages covered by the unread counter, for read receipts.
    pub fn unread_messages(&self, chat: &str) -> Result<Vec<Message>> {
        let mut st = self.db.prepare_cached(&format!(
            "SELECT {MSG_COLS} FROM messages WHERE chat=?1 AND from_me=0
             ORDER BY ts DESC, rowid DESC LIMIT (SELECT unread FROM chats WHERE jid=?1)"
        ))?;
        Ok(st
            .query_map([chat], read_message)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Message>> {
        let q = query.to_lowercase();
        let q = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let mut st = self.db.prepare_cached(&format!(
            "SELECT {MSG_COLS} FROM messages
             WHERE folded LIKE ?1 ESCAPE '\\' AND deleted=0 AND kind NOT IN (6,7)
             ORDER BY ts DESC LIMIT ?2"
        ))?;
        Ok(st
            .query_map(params![format!("%{q}%"), limit as i64], read_message)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// People and groups by name that have no conversation yet.
    pub fn find_new(&self, query: &str, limit: usize) -> Result<Vec<Chat>> {
        let query = query.to_lowercase();
        let mut st = self.db.prepare_cached(
            "SELECT k.jid, k.full_name FROM contacts k LEFT JOIN chats c ON c.jid=k.jid
             WHERE k.full_name IS NOT NULL AND coalesce(c.last_ts,0)=0
             UNION SELECT jid, name FROM chats WHERE last_ts=0 AND name IS NOT NULL
             ORDER BY 2",
        )?;
        let all = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all
            .into_iter()
            .filter(|(_, name)| name.to_lowercase().contains(&query))
            .take(limit)
            .map(|(jid, name)| Chat {
                jid,
                name,
                ..Default::default()
            })
            .collect())
    }

    /// How many messages must be loaded for `id` to be on screen.
    pub fn depth(&self, chat: &str, id: &str) -> Result<usize> {
        let n: i64 = self.db.query_row(
            "SELECT count(*) FROM messages WHERE chat=?1
             AND ts >= (SELECT ts FROM messages WHERE chat=?1 AND id=?2)",
            [chat, id],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Advance the ticks on our own message; never moves backwards.
    pub fn raise_status(&self, chat: &str, id: &str, status: Status) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE messages SET status=?3 WHERE chat=?1 AND id=?2 AND from_me=1 AND status<?3",
            params![chat, id, status.as_i64()],
        )? > 0)
    }

    /// Only a message still waiting to go out can be marked failed.
    pub fn mark_failed(&self, chat: &str, id: &str) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET status=0 WHERE chat=?1 AND id=?2 AND status=1",
            [chat, id],
        )?;
        Ok(())
    }

    /// Sends interrupted by a crash or exit become visible failures.
    pub fn fail_pending(&self) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET status=0 WHERE status=1 AND from_me=1",
            [],
        )?;
        Ok(())
    }

    pub fn set_pending(&self, chat: &str, id: &str) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET status=1 WHERE chat=?1 AND id=?2 AND status=0",
            [chat, id],
        )?;
        Ok(())
    }

    pub fn set_sent_details(&self, chat: &str, id: &str, raw_chat: &str, raw: &[u8]) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET raw_chat=?3, raw=?4 WHERE chat=?1 AND id=?2",
            params![chat, id, raw_chat, raw],
        )?;
        Ok(())
    }

    /// Apply an edit. `by` is the canonical editor ("" for us); only the
    /// author may change a message.
    pub fn edit(&self, chat: &str, id: &str, by: &str, text: &str) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE messages SET text=?4, folded=?5, edited=1
             WHERE chat=?1 AND id=?2 AND sender=?3 AND deleted=0",
            params![chat, id, by, text, text.to_lowercase()],
        )? > 0)
    }

    /// Delete for everyone. In a group an admin may remove someone else's
    /// message, and only the server can check that role.
    pub fn revoke(&self, chat: &str, id: &str, by: &str) -> Result<Option<String>> {
        let Some(m) = self.message(chat, id)? else {
            return Ok(None);
        };
        if m.sender != by && !is_group(chat) {
            return Ok(None);
        }
        self.db.execute(
            "UPDATE messages SET deleted=1, text='', folded='', thumb=NULL, raw=x'',
             file_name=NULL, quote_id=NULL, quote_text=NULL, media_path=NULL
             WHERE chat=?1 AND id=?2",
            [chat, id],
        )?;
        for table in ["reactions", "polls", "poll_options", "poll_votes"] {
            self.db.execute(
                &format!("DELETE FROM {table} WHERE chat=?1 AND msg_id=?2"),
                [chat, id],
            )?;
        }
        Ok(m.media_path)
    }

    pub fn remove(&self, chat: &str, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM messages WHERE chat=?1 AND id=?2", [chat, id])?;
        self.db.execute(
            "DELETE FROM reactions WHERE chat=?1 AND msg_id=?2",
            [chat, id],
        )?;
        Ok(())
    }

    /// An empty emoji removes the reaction.
    pub fn react(&self, chat: &str, id: &str, by: &str, emoji: &str) -> Result<()> {
        if emoji.is_empty() {
            self.db.execute(
                "DELETE FROM reactions WHERE chat=?1 AND msg_id=?2 AND sender=?3",
                [chat, id, by],
            )?;
        } else {
            self.db.execute(
                "INSERT OR REPLACE INTO reactions(chat,msg_id,sender,emoji) VALUES(?1,?2,?3,?4)",
                [chat, id, by, emoji],
            )?;
        }
        Ok(())
    }

    /// Stickers or GIFs that are on this computer, latest first.
    /// Returns (file, preview).
    pub fn collection(&self, kind: Kind, limit: usize) -> Result<Vec<(String, Option<Vec<u8>>)>> {
        // The same file arrives once per message. Equal size is a good enough
        // sign of that for a list to pick from.
        Ok(self
            .db
            .prepare_cached(
                "SELECT media_path, thumb, max(ts) AS t FROM messages
                 WHERE kind=?1 AND media_path IS NOT NULL AND deleted=0
                   AND mime IN ('image/webp','video/mp4')
                 GROUP BY size ORDER BY t DESC LIMIT ?2",
            )?
            .query_map(params![kind as i64, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_gifs(&self, is_gif: impl Fn(&[u8]) -> bool) -> Result<()> {
        let videos = self
            .db
            .prepare("SELECT rowid, raw FROM messages WHERE kind=2")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(i64, Vec<u8>)>>>()?;
        for (row, _) in videos.iter().filter(|(_, raw)| is_gif(raw)) {
            self.db
                .execute("UPDATE messages SET kind=9 WHERE rowid=?1", [row])?;
        }
        Ok(())
    }

    pub fn set_media_path(&self, chat: &str, id: &str, path: &str) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET media_path=?3 WHERE chat=?1 AND id=?2 AND deleted=0",
            [chat, id, path],
        )?;
        Ok(())
    }

    /// Drop disappearing messages whose time is up; returns their files.
    pub fn purge_expired(&self) -> Result<(usize, Vec<String>)> {
        let t = now();
        self.batch(|s| {
            let files = s
                .db
                .prepare(
                    "SELECT media_path FROM messages WHERE expires_at<=?1 AND media_path IS NOT NULL",
                )?
                .query_map([t], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            s.db.execute(
                "DELETE FROM reactions WHERE (chat,msg_id) IN
                 (SELECT chat,id FROM messages WHERE expires_at<=?1)",
                [t],
            )?;
            let n = s
                .db
                .execute("DELETE FROM messages WHERE expires_at<=?1", [t])?;
            Ok((n, files))
        })
    }
}

/// One-line summary used in the chat list, quotes and notifications.
pub fn preview(kind: Kind, text: &str, file: Option<&str>, deleted: bool) -> String {
    if deleted {
        return "This message was deleted".into();
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut line = match kind {
        Kind::Text | Kind::Notice => text,
        Kind::Waiting => "Waiting for this message".into(),
        Kind::Document if text.is_empty() => {
            format!("Document: {}", file.unwrap_or("file"))
        }
        _ if text.is_empty() => kind.label().into(),
        _ => format!("{}: {text}", kind.label()),
    };
    if line.chars().count() > 160 {
        line = line.chars().take(160).chain(['…']).collect();
    }
    line
}

#[cfg(test)]
mod tests;

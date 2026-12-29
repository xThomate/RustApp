use super::*;

const PN: &str = "15550001@s.whatsapp.net";
const LID: &str = "99001@lid";
const GROUP: &str = "120363@g.us";

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("t.db")).unwrap();
    (dir, s)
}

fn msg(chat: &str, id: &str, sender: &str, ts: i64, text: &str) -> Message {
    Message {
        chat: chat.into(),
        id: id.into(),
        sender: sender.into(),
        raw_chat: chat.into(),
        raw_sender: sender.into(),
        from_me: sender.is_empty(),
        ts,
        content: Content::new(Kind::Text, text),
        status: Status::Sent,
        edited: false,
        deleted: false,
        media_path: None,
        raw: vec![],
        expires_at: None,
    }
}

#[test]
fn redelivery_does_not_duplicate_or_overwrite() {
    let (_d, s) = store();
    assert!(s.insert(&msg(PN, "a", PN, 10, "one")).unwrap());
    assert!(!s.insert(&msg(PN, "a", PN, 10, "changed")).unwrap());
    let rows = s.messages(PN, 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].msg.content.text, "one");
}

#[test]
fn waiting_placeholder_is_filled_by_retry() {
    let (_d, s) = store();
    let mut w = msg(PN, "a", PN, 10, "");
    w.content.kind = Kind::Waiting;
    s.insert(&w).unwrap();
    assert!(s.insert(&msg(PN, "a", PN, 10, "real")).unwrap());
    assert_eq!(s.message(PN, "a").unwrap().unwrap().content.text, "real");
}

#[test]
fn newest_messages_come_back_oldest_first() {
    let (_d, s) = store();
    for i in 0..5 {
        s.insert(&msg(PN, &i.to_string(), PN, i, "x")).unwrap();
    }
    let ids: Vec<_> = s
        .messages(PN, 3)
        .unwrap()
        .into_iter()
        .map(|r| r.msg.id)
        .collect();
    assert_eq!(ids, ["2", "3", "4"]);
    assert_eq!(s.depth(PN, "1").unwrap(), 4);
}

#[test]
fn learning_a_mapping_merges_both_conversations() {
    let (_d, s) = store();
    s.insert(&msg(LID, "a", LID, 10, "from lid")).unwrap();
    s.add_unread(LID).unwrap();
    s.insert(&msg(PN, "b", PN, 20, "from pn")).unwrap();
    s.set_push_name(LID, "Ana").unwrap();
    s.react(LID, "a", LID, "👍").unwrap();
    s.link(PN, LID).unwrap();
    let chats = s.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!((chats[0].name.as_str(), chats[0].unread), ("Ana", 1));
    let rows = s.messages(PN, 10).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].msg.raw_chat, LID, "server address is kept");
    assert_eq!(rows[0].reactions.len(), 1);
    assert_eq!(s.canon("99001:7@lid").unwrap(), PN);
}

#[test]
fn only_the_author_can_edit_or_revoke_in_a_direct_chat() {
    let (_d, s) = store();
    s.insert(&msg(PN, "mine", "", 10, "hello")).unwrap();
    assert!(!s.edit(PN, "mine", PN, "forged").unwrap());
    s.revoke(PN, "mine", PN).unwrap();
    let m = s.message(PN, "mine").unwrap().unwrap();
    assert_eq!((m.content.text.as_str(), m.deleted), ("hello", false));
    assert!(s.edit(PN, "mine", "", "fixed").unwrap());
    s.revoke(PN, "mine", "").unwrap();
    let m = s.message(PN, "mine").unwrap().unwrap();
    assert!(m.deleted && m.content.text.is_empty());
}

#[test]
fn group_admin_can_revoke() {
    let (_d, s) = store();
    s.insert(&msg(GROUP, "a", PN, 10, "spam")).unwrap();
    s.revoke(GROUP, "a", "15550002@s.whatsapp.net").unwrap();
    assert!(s.message(GROUP, "a").unwrap().unwrap().deleted);
}

#[test]
fn ticks_only_move_forward() {
    let (_d, s) = store();
    s.insert(&msg(PN, "a", "", 10, "x")).unwrap();
    assert!(s.raise_status(PN, "a", Status::Read).unwrap());
    assert!(!s.raise_status(PN, "a", Status::Delivered).unwrap());
    s.mark_failed(PN, "a").unwrap();
    assert_eq!(s.message(PN, "a").unwrap().unwrap().status, Status::Read);
}

#[test]
fn reactions_replace_group_and_clear() {
    let (_d, s) = store();
    s.insert(&msg(GROUP, "a", PN, 10, "x")).unwrap();
    s.react(GROUP, "a", "", "👍").unwrap();
    s.react(GROUP, "a", PN, "👍").unwrap();
    assert_eq!(
        s.messages(GROUP, 1).unwrap()[0].reactions,
        [("👍".into(), 2, true)]
    );
    s.react(GROUP, "a", "", "").unwrap();
    assert_eq!(
        s.messages(GROUP, 1).unwrap()[0].reactions,
        [("👍".into(), 1, false)]
    );
}

#[test]
fn search_folds_case_and_escapes_wildcards() {
    let (_d, s) = store();
    s.insert(&msg(PN, "a", PN, 1, "Äpfel kosten 100%")).unwrap();
    s.insert(&msg(PN, "b", PN, 2, "100 euros")).unwrap();
    assert_eq!(s.search("äPFEL", 9).unwrap().len(), 1);
    assert_eq!(s.search("100%", 9).unwrap().len(), 1);
    s.revoke(PN, "a", PN).unwrap();
    assert!(s.search("äpfel", 9).unwrap().is_empty());
}

#[test]
fn unread_messages_match_the_counter() {
    let (_d, s) = store();
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        s.insert(&msg(PN, id, PN, i as i64, "x")).unwrap();
    }
    s.set_unread(PN, 2).unwrap();
    let ids: Vec<_> = s
        .unread_messages(PN)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["c", "b"]);
}

#[test]
fn expired_messages_are_removed_with_their_files() {
    let (_d, s) = store();
    let mut m = msg(PN, "a", PN, 1, "x");
    m.expires_at = Some(2);
    m.media_path = Some("/x".into());
    s.insert(&m).unwrap();
    s.insert(&msg(PN, "b", PN, 1, "y")).unwrap();
    assert_eq!(s.purge_expired().unwrap(), (1, vec!["/x".to_string()]));
    assert_eq!(s.messages(PN, 9).unwrap().len(), 1);
}

#[test]
fn failed_batch_leaves_nothing_behind() {
    let (_d, s) = store();
    let r: Result<()> = s.batch(|s| {
        s.insert(&msg(PN, "a", PN, 1, "x"))?;
        anyhow::bail!("disk trouble")
    });
    assert!(r.is_err());
    assert!(s.message(PN, "a").unwrap().is_none());
}

#[test]
fn wipe_clears_everything() {
    let (_d, s) = store();
    s.insert(&msg(PN, "a", PN, 1, "x")).unwrap();
    s.set_meta("account", PN).unwrap();
    s.wipe().unwrap();
    assert!(s.chats().unwrap().is_empty());
    assert!(s.meta("account").unwrap().is_none());
}

#[test]
fn chat_list_orders_pins_first_and_names_group_authors() {
    let (_d, s) = store();
    s.insert(&msg(GROUP, "a", PN, 5, "hi")).unwrap();
    s.set_chat_name(GROUP, "Team").unwrap();
    s.set_full_name(PN, "Ana").unwrap();
    s.insert(&msg(PN, "b", "", 50, "yo")).unwrap();
    s.set_pinned(GROUP, true).unwrap();
    let c = s.chats().unwrap();
    assert_eq!(
        (c[0].name.as_str(), c[0].last_text.as_str()),
        ("Team", "Ana: hi")
    );
    assert_eq!(c[1].last_text, "You: yo");
}

#[test]
fn contacts_without_a_chat_can_be_found() {
    let (_d, s) = store();
    s.set_full_name(PN, "Ana Lopes").unwrap();
    s.ensure_chat(GROUP).unwrap();
    s.set_chat_name(GROUP, "Banana club").unwrap();
    let names: Vec<_> = s
        .find_new("ANA", 9)
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["Ana Lopes", "Banana club"]);
    s.insert(&msg(PN, "a", PN, 1, "x")).unwrap();
    assert_eq!(s.find_new("ana", 9).unwrap().len(), 1);
}

fn poll(selectable: u32) -> Message {
    let mut m = msg(GROUP, "p", PN, 10, "Lunch?");
    m.content.kind = Kind::Poll;
    m.content.poll = Some(PollDef {
        options: ["Soup", "Pasta"]
            .iter()
            .enumerate()
            .map(|(i, n)| PollOptionDef {
                name: n.to_string(),
                hash: vec![i as u8; 32],
            })
            .collect(),
        selectable,
        secret: vec![7; 32],
        ..Default::default()
    });
    m
}

#[test]
fn poll_counts_only_the_latest_vote_of_each_person() {
    let (_d, s) = store();
    s.insert(&poll(1)).unwrap();
    s.set_full_name(PN, "Ana").unwrap();
    let (soup, pasta) = (vec![0u8; 32], vec![1u8; 32]);
    s.set_vote(GROUP, "p", PN, 5, std::slice::from_ref(&soup))
        .unwrap();
    s.set_vote(GROUP, "p", PN, 9, std::slice::from_ref(&pasta))
        .unwrap();
    s.set_vote(GROUP, "p", PN, 7, std::slice::from_ref(&soup))
        .unwrap();
    s.set_vote(GROUP, "p", "", 8, &[pasta]).unwrap();
    let p = s.messages(GROUP, 1).unwrap().remove(0).poll.unwrap();
    assert_eq!(p.votes, [vec![], vec!["You".to_string(), "Ana".into()]]);
    assert_eq!((p.mine.as_slice(), p.voters), (&[1][..], 2));
    s.set_vote(GROUP, "p", "", 9, &[]).unwrap();
    let p = s.poll(GROUP, "p").unwrap().unwrap();
    assert_eq!((p.mine.len(), p.voters), (0, 1));
}

#[test]
fn poll_selection_respects_its_limit() {
    let (_d, s) = store();
    s.insert(&poll(1)).unwrap();
    let mut p = s.poll(GROUP, "p").unwrap().unwrap();
    p.mine = vec![0];
    assert_eq!(p.toggled(1), Some(vec!["Pasta".to_string()]));
    assert_eq!(p.toggled(0), Some(vec![]));
    p.def.selectable = 0;
    assert_eq!(p.toggled(1).unwrap().len(), 2);
}

#[test]
fn old_poll_placeholder_is_replaced_and_cleanup_is_complete() {
    let (_d, s) = store();
    let mut old = msg(GROUP, "p", PN, 10, "Poll. Open it on your phone.");
    old.content.kind = Kind::Notice;
    s.insert(&old).unwrap();
    assert!(s.insert(&poll(1)).unwrap());
    assert!(s.poll(GROUP, "p").unwrap().is_some());
    s.remove(GROUP, "p").unwrap();
    assert!(s.poll(GROUP, "p").unwrap().is_none());
}

#[test]
fn a_database_from_the_first_version_is_upgraded_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let s = Store::open(&path).unwrap();
    s.insert(&msg(PN, "a", PN, 10, "keep me")).unwrap();
    s.db.execute_batch(
        "DROP TRIGGER poll_cleanup; DROP TABLE polls; DROP TABLE poll_options;
         DROP TABLE poll_votes; DROP TABLE avatars; PRAGMA user_version=1;",
    )
    .unwrap();
    drop(s);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.messages(PN, 9).unwrap()[0].msg.content.text, "keep me");
    assert!(s.avatars().unwrap().is_empty());
}

#[test]
fn collection_has_each_sticker_once_and_only_real_files() {
    let (_d, s) = store();
    for (id, ts, size, path) in [
        ("a", 1, 10, Some("/x/a.webp")),
        ("b", 2, 10, Some("/x/b.webp")),
        ("c", 3, 20, None),
        ("d", 4, 30, Some("/x/d.webp")),
    ] {
        let mut m = msg(GROUP, id, PN, ts, "");
        m.content.kind = Kind::Sticker;
        m.content.mime = Some("image/webp".into());
        m.content.size = Some(size);
        m.media_path = path.map(Into::into);
        s.insert(&m).unwrap();
    }
    let files: Vec<_> = s.collection(Kind::Sticker, 9).unwrap();
    let files: Vec<_> = files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(files, ["/x/d.webp", "/x/b.webp"]);
}

#[test]
fn old_videos_that_are_gifs_are_marked() {
    let (_d, s) = store();
    for (id, raw) in [("a", vec![1]), ("b", vec![2])] {
        let mut m = msg(GROUP, id, PN, 1, "");
        m.content.kind = Kind::Video;
        m.raw = raw;
        s.insert(&m).unwrap();
    }
    s.mark_gifs(|raw| raw == [2]).unwrap();
    let kind = |id| s.message(GROUP, id).unwrap().unwrap().content.kind;
    assert_eq!((kind("a"), kind("b")), (Kind::Video, Kind::Gif));
}

#[test]
fn scheduled_messages_come_due_once() {
    let (_d, s) = store();
    let t = 1_000_000;
    s.schedule(PN, "early", t - 60).unwrap();
    s.schedule(PN, "late", t + 60).unwrap();
    s.schedule(PN, "missed", t - 7200).unwrap();
    let due = s.due(t).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].text, "early");
    assert_eq!(s.unschedule(due[0].id).unwrap().unwrap().text, "early");
    assert!(s.unschedule(due[0].id).unwrap().is_none());
    assert!(s.due(t).unwrap().is_empty());
    assert_eq!(s.scheduled(PN).unwrap().len(), 2);
    s.wipe().unwrap();
    assert!(s.scheduled(PN).unwrap().is_empty());
}

#[test]
fn an_update_looks_again_for_missing_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.db");
    let s = Store::open(&path).unwrap();
    s.set_avatar("a@g.us", "", "").unwrap();
    s.set_avatar("b@g.us", "7", "/b.png").unwrap();
    s.db.execute_batch("PRAGMA user_version=3").unwrap();
    drop(s);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.avatar("a@g.us").unwrap().unwrap().2, 0);
    assert!(s.avatar("b@g.us").unwrap().unwrap().2 > 0);
    // Only once.
    s.set_avatar("a@g.us", "", "").unwrap();
    drop(s);
    let s = Store::open(&path).unwrap();
    assert!(s.avatar("a@g.us").unwrap().unwrap().2 > 0);
}

#[test]
fn finds_a_group_shared_with_somebody() {
    let dir = tempfile::tempdir().unwrap();
    let paths = crate::backend::Paths::create(dir.path().to_owned()).unwrap();
    let s = Store::open(&paths.messages()).unwrap();
    crate::demo::seed(&paths, &s).unwrap();
    let ben = "447700900102@s.whatsapp.net";
    assert_eq!(
        s.shared_group(ben).unwrap().as_deref(),
        Some("1200000001@g.us")
    );
    assert_eq!(s.shared_group("49000@s.whatsapp.net").unwrap(), None);
}

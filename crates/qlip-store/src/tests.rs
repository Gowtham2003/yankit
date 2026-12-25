use super::*;
use qlip_proto::Origin;

fn text_entry(text: &str) -> NewEntry {
    NewEntry {
        kind: Kind::Text,
        preview: text.lines().next().unwrap_or("").to_owned(),
        search_text: text.to_owned(),
        hash: *blake3::hash(text.as_bytes()).as_bytes(),
        reps: vec![("text/plain;charset=utf-8".into(), text.as_bytes().to_vec())],
        source_url: None,
        origin: Origin::Clipboard,
        tags: vec![],
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path()).unwrap();
    (dir, s)
}

fn list(s: &Store, q: Option<&str>) -> Vec<String> {
    s.list(&ListParams {
        limit: 100,
        query: q.map(str::to_owned),
        ..Default::default()
    })
    .unwrap()
    .items
    .into_iter()
    .map(|e| e.preview)
    .collect()
}

#[test]
fn insert_and_dedupe_bumps() {
    let (_d, mut s) = store();
    let a = s.insert(text_entry("alpha"), 1).unwrap();
    assert!(matches!(a, InsertOutcome::Inserted(_)));
    s.insert(text_entry("beta"), 2).unwrap();
    let again = s.insert(text_entry("alpha"), 3).unwrap();
    let InsertOutcome::Bumped(sum) = again else { panic!("expected bump") };
    assert_eq!(sum.use_count, 1);
    assert_eq!(sum.last_used_at, 3);
    assert_eq!(list(&s, None), ["alpha", "beta"]);
}

#[test]
fn search_long_and_short_terms() {
    let (_d, mut s) = store();
    s.insert(text_entry("ssh admin@10.0.0.4"), 1).unwrap();
    s.insert(text_entry("https://GitHub.com/foo/bar"), 2).unwrap();
    s.insert(text_entry("50% off_today"), 3).unwrap();
    assert_eq!(list(&s, Some("github")), ["https://GitHub.com/foo/bar"]);
    assert_eq!(list(&s, Some("10.0 ssh")), ["ssh admin@10.0.0.4"]);
    assert_eq!(list(&s, Some("o/")), ["https://GitHub.com/foo/bar"]);
    // LIKE wildcards in short terms are literal.
    assert_eq!(list(&s, Some("%")), ["50% off_today"]);
    assert_eq!(list(&s, Some("f_")), ["50% off_today"]);
    // Quotes in long terms must not break the MATCH syntax.
    assert!(list(&s, Some("\"foo\"bar")).is_empty());
}

#[test]
fn filters_and_paging() {
    let (_d, mut s) = store();
    for i in 0..10 {
        s.insert(text_entry(&format!("entry {i}")), i).unwrap();
    }
    let mut url = text_entry("https://example.org");
    url.kind = Kind::Url;
    let id = s.insert(url, 100).unwrap().summary().id;
    s.set_pinned(id, true).unwrap();

    let page = s
        .list(&ListParams { offset: 2, limit: 3, ..Default::default() })
        .unwrap();
    assert_eq!(page.total, 11);
    assert_eq!(
        page.items.iter().map(|e| e.preview.as_str()).collect::<Vec<_>>(),
        ["entry 8", "entry 7", "entry 6"]
    );
    let urls = s
        .list(&ListParams { limit: 10, kinds: vec![Kind::Url], ..Default::default() })
        .unwrap();
    assert_eq!(urls.total, 1);
    let pinned = s
        .list(&ListParams { limit: 10, pinned: Some(true), ..Default::default() })
        .unwrap();
    assert_eq!(pinned.items[0].id, id);
}

#[test]
fn large_reps_go_to_blobs_and_are_collected() {
    let (dir, mut s) = store();
    let big = vec![7u8; INLINE_LIMIT + 1];
    let entry = NewEntry {
        tags: vec![],
        kind: Kind::Image,
        preview: "Image".into(),
        search_text: String::new(),
        hash: [1; 32],
        reps: vec![("image/png".into(), big.clone())],
        source_url: None,
        origin: Origin::Clipboard,
    };
    let id = s.insert(entry, 1).unwrap().summary().id;
    let Some(RepData::File(path)) = s.rep(id, "image/png").unwrap() else {
        panic!("expected blob file")
    };
    assert!(path.starts_with(dir.path()));
    assert_eq!(s.load(id, "image/png").unwrap().unwrap(), big);
    assert_eq!(s.load_all(id).unwrap().len(), 1);

    assert_eq!(s.delete(&[id, 999]).unwrap(), vec![id]);
    assert!(!path.exists(), "orphaned blob removed");
}

#[test]
fn get_returns_text_and_mimes() {
    let (_d, mut s) = store();
    let mut e = text_entry("hello");
    e.reps.push(("text/html".into(), b"<b>hello</b>".to_vec()));
    let id = s.insert(e, 1).unwrap().summary().id;
    let full = s.get(id).unwrap().unwrap();
    assert_eq!(full.text.as_deref(), Some("hello"));
    assert_eq!(full.mimes, ["text/plain;charset=utf-8", "text/html"]);
    assert!(s.get(id + 1).unwrap().is_none());
}

#[test]
fn retention_by_count_age_and_size_keeps_pinned() {
    let (_d, mut s) = store();
    let mut ids = Vec::new();
    for i in 0..10 {
        ids.push(s.insert(text_entry(&format!("item {i:02}")), i).unwrap().summary().id);
    }
    s.set_pinned(ids[0], true).unwrap(); // oldest, but pinned

    let removed = s
        .enforce_retention(&Retention { max_entries: Some(5), ..Default::default() }, 100)
        .unwrap();
    assert_eq!(removed, ids[1..6].to_vec());
    assert_eq!(s.stats().unwrap().entries, 5);

    let removed = s
        .enforce_retention(&Retention { max_age_ms: Some(2), ..Default::default() }, 10)
        .unwrap();
    assert_eq!(removed, ids[6..8].to_vec()); // last_used 6, 7 < 10 - 2

    // Each entry is 7 bytes; 3 remain (one pinned) = 21 bytes.
    let removed = s
        .enforce_retention(&Retention { max_total_bytes: Some(14), ..Default::default() }, 10)
        .unwrap();
    assert_eq!(removed, vec![ids[8]]);
    assert_eq!(list(&s, None), ["item 09", "item 00"]);
}

#[test]
fn origin_filter_and_promotion() {
    let (_d, mut s) = store();
    let mut sel = text_entry("selected");
    sel.origin = Origin::Primary;
    s.insert(sel.clone(), 1).unwrap();
    s.insert(text_entry("copied"), 2).unwrap();
    let only = |s: &Store, o| {
        s.list(&ListParams { limit: 10, origin: Some(o), ..Default::default() })
            .unwrap()
            .items
            .into_iter()
            .map(|e| e.preview)
            .collect::<Vec<_>>()
    };
    assert_eq!(only(&s, Origin::Clipboard), ["copied"]);
    assert_eq!(only(&s, Origin::Primary), ["selected"]);
    // Selecting again keeps it primary; copying it promotes it.
    s.insert(sel, 3).unwrap();
    assert_eq!(only(&s, Origin::Primary), ["selected"]);
    s.insert(text_entry("selected"), 4).unwrap();
    assert_eq!(only(&s, Origin::Clipboard), ["selected", "copied"]);
}

#[test]
fn import_keeps_times_and_merges() {
    let (_d, mut s) = store();
    let a = s.import(text_entry("old"), 100, 200, true).unwrap();
    let InsertOutcome::Inserted(a) = a else { panic!("expected insert") };
    assert_eq!((a.created_at, a.last_used_at, a.pinned, a.use_count), (100, 200, true, 0));

    s.insert(text_entry("new"), 1000).unwrap();
    // Importing the same content again merges: earliest created, latest used.
    let m = s.import(text_entry("new"), 50, 900, false).unwrap();
    let InsertOutcome::Bumped(m) = m else { panic!("expected merge") };
    assert_eq!((m.created_at, m.last_used_at, m.pinned), (50, 1000, false));
    assert_eq!(list(&s, None), ["new", "old"]);
}

#[test]
fn clear_keeps_pinned() {
    let (_d, mut s) = store();
    let a = s.insert(text_entry("a"), 1).unwrap().summary().id;
    s.insert(text_entry("b"), 2).unwrap();
    s.set_pinned(a, true).unwrap();
    assert_eq!(s.clear(true).unwrap().len(), 1);
    assert_eq!(list(&s, None), ["a"]);
    assert_eq!(s.clear(false).unwrap(), vec![a]);
    assert_eq!(s.newest().unwrap(), None);
}

#[test]
fn reopen_persists() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Store::open(dir.path()).unwrap();
        s.insert(text_entry("persisted"), 1).unwrap();
    }
    let s = Store::open(dir.path()).unwrap();
    assert_eq!(list(&s, Some("sist")), ["persisted"]);
}

#[test]
fn twenty_thousand_entries_are_fast() {
    let (_d, mut s) = store();
    let start = std::time::Instant::now();
    for i in 0..20_000i64 {
        let text = format!("entry number {i} with some text lorem ipsum dolor {}", i * 7919 % 10007);
        s.insert(text_entry(&text), i).unwrap();
    }
    let insert = start.elapsed();

    let t = std::time::Instant::now();
    let page = s.list(&ListParams { limit: 100, ..Default::default() }).unwrap();
    let page_time = t.elapsed();
    assert_eq!(page.total, 20_000);

    let t = std::time::Instant::now();
    let hits = s
        .list(&ListParams { limit: 100, query: Some("dolor 1234".into()), ..Default::default() })
        .unwrap();
    let search_time = t.elapsed();
    assert!(hits.total > 0);

    eprintln!("20k insert {insert:?}, first page {page_time:?}, search {search_time:?}");
    // Generous bounds so debug builds on slow CI pass; see the bench numbers in the log.
    assert!(page_time.as_millis() < 200);
    assert!(search_time.as_millis() < 500);
}

fn ids(s: &Store, p: ListParams) -> Vec<i64> {
    s.list(&ListParams { limit: 100, ..p }).unwrap().items.iter().map(|e| e.id).collect()
}

#[test]
fn tags() {
    let (_d, mut s) = store();
    let mut add = |t: &str, at| s.insert(text_entry(t), at).unwrap().summary().id;
    let (a, b, c) = (add("alpha", 1), add("#include <work.h>", 2), add("gamma", 3));
    let done = s.set_tag(&[a, c, 999], "work", true).unwrap();
    assert_eq!(done.iter().map(|e| e.id).collect::<Vec<_>>(), [a, c], "unknown ids are skipped");
    s.set_tag(&[a], "50%_off", true).unwrap();
    assert_eq!(s.get(a).unwrap().unwrap().summary.tags, ["50%_off", "work"]);
    let tag = |n: &str, count| TagInfo { name: n.into(), count };
    assert_eq!(s.tags().unwrap(), [tag("work", 2), tag("50%_off", 1)]);

    let by_tag = |t: &str| ListParams { tag: Some(t.into()), ..Default::default() };
    let search = |q: &str| ListParams { query: Some(q.into()), ..Default::default() };
    assert_eq!(ids(&s, by_tag("work")), [c, a]);
    assert_eq!(ids(&s, by_tag("wor")), [0; 0]);
    assert_eq!(ids(&s, search("#WOR")), [c, a], "prefix, any case");
    assert_eq!(ids(&s, search("#work alp")), [a]);
    assert_eq!(ids(&s, search("#5%")), [0; 0], "wildcards are literal");
    assert_eq!(ids(&s, search("#incl")), [b], "still finds text with a #");
    assert_eq!(ids(&s, search("work")), [b], "tags need the #");

    s.set_tag(&[a], "work", false).unwrap();
    s.delete(&[c]).unwrap();
    assert_eq!(s.tags().unwrap(), [tag("50%_off", 1)], "unused tags disappear");
    s.copy_tags(a, b).unwrap();
    assert_eq!(s.summary(b).unwrap().unwrap().tags, ["50%_off"]);
}

#[test]
fn user_tags_protect_entries_and_script_tags_do_not() {
    let all = Retention { max_entries: Some(0), max_total_bytes: Some(0), max_age_ms: Some(0) };
    let fill = |s: &mut Store| {
        let auto = |t: &str| NewEntry { tags: vec!["auto".into()], ..text_entry(t) };
        let user = s.insert(text_entry("user"), 1).unwrap().summary().id;
        s.set_tag(&[user], "keep", true).unwrap();
        s.insert(auto("auto"), 2).unwrap();
        let both = s.insert(auto("both"), 3).unwrap().summary().id;
        s.set_tag(&[both], "auto", true).unwrap();
        // Copying it again must not take the protection away.
        let again = s.insert(auto("both"), 4).unwrap();
        assert_eq!(again.summary().tags, ["auto"]);
    };
    let (_d, mut s) = store();
    fill(&mut s);
    assert_eq!(s.enforce_retention(&all, 100).unwrap().len(), 1);
    assert_eq!(list(&s, None), ["both", "user"]);
    let (_d, mut s) = store();
    fill(&mut s);
    s.clear(true).unwrap();
    assert_eq!(list(&s, None), ["both", "user"]);
    s.clear(false).unwrap();
    assert!(list(&s, None).is_empty() && s.tags().unwrap().is_empty());
}

#[test]
fn upgrades_version_1_without_changing_entries() {
    let (d, mut s) = store();
    s.insert(text_entry("old"), 1).unwrap();
    let id = s.insert(text_entry("old pinned"), 2).unwrap().summary().id;
    s.set_pinned(id, true).unwrap();
    // What version 1 looked like: the same without the tags table.
    s.conn.execute_batch("DROP TABLE entry_tags; DROP TABLE entry_notes; DROP INDEX entries_pinned;
         ALTER TABLE entries DROP COLUMN pin_pos; PRAGMA user_version = 1;",
    ).unwrap();
    drop(s);
    let mut s = Store::open(d.path()).unwrap();
    assert_eq!(list(&s, None), ["old pinned", "old"]);
    assert!(s.summary(id).unwrap().unwrap().pinned);
    assert_eq!(s.set_tag(&[id], "x", true).unwrap()[0].tags, ["x"]);
    drop(s);
    assert_eq!(Store::open(d.path()).unwrap().tags().unwrap().len(), 1);
    // The old database was kept, and still opens as version 1.
    let old = Connection::open(d.path().join("qlip.db.v1-backup")).unwrap();
    let n: i64 = old.query_row("SELECT count(*) FROM entries", [], |r| r.get(0)).unwrap();
    assert_eq!((n, old.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap()), (2, 1));
    assert!(!d.path().join("qlip.db.v3-backup").exists());
}

#[test]
fn pins_keep_their_order() {
    let (d, mut s) = store();
    let ids: Vec<i64> = ["a", "b", "c", "d"].iter().zip(1..).map(|(t, now)| s.insert(text_entry(t), now).unwrap().summary().id).collect();
    let first = |s: &Store, pinned| -> Vec<String> {
        let p = ListParams { pins_first: true, limit: 10, pinned, ..Default::default() };
        s.list(&p).unwrap().items.into_iter().map(|e| e.preview).collect()
    };
    s.set_pinned(ids[2], true).unwrap();
    s.set_pinned(ids[0], true).unwrap();
    s.set_pinned(ids[2], true).unwrap(); // again: stays
    s.touch(ids[0], 9).unwrap(); // using a pin does not move it
    assert_eq!(first(&s, None), ["c", "a", "d", "b"]);
    assert_eq!(first(&s, Some(true)), ["c", "a"]);
    assert_eq!(first(&s, Some(false)), ["d", "b"]);
    assert_eq!(list(&s, None), ["a", "d", "c", "b"], "newest first unless asked otherwise");
    // An edited entry takes the place of the old one.
    s.move_pin(ids[2], ids[3]).unwrap();
    s.delete(&[ids[2]]).unwrap();
    assert_eq!(first(&s, None), ["d", "a", "b"]);
    // Unpinned and pinned again: last.
    s.set_pinned(ids[3], false).unwrap();
    s.set_pinned(ids[3], true).unwrap();
    assert_eq!(first(&s, None), ["a", "d", "b"]);

    // Upgraded from version 2: the last used pin comes first.
    s.touch(ids[3], 20).unwrap();
    s.conn.execute_batch("DROP TABLE entry_notes; DROP INDEX entries_pinned; ALTER TABLE entries DROP COLUMN pin_pos; PRAGMA user_version = 2;").unwrap();
    drop(s);
    let s = Store::open(d.path()).unwrap();
    assert_eq!(first(&s, None), ["d", "a", "b"]);
    assert!(d.path().join("qlip.db.v2-backup").exists());
}

#[test]
fn notes_are_searched_and_protect() {
    let (_d, mut s) = store();
    let ids: Vec<i64> = ["10.0.0.7", "deploy script", "other"].iter().zip(1..).map(|(t, now)| s.insert(text_entry(t), now).unwrap().summary().id).collect();
    assert_eq!(s.set_note(ids[0], "Über staging #db", 5).unwrap().unwrap().note.as_deref(), Some("Über staging #db"));
    assert!(s.set_note(999, "x", 5).unwrap().is_none());
    for (q, want) in [
        ("staging", vec!["10.0.0.7"]),
        ("über", vec!["10.0.0.7"]),
        ("10.0 STAGING", vec!["10.0.0.7"]), // one word in each
        ("db", vec!["10.0.0.7"]),
        ("#db", vec!["10.0.0.7"]),
        ("staging script", vec![]),
        ("deploy script", vec!["deploy script"]),
        ("10.0", vec!["10.0.0.7"]),
    ] {
        assert_eq!(list(&s, Some(q)), want, "{q}");
    }
    // Copied again: same entry, same note.
    s.insert(text_entry("10.0.0.7"), 9).unwrap();
    assert!(s.summary(ids[0]).unwrap().unwrap().note.is_some());
    // An edit joins notes, once.
    s.set_note(ids[1], "mine", 5).unwrap();
    s.copy_note(ids[0], ids[1]).unwrap();
    s.copy_note(ids[0], ids[1]).unwrap();
    assert_eq!(s.summary(ids[1]).unwrap().unwrap().note.as_deref(), Some("mine\nÜber staging #db"));

    let r = Retention { max_entries: Some(1), ..Default::default() };
    s.enforce_retention(&r, 10).unwrap();
    s.clear(true).unwrap();
    assert_eq!(list(&s, None), ["10.0.0.7", "deploy script"]);
    s.set_note(ids[0], "", 6).unwrap();
    s.clear(true).unwrap();
    assert_eq!(list(&s, None), ["deploy script"]);
    s.clear(false).unwrap();
    assert_eq!(s.notes().unwrap().len(), 0, "deleted with the entry");
}

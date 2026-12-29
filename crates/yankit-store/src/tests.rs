use super::*;
use yankit_proto::Origin;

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
fn a_database_of_another_version_is_left_alone() {
    let (d, mut s) = store();
    s.insert(text_entry("kept"), 1).unwrap();
    s.conn.execute_batch("PRAGMA user_version = 4;").unwrap();
    drop(s);
    let e = Store::open(d.path()).err().unwrap();
    assert!(matches!(e, Error::OtherSchema(4)), "{e}");
    let c = Connection::open(d.path().join("yankit.db")).unwrap();
    assert_eq!(c.query_row("SELECT preview FROM entries", [], |r| r.get::<_, String>(0)).unwrap(), "kept");
    c.execute_batch("PRAGMA user_version = 2;").unwrap();
    drop(c);
    assert_eq!(list(&Store::open(d.path()).unwrap(), None), ["kept"]);
}

#[test]
fn pins_keep_their_order() {
    let (_d, mut s) = store();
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

    // Moved by hand, over several places and back.
    s.set_pinned(ids[1], true).unwrap();
    assert_eq!(first(&s, Some(true)), ["a", "d", "b"]);
    assert_eq!(s.place_pin(ids[1], ids[0]).unwrap().unwrap(), [ids[1], ids[0], ids[3]]);
    assert_eq!(first(&s, Some(true)), ["b", "a", "d"]);
    s.place_pin(ids[1], ids[3]).unwrap();
    assert_eq!(first(&s, Some(true)), ["a", "d", "b"]);
    s.place_pin(ids[1], ids[1]).unwrap();
    s.set_pinned(ids[1], false).unwrap();
    assert_eq!(s.place_pin(ids[1], ids[0]).unwrap(), None, "not pinned");
    assert_eq!(first(&s, None), ["a", "d", "b"]);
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

#[test]
fn regex_search() {
    let (_d, mut s) = store();
    let texts = ["order 1234", "Order 99", "line one\nerror: two", "#work [x]", "note me"];
    let ids: Vec<i64> = texts.iter().zip(1..).map(|(t, at)| s.insert(text_entry(t), at).unwrap().summary().id).collect();
    s.set_note(ids[4], "invoice 7", 9).unwrap();
    s.set_tag(&[ids[0]], "shop", true).unwrap();
    let find = |s: &Store, q: &str, p: ListParams| s.list(&ListParams { query: Some(q.into()), regex: true, limit: 50, ..p });
    let hits = |q: &str| find(&s, q, ListParams::default()).unwrap().items.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(hits(r"order \d{2,}"), [ids[1], ids[0]], "newest first, any case");
    assert_eq!(hits(r"(?-i)order"), [ids[0]]);
    assert_eq!(hits("^error"), [ids[2]], "line starts");
    assert_eq!(hits(r"#work \["), [ids[3]], "not a tag search");
    assert_eq!(hits(r"invoice \d"), [ids[4]], "notes");
    assert_eq!(hits("x*").len(), 5, "empty matches");
    assert_eq!(hits("nothing"), [0i64; 0]);
    let r = find(&s, "order", ListParams { tag: Some("shop".into()), ..Default::default() }).unwrap();
    assert_eq!((r.total, r.items[0].snippet.as_ref().unwrap().ranges.as_slice()), (1, [(0, 5)].as_slice()));
    assert!(matches!(find(&s, "(", ListParams::default()), Err(Error::Pattern(_))));

    // Later pages stay in step when things change in between.
    let page = |s: &Store, offset| {
        let r = s.list(&ListParams { query: Some("[a-z]".into()), regex: true, limit: 2, offset, ..Default::default() }).unwrap();
        r.items.iter().map(|e| e.id).collect::<Vec<_>>()
    };
    assert_eq!(page(&s, 0), [ids[4], ids[3]]);
    s.insert(text_entry("brand new"), 20).unwrap();
    assert_eq!(page(&s, 2), [ids[2], ids[1]]);
    s.delete(&[ids[4]]).unwrap();
    assert_eq!(page(&s, 3), [ids[0]]);
}

#[test]
fn slow_regex_searches_stop() {
    let (_d, mut s) = store();
    for i in 0..300 {
        s.insert(text_entry(&format!("{i} {}", "lorem ipsum ".repeat(5000))), i).unwrap();
    }
    let re = pattern::compile("[a-z ]{40}zz").unwrap();
    let t = std::time::Instant::now();
    let (ids, incomplete) = s.scan(&re, "", Vec::new(), Duration::from_millis(5)).unwrap();
    assert!(incomplete && ids.is_empty());
    assert!(t.elapsed().as_millis() < 1000);
    let re = pattern::compile("lorem").unwrap();
    assert_eq!(s.scan(&re, "", Vec::new(), Duration::from_secs(60)).unwrap().0.len(), 300);
}

/// `cargo test --release -p yankit-store regex_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn regex_speed() {
    for (n, words) in [(20_000, 10), (20_000, 75)] {
        let (_d, mut s) = store();
        for i in 0..n {
            s.insert(text_entry(&format!("entry {i} {}", "lorem ipsum ".repeat(words))), i).unwrap();
        }
        for q in ["entry 12.*4", "ipsum", r"\b\d{3}7\b", "(foo|bar)+x"] {
            let p = ListParams { query: Some(q.into()), regex: true, limit: 100, ..Default::default() };
            let mut times: Vec<_> = (0..5).map(|_| { let t = std::time::Instant::now(); let r = s.list(&p).unwrap(); (t.elapsed(), r.total, r.incomplete) }).collect();
            times.sort();
            eprintln!("{n} × {} bytes, {q:14} {:?}", words * 12, times[2]);
        }
    }
}

#[test]
fn text_in_images_is_searched() {
    let (_d, mut s) = store();
    let image = |n: u8| NewEntry {
        kind: Kind::Image,
        search_text: "image png https://kde.org".into(),
        hash: [n; 32],
        reps: vec![("image/png".into(), vec![n])],
        ..text_entry(&format!("Image {n}"))
    };
    let a = s.insert(image(1), 1).unwrap().summary().id;
    let b = s.insert(image(2), 2).unwrap().summary().id;
    s.insert(text_entry("connection"), 3).unwrap();
    assert_eq!(s.next_unread_image("t eng").unwrap(), Some(b), "newest first");
    s.set_image_text(b, "t eng", Some("Error 42\nConnection refused"), 9).unwrap().unwrap();
    assert_eq!(s.next_unread_image("t eng").unwrap(), Some(a));
    s.set_image_text(a, "t eng", None, 9).unwrap();
    assert_eq!(s.next_unread_image("t eng").unwrap(), None, "a failure is not repeated");
    assert_eq!(s.image_text_counts("t eng").unwrap(), (1, 1, 0));

    // Every kind of search finds it, and shows where.
    assert_eq!(list(&s, Some("connection")), ["connection", "Image 2"]);
    assert_eq!(list(&s, Some("42 refused")), ["Image 2"]);
    assert_eq!(list(&s, Some("kde.org")), ["Image 2", "Image 1"]);
    let find = |q: &str, regex| s.list(&ListParams { limit: 9, query: Some(q.into()), regex, ..Default::default() }).unwrap().items;
    let hit = find("refused", false).remove(0);
    assert_eq!(hit.snippet.unwrap(), yankit_proto::Snippet { text: "…Connection refused".into(), ranges: vec![(12, 7)] });
    assert!(find("connection", false)[0].snippet.is_none(), "text entries show their preview");
    assert_eq!(find("^conn.*refused$", true).len(), 1);
    assert_eq!(s.get(b).unwrap().unwrap().image_text.as_deref(), Some("Error 42\nConnection refused"));
    assert_eq!(s.get(b).unwrap().unwrap().text, None);

    // Another language: read again, and the old text is gone.
    assert_eq!(s.image_text_counts("t tam").unwrap(), (0, 0, 2));
    s.set_image_text(b, "t tam", Some("other"), 9).unwrap();
    assert!(list(&s, Some("refused")).is_empty());
    assert_eq!(list(&s, Some("other")), ["Image 2"]);
    s.set_image_text(b, "t tam", Some(""), 9).unwrap();
    assert!(list(&s, Some("other")).is_empty());
    assert_eq!(list(&s, Some("kde.org")).len(), 2);
    s.delete(&[b]).unwrap();
    assert_eq!(s.set_image_text(b, "t tam", Some("x"), 9).unwrap(), None);
    assert_eq!(s.image_text_counts("t tam").unwrap(), (0, 0, 1));
}

#[test]
fn deleting_can_be_undone() {
    let (d, mut s) = store();
    let big = vec![7u8; INLINE_LIMIT + 1];
    let image = |n: u8| NewEntry { kind: Kind::Image, hash: [n; 32], reps: vec![("image/png".into(), vec![7u8; INLINE_LIMIT + 1])], ..text_entry("Image") };
    let a = s.insert(text_entry("alpha words"), 1).unwrap().summary().id;
    let b = s.insert(image(1), 2).unwrap().summary().id;
    let c = s.insert(image(2), 3).unwrap().summary().id; // the same file
    s.set_pinned(b, true).unwrap();
    s.set_tag(&[b], "work", true).unwrap();
    s.set_note(b, "a note", 5).unwrap();
    s.set_image_text(b, "e", Some("words inside"), 6).unwrap();
    let before = (s.summary(a).unwrap(), s.summary(b).unwrap());
    let files = |s: &Store| (s.blob_names().unwrap().len(), dir_size(&d.path().join("blobs")));

    assert_eq!(s.undelete(false).unwrap(), None);
    assert_eq!(s.trash(&[a, b, 99]).unwrap(), (vec![a, b], true));
    assert!(s.trash(&[99]).unwrap() == (vec![], false), "nothing to undo");
    assert_eq!(list(&s, None), ["Image"]);
    s.delete(&[c]).unwrap(); // the file is still there for b
    assert_eq!(s.undelete(false).unwrap(), Some(vec![a, b]));
    assert_eq!((s.summary(a).unwrap(), s.summary(b).unwrap()), before);
    assert_eq!(s.load(b, "image/png").unwrap().unwrap(), big);
    assert_eq!(list(&s, Some("words")), ["Image", "alpha words"]);
    assert_eq!(files(&s), (1, big.len() as u64));

    // The last deletion first; the ids may be in use again by then.
    s.trash(&[a]).unwrap();
    s.trash(&[b]).unwrap();
    let new = s.insert(text_entry("new"), 9).unwrap().summary().id;
    let again = s.insert(image(1), 10).unwrap().summary().id;
    assert_eq!(s.undelete(false).unwrap(), Some(vec![again]), "it was copied again: no second one");
    let e = s.summary(again).unwrap().unwrap();
    assert!(e.pinned && e.tags == ["work"] && e.note.as_deref() == Some("a note"), "{e:?}");
    let back = s.undelete(false).unwrap().unwrap()[0];
    assert_ne!(back, new);
    assert_eq!(list(&s, Some("alpha")), ["alpha words"]);

    // Too late, too much, or after a restart: gone, with its file.
    s.trash(&[again]).unwrap();
    assert!(s.expire(Duration::from_secs(60)).is_some_and(|t| t.as_secs() >= 58));
    assert!(files(&s).1 > 0);
    assert_eq!(s.expire(Duration::ZERO), None);
    assert_eq!((s.undelete(false).unwrap(), files(&s)), (None, (0, 0)));
    assert_eq!(s.trash_up_to(&[new], 10).unwrap(), (vec![new], false));
    let id = s.insert(image(1), 20).unwrap().summary().id;
    s.trash(&[id]).unwrap();
    drop(s);
    let s = Store::open(d.path()).unwrap();
    assert_eq!(files(&s), (0, 0));
}

#[test]
fn codes_in_images_are_searched() {
    let (_d, mut s) = store();
    let id = s.insert(NewEntry { kind: Kind::Image, search_text: "image png".into(), ..text_entry("Image") }, 1).unwrap().summary().id;
    assert_eq!(s.next_unscanned_image(1).unwrap(), Some(id));
    s.set_image_text(id, "e", Some("scan me"), 2).unwrap();
    s.set_codes(id, &["https://kde.org".into(), "two".into()], 1, 2).unwrap().unwrap();
    assert_eq!((s.next_unscanned_image(1).unwrap(), s.next_unscanned_image(2).unwrap()), (None, Some(id)));
    for q in ["kde.org", "two scan", "png"] {
        assert_eq!(list(&s, Some(q)), ["Image"], "{q}");
    }
    let hit = s.list(&ListParams { limit: 9, query: Some("kde".into()), ..Default::default() }).unwrap().items.remove(0);
    assert_eq!(hit.snippet.unwrap().text, "https://kde.org two scan me");
    // Either can be read again without losing the other.
    s.set_image_text(id, "f", Some("other"), 3).unwrap();
    assert_eq!((list(&s, Some("scan")).len(), list(&s, Some("kde.org other")).len()), (0, 1));
    s.set_codes(id, &[], 2, 3).unwrap();
    assert_eq!((list(&s, Some("kde")).len(), list(&s, Some("other png")).len()), (0, 1));
    assert_eq!(s.get(id).unwrap().unwrap().codes, [""; 0]);
    assert_eq!(s.set_codes(99, &[], 2, 3).unwrap(), None);
}

#[test]
fn keys_of_entries() {
    let (_d, mut s) = store();
    let a = s.insert(text_entry("alpha"), 1).unwrap().summary().id;
    let b = s.insert(text_entry("beta"), 2).unwrap().summary().id;
    s.set_key(a, "s1", "Meta+1").unwrap();
    assert_eq!(s.summary(a).unwrap().unwrap().key.as_deref(), Some("Meta+1"));
    assert_eq!((s.key_slot(a).unwrap().as_deref(), s.entry_of_slot("s1").unwrap()), (Some("s1"), Some(a)));
    assert_eq!(s.clear(true).unwrap(), [b], "an entry with a key is kept");
    // Its slot stays while the deletion can be undone.
    s.trash(&[a]).unwrap();
    assert_eq!((s.keyed().unwrap().len(), s.slots().unwrap()), (0, vec!["s1".to_owned()]));
    s.undelete(false).unwrap();
    assert_eq!(s.keyed().unwrap()[0].1.id, a);
    let c = s.insert(text_entry("gamma"), 3).unwrap().summary().id;
    s.move_key(a, c).unwrap();
    s.set_key(a, "s2", "Meta+2").unwrap();
    s.move_key(a, c).unwrap(); // it has one
    assert_eq!((s.entry_of_slot("s1").unwrap(), s.entry_of_slot("s2").unwrap()), (Some(c), Some(a)));
    assert_eq!(s.remove_key("s1").unwrap().unwrap().key, None);
    s.trash(&[a]).unwrap();
    s.expire(Duration::ZERO);
    assert!(s.slots().unwrap().is_empty());
}

#[test]
fn near_matches_come_after_exact_ones() {
    let (_d, mut s) = store();
    let mut add = |t: &str, at| s.insert(text_entry(t), at).unwrap().summary().id;
    let (typo2, board, exact, other) = (add("clapboards", 1), add("the clipboard", 2), add("clipbord", 3), add("something else", 4));
    s.set_note(other, "about the Clipboard", 5).unwrap();
    let list = |q: &str, p: ListParams| s.list(&ListParams { query: Some(q.into()), limit: 50, similar: true, ..p }).unwrap();
    let ids = |r: &ListResult| r.items.iter().map(|e| (e.id, e.similar)).collect::<Vec<_>>();
    let r = list("clipbord", Default::default());
    assert_eq!(ids(&r), [(exact, false), (other, true), (board, true), (typo2, true)]);
    assert_eq!(r.total, 4);
    assert_eq!(r.items[2].snippet.as_ref().unwrap().ranges, [(4, 9)]);
    // Only if asked for, on the first page, and within the other filters
    let plain = s.list(&ListParams { query: Some("clipbord".into()), limit: 50, ..Default::default() }).unwrap();
    assert_eq!(ids(&plain), [(exact, false)]);
    assert!(list("clipbord", ListParams { kinds: vec![Kind::Image], ..Default::default() }).items.is_empty());
    assert!(list("clipbord #tag", Default::default()).items.is_empty());
    assert_eq!(ids(&list("clipbord els", Default::default())), [(other, true)], "one word in the note, one in the text");
    assert_eq!(ids(&list("esle", Default::default())), [(other, true)], "without the index");
    // Enough exact ones: no others
    for i in 0..5 {
        s.insert(text_entry(&format!("clipbord {i}")), 10 + i).unwrap();
    }
    assert!(list_all(&s, "clipbord").iter().all(|e| !e.similar));
}

fn list_all(s: &Store, q: &str) -> Vec<EntrySummary> {
    s.list(&ListParams { query: Some(q.into()), limit: 50, similar: true, ..Default::default() }).unwrap().items
}

/// `cargo test --release -p yankit-store near_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn near_speed() {
    let (_d, mut s) = store();
    // Pseudo-random words of common syllables, so that trigrams repeat.
    let syllables = ["con", "ter", "in", "ment", "pro", "cli", "tion", "re", "board", "ing", "data", "ver", "al", "com", "est", "ur"];
    let mut x = 1u64;
    let mut next = |n: usize| { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 33) as usize % n };
    for i in 0..25_000 {
        let words = if i % 50 == 0 { 2000 } else { 60 };
        let text: Vec<String> = (0..words).map(|_| (0..1 + next(3)).map(|_| syllables[next(16)]).collect()).collect();
        s.insert(text_entry(&format!("{i} {}", text.join(" "))), i).unwrap();
    }
    s.insert(text_entry("the clipboard manager"), -1).unwrap(); // the oldest
    for q in ["clipbord", "hepl", "contermant", "clipbord mangaer", "zzzzzzzz"] {
        let p = |similar| ListParams { query: Some(q.into()), similar, limit: 100, ..Default::default() };
        let time = |p: &ListParams| {
            let mut t: Vec<_> = (0..5).map(|_| { let t = std::time::Instant::now(); let r = s.list(p).unwrap(); (t.elapsed(), r.total) }).collect();
            t.sort();
            t[2]
        };
        let oldest = s.list(&p(true)).unwrap().items.iter().any(|e| e.preview.starts_with("the clip"));
        eprintln!("{q:20} exact {:?}, near {:?}, oldest found: {oldest}", time(&p(false)), time(&p(true)));
    }
}

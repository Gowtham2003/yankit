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

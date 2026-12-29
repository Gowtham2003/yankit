use std::path::{Path, PathBuf};

use super::*;
use crate::{InsertOutcome, NewEntry, Retention};
use yankit_proto::{Kind, ListParams, Origin};

pub(crate) const CHEAP: Cost = Cost { memory_kib: 64, passes: 1 };
/// Letters of four bytes: two of them are found even in the search index,
/// which cuts texts into pieces of three.
pub(crate) const SECRET: &str = "𐌀𐍅𐌗𐍊𐌞𐌃";

pub(crate) fn entry(text: &str, big: usize) -> NewEntry {
    let mut reps = vec![("text/plain;charset=utf-8".to_owned(), text.as_bytes().to_vec())];
    if big > 0 {
        reps.push(("image/png".into(), text.bytes().cycle().take(big).collect()));
    }
    NewEntry {
        kind: Kind::Code,
        preview: text.into(),
        search_text: text.into(),
        hash: *blake3::hash(text.as_bytes()).as_bytes(),
        reps,
        source_url: Some(format!("https://example.test/{text}")),
        origin: Origin::Clipboard,
        tags: vec![],
    }
}

pub(crate) fn add(s: &mut Store, text: &str, big: usize) -> i64 {
    s.insert(entry(text, big), 5).unwrap().summary().id
}

pub(crate) fn vault(s: &mut Store) -> Key {
    let (v, key) = Vault::create("pass", CHEAP).unwrap();
    s.set_vault(&v).unwrap();
    key
}

/// Files under `dir` with a part of the secret.
pub(crate) fn readable(dir: &Path) -> Vec<PathBuf> {
    let letters: Vec<char> = SECRET.chars().collect();
    let parts: Vec<String> = letters.windows(2).map(|w| w.iter().collect()).collect();
    let mut found = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            found.extend(readable(&e.path()));
        } else {
            let data = std::fs::read(e.path()).unwrap();
            if parts.iter().any(|p| data.windows(p.len()).any(|w| w == p.as_bytes())) {
                found.push(e.path());
            }
        }
    }
    found
}

#[test]
fn passwords() {
    let (v, key) = Vault::create("pass", CHEAP).unwrap();
    assert_eq!(v.open("pass").unwrap().as_bytes(), key.as_bytes());
    assert!(matches!(v.open("Pass"), Err(Error::WrongPassword)));
    assert!(matches!(v.open(""), Err(Error::WrongPassword)));
    assert!(Vault::create("", CHEAP).is_err());
    assert_eq!(v.recover(&key.recovery().to_lowercase()).unwrap().as_bytes(), key.as_bytes());
    assert!(v.recover(&Key::generate().unwrap().recovery()).is_err());
    let new = Vault::with_key(&key, "other", CHEAP).unwrap();
    assert_eq!(new.open("other").unwrap().as_bytes(), key.as_bytes());
    assert!(new.open("pass").is_err());
    assert_ne!(new.salt, v.salt);
}

#[test]
fn nothing_readable_is_left() {
    for big in [0, INLINE_LIMIT * 2] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        for i in 0..200 {
            add(&mut s, &format!("other text {i} {}", "filler ".repeat(i % 40)), 0);
        }
        let id = add(&mut s, SECRET, big);
        s.set_note(id, &format!("note {SECRET}"), 6).unwrap();
        s.set_image_text(id, "engine", Some(&format!("read {SECRET}")), 7).unwrap();
        s.set_codes(id, &[format!("code {SECRET}")], 1, 8).unwrap();
        s.set_note(id, &format!("changed {SECRET}"), 9).unwrap(); // leaves old rows behind
        for i in 0..50 {
            s.delete(&[i * 3 + 1]).unwrap();
        }
        assert!(!readable(dir.path()).is_empty());
        let key = vault(&mut s);
        let e = s.lock_entry(id, "My bank", &key).unwrap().unwrap();
        assert_eq!(readable(dir.path()), Vec::<PathBuf>::new(), "{big}");
        drop(s);
        assert_eq!(readable(dir.path()), Vec::<PathBuf>::new());
        assert!(e.locked && e.preview == "My bank" && e.note.is_none() && e.source_url.is_none() && e.kind == Kind::Other);
    }
}

#[test]
fn it_comes_back_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    for big in [0, 10, INLINE_LIMIT * 2] {
        let id = add(&mut s, &format!("the text {big}"), big);
        s.set_note(id, "a note", 6).unwrap();
        s.set_image_text(id, "engine", Some("read"), 7).unwrap();
        s.set_codes(id, &["code".into()], 3, 8).unwrap();
        s.set_tag(&[id], "tag", true).unwrap();
        s.set_pinned(id, true).unwrap();
        let (before, reps) = (s.get(id).unwrap().unwrap(), s.load_all(id).unwrap());
        let key = s.vault().unwrap().map_or_else(|| vault(&mut s), |v| v.open("pass").unwrap());

        s.lock_entry(id, "Name", &key).unwrap();
        let locked = s.get(id).unwrap().unwrap();
        assert!(locked.text.is_none() && locked.image_text.is_none() && locked.codes.is_empty());
        assert_eq!((locked.mimes, locked.summary.tags.as_slice(), locked.summary.pinned), (vec![SEALED.to_owned()], &["tag".to_owned()][..], true));
        assert_eq!(s.open_locked(id, &key).unwrap().unwrap(), reps);
        assert!(s.open_locked(id, &Key::generate().unwrap()).is_err());
        let find = |s: &Store, q: &str| s.list(&ListParams { query: Some(q.into()), limit: 9, ..Default::default() }).unwrap().total;
        assert_eq!((find(&s, "the text"), find(&s, "a note"), find(&s, "read"), find(&s, "name")), (0, 0, 0, 1));
        assert_eq!(s.lock_entry(id, "Other name", &key).unwrap().unwrap().preview, "Other name");
        // Reading images that was still going on
        assert!(s.set_image_text(id, "engine", Some("leak"), 9).unwrap().is_none());
        assert!(s.set_codes(id, &["leak".into()], 3, 9).unwrap().is_none());

        s.unlock_entry(id, &key).unwrap().unwrap();
        assert_eq!((s.get(id).unwrap().unwrap(), s.load_all(id).unwrap()), (before, reps));
        assert_eq!((find(&s, "the text"), find(&s, "read"), find(&s, "name")), (1, 1, 0));
        assert!(s.open_locked(id, &key).unwrap().is_none() && s.unlock_entry(id, &key).unwrap().is_none());
        s.delete(&[id]).unwrap();
        let left = |d: &Path| std::fs::read_dir(d).unwrap().flatten().flat_map(|e| std::fs::read_dir(e.path()).unwrap()).count();
        assert_eq!(left(&dir.path().join("blobs")), 0, "no file is forgotten");
    }
}

#[test]
fn locked_entries_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    let (id, other) = (add(&mut s, "one", 0), add(&mut s, "two", 0));
    let key = vault(&mut s);
    s.lock_entry(id, "Name", &key).unwrap();
    // The length does not show.
    let long = add(&mut s, "a longer password", 0);
    let size = |s: &Store, id| s.summary(id).unwrap().unwrap().size_bytes;
    let e = s.lock_entry(long, "Long", &key).unwrap().unwrap();
    assert_eq!(e.size_bytes, size(&s, id));
    s.delete(&[long]).unwrap();

    let limits = Retention { max_entries: Some(0), max_total_bytes: Some(0), max_age_ms: Some(1) };
    assert_eq!(s.enforce_retention(&limits, 1000).unwrap(), [other]);
    assert!(s.clear(true).unwrap().is_empty() && s.clear(false).unwrap().is_empty());
    // Copied again: a new entry, which the locked one does not reveal
    let InsertOutcome::Inserted(again) = s.insert(entry("one", 0), 9).unwrap() else { panic!("it was found") };
    assert!(matches!(s.unlock_entry(id, &key), Err(Error::Vault(_))));
    s.delete(&[again.id]).unwrap();
    // Deleted on purpose, and undone
    assert_eq!(s.trash(&[id]).unwrap(), (vec![id], true));
    assert_eq!(s.undelete(false).unwrap(), Some(vec![id]));
    assert!(s.summary(id).unwrap().unwrap().locked);
    assert_eq!(s.open_locked(id, &key).unwrap().unwrap()[0].1, b"one");

    // Another vault only when nothing needs this one
    let (new, new_key) = Vault::create("new", CHEAP).unwrap();
    assert!(s.set_vault(&new).is_err());
    s.set_vault(&Vault::with_key(&key, "changed", CHEAP).unwrap()).unwrap();
    assert_eq!(s.vault().unwrap().unwrap().open("changed").unwrap().as_bytes(), key.as_bytes());
    assert!(s.lock_entry(id, "x", &new_key).is_err());
    s.trash(&[id]).unwrap();
    s.set_vault(&new).unwrap();
    assert_eq!(s.undelete(false).unwrap(), None);
}

#[test]
fn an_encrypted_history_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open_active(dir.path(), None).unwrap();
    let ids = [add(&mut s, "one", 0), add(&mut s, "two", INLINE_LIMIT * 2)];
    let key = vault(&mut s);
    for id in ids {
        s.lock_entry(id, "Name", &key).unwrap();
    }
    let mut s = s.convert(dir.path(), Some(&Key::generate().unwrap())).unwrap();
    let key = s.vault().unwrap().unwrap().open("pass").unwrap();
    assert_eq!(s.open_locked(ids[1], &key).unwrap().unwrap()[0].1, b"two");
    assert_eq!(s.unlock_entry(ids[0], &key).unwrap().unwrap().preview, "one");
}

/// `cargo test --release -p yankit-store vault_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn vault_speed() {
    let t = std::time::Instant::now();
    let (v, key) = Vault::create("pass", Cost::default()).unwrap();
    eprintln!("password: {:?}", t.elapsed());
    for n in [100, 2_000, 25_000] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        s.conn.execute_batch("PRAGMA synchronous = OFF").unwrap();
        for i in 0..n {
            add(&mut s, &format!("entry {i} {}", (0..60).map(|k| format!("w{} ", (i * 31 + k * 17) % 5003)).collect::<String>()), 0);
        }
        s.conn.execute_batch("PRAGMA synchronous = NORMAL").unwrap();
        s.set_vault(&v).unwrap();
        for id in [5, 6] {
            let t = std::time::Instant::now();
            s.lock_entry(id, "Name", &key).unwrap();
            eprintln!("{n} entries, {} KiB: {:?}", s.stats().unwrap().db_bytes / 1024, t.elapsed());
        }
    }
}

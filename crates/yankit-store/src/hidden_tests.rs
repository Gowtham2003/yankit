use super::*;
use crate::vault::tests::{SECRET, add, readable, vault};
use crate::{Restore, Retention};

fn list(s: &Store, g: i64, key: &Key, q: &str) -> Vec<EntrySummary> {
    s.list_hidden(g, &ListParams { query: Some(q.into()), limit: 100, ..Default::default() }, key).unwrap().items
}

fn all(s: &Store) -> Vec<EntrySummary> {
    s.list(&ListParams { limit: 100, ..Default::default() }).unwrap().items
}

fn everything(s: &Store, id: i64) -> (EntrySummary, Reps, Vec<String>, Vec<String>) {
    let e = s.export(id).unwrap().unwrap();
    (EntrySummary { id: 0, ..e.summary }, e.reps, e.tags, e.auto_tags)
}

#[test]
fn hiding_and_back() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open(d.path()).unwrap();
    let key = vault(&mut s);
    let (big, small, other) = (add(&mut s, SECRET, 200_000), add(&mut s, "ssh box", 0), add(&mut s, "other", 0));
    s.set_tag(&[big], "home", true).unwrap();
    s.set_tag(&[small], "secret-tag", true).unwrap();
    s.set_note(big, SECRET, 7).unwrap();
    s.set_pinned(small, true).unwrap();
    s.touch(small, 9).unwrap();
    s.set_codes(big, &["code".into()], 1, 1).unwrap();
    let before = [everything(&s, big), everything(&s, small)];
    let empty = s.stats().unwrap().entries;

    let g = s.add_group(SECRET, &key).unwrap();
    assert_eq!(s.hide(&[big, small, big, 999], g.id, &key).unwrap(), [big, small]);
    // Nothing of it anywhere else
    assert_eq!(all(&s).iter().map(|e| e.id).collect::<Vec<_>>(), [other]);
    for q in ["ssh", SECRET, "#secret-tag", "#home", "sssh box"] {
        for (regex, similar) in [(false, false), (true, false), (false, true)] {
            let p = ListParams { query: Some(q.into()), regex, similar, limit: 9, ..Default::default() };
            assert_eq!(s.list(&p).unwrap().total, 0, "{q}");
        }
    }
    assert!(s.tags().unwrap().is_empty() && s.summary(big).unwrap().is_none() && s.get(FIRST_ID + 1).unwrap().is_none());
    assert_eq!((s.stats().unwrap().entries, s.stats().unwrap().pinned, s.locked_count().unwrap()), (empty - 2, 0, 0));
    assert_eq!((s.usage().unwrap().0, s.export_ids(None, false).unwrap()), (1, vec![other]));
    assert_eq!(s.newest().unwrap(), Some(other));
    assert_eq!(readable(d.path()), Vec::<std::path::PathBuf>::new());

    // Limits and clearing do not reach it.
    s.enforce_retention(&Retention { max_entries: Some(0), max_total_bytes: Some(0), max_age_ms: Some(0) }, 1 << 40).unwrap();
    s.clear(false).unwrap();
    assert!(all(&s).is_empty());

    assert_eq!(s.hidden_groups(&key).unwrap(), [GroupInfo { id: g.id, name: SECRET.into(), count: 2 }]);
    let items = list(&s, g.id, &key, "");
    assert!(items.iter().all(|e| e.hidden && is_hidden_id(e.id)));
    assert_eq!(items[0].preview, "ssh box");
    let find = |q: &str| list(&s, g.id, &key, q).len();
    assert_eq!((find("SSH bo"), find("#sec"), find("nothing"), find(SECRET), find("ssh nothing")), (1, 1, 0, 1, 0));
    let re = |q: &str| s.list_hidden(g.id, &ListParams { query: Some(q.into()), regex: true, limit: 9, ..Default::default() }, &key);
    assert_eq!(re("^ssh .ox$").unwrap().total, 1);
    assert!(re("(").is_err());
    let e = s.get_hidden(items[0].id, &key).unwrap().unwrap();
    assert_eq!(e.text.as_deref(), Some("ssh box"));
    assert!(s.hidden_groups(&Key::generate().unwrap()).is_err());
    assert_eq!(s.touch_hidden(items[1].id, 50, &key).unwrap().unwrap().use_count, items[1].use_count + 1);
    assert_eq!(list(&s, g.id, &key, "")[0].id, items[1].id);

    // Opened again, and moved back
    drop(s);
    let mut s = Store::open(d.path()).unwrap();
    let back = s.reveal(&[items[1].id, items[0].id], &key).unwrap();
    let now = [everything(&s, back[0]), everything(&s, back[1])];
    assert_eq!(now[1], before[1]);
    assert_eq!((&now[0].1, &now[0].2, &now[0].0.note), (&before[0].1, &before[0].2, &before[0].0.note));
    assert_eq!(s.codes(back[0]).unwrap(), ["code"]);
    assert_eq!(s.list(&ListParams { query: Some("ssh box".into()), limit: 9, ..Default::default() }).unwrap().total, 1);
    assert_eq!(s.hidden_groups(&key).unwrap()[0].count, 0);
}

#[test]
fn groups() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open(d.path()).unwrap();
    assert!(s.add_group("x", &Key::generate().unwrap()).is_err());
    let key = vault(&mut s);
    let a = s.add_group("  My  group ", &key).unwrap();
    assert_eq!(a.name, "My group");
    assert!(s.add_group("my GROUP", &key).is_err() && s.add_group(" ", &key).is_err() && s.add_group(&"x".repeat(41), &key).is_err());
    let b = s.add_group("b", &key).unwrap();
    assert!(s.rename_group(b.id, "My group", &key).is_err());
    s.rename_group(b.id, "B", &key).unwrap();
    let x = add(&mut s, "x", 0);
    assert!(s.hide(&[x], 99, &key).is_err());
    assert_eq!(all(&s).len(), 1);
    // The system settings would show it.
    s.set_key(x, "slot", "Meta+1").unwrap();
    let y = add(&mut s, "y", 0);
    assert!(s.hide(&[y, x], a.id, &key).is_err());
    assert_eq!(all(&s).len(), 2);
    s.remove_key("slot").unwrap();
    s.hide(&[y, x], a.id, &key).unwrap();
    let ids: Vec<i64> = list(&s, a.id, &key, "").iter().map(|e| e.id).collect();
    assert_eq!(s.regroup(&ids[..1], b.id, &key).unwrap(), 1);
    assert_eq!(s.hidden_groups(&key).unwrap().iter().map(|g| (g.name.as_str(), g.count)).collect::<Vec<_>>(), [("B", 1), ("My group", 1)]);

    // The password is needed even though no entry is known to be locked.
    let (other, _) = crate::Vault::create("new", crate::vault::tests::CHEAP).unwrap();
    assert!(s.set_vault(&other).is_err());

    // Back to the history, where one of them was copied again
    add(&mut s, "x", 0);
    assert_eq!(s.remove_group(a.id, false, &key).unwrap(), (1, false));
    assert_eq!(s.remove_group(b.id, false, &key).unwrap(), (1, false));
    let mut texts: Vec<String> = all(&s).into_iter().map(|e| e.preview).collect();
    texts.sort();
    assert_eq!(texts, ["x", "y"]);
    s.set_vault(&other).unwrap();
}

#[test]
fn deleting_hidden_entries_can_be_undone() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open(d.path()).unwrap();
    let key = vault(&mut s);
    let g = s.add_group("g", &key).unwrap().id;
    let (x, y, z) = (add(&mut s, "x", 0), add(&mut s, "y", 0), add(&mut s, "z", 0));
    s.hide(&[x, y], g, &key).unwrap();
    let ids: Vec<i64> = list(&s, g, &key, "").iter().map(|e| e.id).collect();
    s.trash(&[z]).unwrap();
    assert_eq!(s.trash_hidden(&[ids[0], ids[0], FIRST_ID + 77], &key).unwrap(), (vec![ids[0]], true));
    // Without the password it is not even mentioned.
    assert_eq!(s.undelete(false).unwrap(), Some(vec![z]));
    assert_eq!(s.undelete(false).unwrap(), None);
    assert_eq!(s.undelete(true).unwrap(), Some(vec![ids[0]]));
    assert_eq!(list(&s, g, &key, "").len(), 2);

    // With their group
    assert_eq!(s.remove_group(g, true, &key).unwrap(), (2, true));
    assert!(s.hidden_groups(&key).unwrap().is_empty());
    s.add_group("takes its place", &key).unwrap();
    s.undelete(true).unwrap();
    let groups = s.hidden_groups(&key).unwrap();
    assert_eq!(groups.iter().map(|g| (g.name.as_str(), g.count)).collect::<Vec<_>>(), [("g", 2), ("takes its place", 0)]);
    s.trash_hidden(&ids, &key).unwrap();
    s.expire(std::time::Duration::ZERO);
    assert_eq!(s.undelete(true).unwrap(), None);
}

#[test]
fn locked_entries_stay_locked() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open(d.path()).unwrap();
    let key = vault(&mut s);
    let g = s.add_group("g", &key).unwrap().id;
    let id = add(&mut s, SECRET, 100_000);
    s.lock_entry(id, "Bank", &key).unwrap();
    s.hide(&[id], g, &key).unwrap();
    let e = list(&s, g, &key, "bank").remove(0);
    assert!(e.locked && s.get_hidden(e.id, &key).unwrap().unwrap().text.is_none());
    assert_eq!(s.open_hidden(e.id, &key).unwrap().unwrap()[0].1, SECRET.as_bytes());
    assert_eq!(s.locked_count().unwrap(), 0);
    let id = s.reveal(&[e.id], &key).unwrap()[0];
    assert!(s.summary(id).unwrap().unwrap().locked);
    assert_eq!(s.open_locked(id, &key).unwrap().unwrap()[0].1, SECRET.as_bytes());
    assert_eq!(readable(d.path()), Vec::<std::path::PathBuf>::new());
}

/// A history of yankit 0.1.
fn version_1(dir: &std::path::Path, key: Option<&Key>) -> Vec<(EntrySummary, Reps, Vec<String>, Vec<String>)> {
    let mut s = Store::open_with(dir, key).unwrap();
    let id = add(&mut s, "old", 100_000);
    s.set_tag(&[id], "t", true).unwrap();
    add(&mut s, "older", 0);
    s.conn.execute_batch("DROP TABLE hidden_groups; DROP TABLE hidden_entries; PRAGMA user_version = 1;").unwrap();
    all(&s).iter().map(|e| everything(&s, e.id)).collect()
}

#[test]
fn histories_of_version_1_are_upgraded() {
    for key in [None, Some(Key::generate().unwrap())] {
        let d = tempfile::tempdir().unwrap();
        let before = version_1(d.path(), key.as_ref());
        let mut s = Store::open_with(d.path(), key.as_ref()).unwrap();
        assert_eq!(all(&s).iter().map(|e| everything(&s, e.id)).collect::<Vec<_>>(), before);
        let vault_key = vault(&mut s);
        s.add_group("g", &vault_key).unwrap();
        // The same as a new one
        let layout = |s: &Store| -> Vec<String> {
            let mut q = s.conn.prepare("SELECT name || ':' || (SELECT group_concat(name || type || \"notnull\" || pk) FROM pragma_table_info(m.name)) FROM sqlite_master m WHERE type = 'table' ORDER BY 1").unwrap();
            q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        let new = tempfile::tempdir().unwrap();
        assert_eq!(layout(&s), layout(&Store::open(new.path()).unwrap()));
        drop(s);

        // The backup is the old history, encrypted if that was.
        let file = d.path().join("yankit.db.v1-backup");
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        let raw = std::fs::read(&file).unwrap();
        assert_eq!(raw.starts_with(b"SQLite format 3"), key.is_none());
        std::fs::rename(&file, d.path().join("yankit.db")).unwrap();
        let s = Store::open_with(d.path(), key.as_ref()).unwrap();
        assert_eq!(all(&s).iter().map(|e| everything(&s, e.id)).collect::<Vec<_>>(), before);
        assert!(!s.has_hidden().unwrap());
    }
}

#[test]
fn encrypting_the_history_keeps_hidden_groups() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open_active(d.path(), None).unwrap();
    let key = vault(&mut s);
    let g = s.add_group("g", &key).unwrap().id;
    let id = add(&mut s, "x", 100_000);
    s.hide(&[id], g, &key).unwrap();
    let s = s.convert(d.path(), Some(&Key::generate().unwrap())).unwrap();
    let e = list(&s, g, &key, "x").remove(0);
    assert_eq!(s.open_hidden(e.id, &key).unwrap().unwrap()[1].1.len(), 100_000);
}

#[test]
fn an_import_does_not_touch_hidden_entries() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open(d.path()).unwrap();
    let key = vault(&mut s);
    let g = s.add_group("g", &key).unwrap().id;
    let id = add(&mut s, "x", 0);
    s.hide(&[id], g, &key).unwrap();
    s.restore(crate::vault::tests::entry("x", 0), &Restore::default()).unwrap();
    assert_eq!((all(&s).len(), list(&s, g, &key, "").len()), (1, 1));
}

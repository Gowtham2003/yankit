use super::*;
use yankit_proto::Origin;

const SECRET: &str = "correct horse battery";

fn entry(n: u32, reps: Vec<(String, Vec<u8>)>) -> NewEntry {
    let text = format!("{SECRET} {n}");
    NewEntry {
        kind: Kind::Text,
        preview: text.clone(),
        search_text: text.clone(),
        hash: *blake3::hash(text.as_bytes()).as_bytes(),
        reps: [vec![("text/plain;charset=utf-8".into(), text.into_bytes())], reps].concat(),
        source_url: Some("https://example.test/".into()),
        origin: Origin::Clipboard,
        tags: vec!["auto".into()],
    }
}

fn big(n: u8) -> Vec<u8> {
    [SECRET.as_bytes(), &vec![n; INLINE_LIMIT]].concat()
}

/// 40 entries, three of them large (two share a content), notes and tags.
fn filled(dir: &Path) -> Store {
    let mut s = Store::open_active(dir, None).unwrap();
    for n in 0..40 {
        let reps = match n {
            3 | 4 => vec![("image/png".into(), big(3))],
            5 => vec![("image/png".into(), big(5)), ("text/html".into(), big(6))],
            _ => vec![],
        };
        s.insert(entry(n, reps), n as i64 + 1).unwrap();
    }
    s.set_note(7, &format!("a note, {SECRET}"), 50).unwrap();
    s
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn holds_secret(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            found.extend(holds_secret(&e.path()));
        } else if std::fs::read(e.path()).unwrap().windows(SECRET.len()).any(|w| w == SECRET.as_bytes()) {
            found.push(e.path());
        }
    }
    found
}

fn search(s: &Store, q: &str) -> usize {
    s.list(&ListParams { limit: 100, query: Some(q.into()), ..Default::default() }).unwrap().items.len()
}

type Reps = Vec<(String, Vec<u8>)>;

fn everything(s: &Store) -> Vec<(EntrySummary, Reps)> {
    let items = s.list(&ListParams { limit: 100, ..Default::default() }).unwrap().items;
    items.into_iter().map(|e| (e.clone(), s.load_all(e.id).unwrap())).collect()
}

#[test]
fn recovery_key_round_trip_and_mistakes() {
    for _ in 0..200 {
        let k = Key::generate().unwrap();
        let text = k.recovery();
        assert_eq!(text.len(), 69);
        assert_eq!(Key::from_recovery(&text).unwrap().as_bytes(), k.as_bytes());
        let sloppy = text.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
        assert_eq!(Key::from_recovery(&format!(" {sloppy}\n")).unwrap().as_bytes(), k.as_bytes());
        // One wrong character, one missing, one too many.
        let first = if text.starts_with('A') { "B" } else { "A" };
        for bad in [format!("{first}{}", &text[1..]), text[1..].to_owned(), format!("{}A", *text), String::new(), "ü".into()] {
            assert!(matches!(Key::from_recovery(&bad), Err(Error::BadRecoveryKey)), "{bad}");
        }
    }
    assert_eq!(format!("{:?}", Key::generate().unwrap()), "Key(…)");
}

#[test]
fn there_and_back() {
    let d = tempfile::tempdir().unwrap();
    let old = filled(d.path());
    let before = everything(&old);
    let hits = search(&old, "battery 1");
    let key = Key::generate().unwrap();

    let mut s = old.convert(d.path(), Some(&key)).unwrap();
    drop(old);
    assert!(s.encrypted());
    assert_eq!(everything(&s), before);
    assert!(hits > 0);
    assert_eq!((search(&s, "battery 1"), search(&s, "nothing")), (hits, 0));
    // Still works: new entries, small and large, and deleting them.
    let id = s.insert(entry(99, vec![("image/png".into(), big(9))]), 99).unwrap().summary().id;
    assert_eq!(s.load(id, "image/png").unwrap().unwrap(), big(9));
    assert!(matches!(s.rep(id, "image/png").unwrap(), Some(RepData::Inline(_))), "no path to an encrypted file");
    let blobs = s.stats().unwrap().blob_bytes;
    // Readable text only in the old history, also with the log not yet merged.
    let dir = d.path().join(Active::load(d.path()).unwrap().dir.unwrap());
    assert!(dir.join("yankit.db-wal").metadata().unwrap().len() > 0);
    assert_eq!(holds_secret(&dir), Vec::<PathBuf>::new());
    assert!(!holds_secret(&d.path().join("blobs")).is_empty(), "the old one is kept");
    s.delete(&[id]).unwrap();
    assert!(s.stats().unwrap().blob_bytes < blobs);
    drop(s);

    let s = Store::open_active(d.path(), Some(&key)).unwrap();
    assert_eq!(everything(&s), before);
    let plain = s.convert(d.path(), None).unwrap();
    assert!(!plain.encrypted());
    drop((s, plain));
    let mut plain = Store::open_active(d.path(), None).unwrap();
    assert_eq!(everything(&plain), before);
    assert!(matches!(plain.rep(4, "image/png").unwrap(), Some(RepData::File(_))));
    plain.insert(entry(100, vec![]), 100).unwrap();
}

/// What is on the disk between any two steps opens with everything in it.
#[test]
fn a_crash_loses_nothing() {
    let d = tempfile::tempdir().unwrap();
    let snapshots = tempfile::tempdir().unwrap();
    let old = filled(d.path());
    let before = everything(&old);
    let key = Key::generate().unwrap();
    let mut steps = vec![];
    old.convert_steps(d.path(), Some(&key), &mut |step| {
        copy_dir(d.path(), &snapshots.path().join(steps.len().to_string()));
        steps.push(step.to_owned());
    })
    .unwrap();
    assert_eq!(steps, ["started", "exported", "blob", "blob", "blob", "compared", "switched"]);
    for (i, step) in steps.iter().enumerate() {
        let dir = snapshots.path().join(i.to_string());
        let switched = step == "switched";
        assert_eq!(Active::load(&dir).unwrap().encrypted(), switched, "{step}");
        let s = Store::open_active(&dir, Some(&key)).unwrap();
        assert_eq!(everything(&s), before, "{step}");
        // Trying again works, and clears what the crash left.
        let s = s.convert(&dir, Some(&key)).unwrap();
        assert_eq!(everything(&s), before, "{step}");
        let left = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".partial")).count();
        assert_eq!(left, 0, "{step}");
    }
}

#[test]
fn never_starts_over_when_it_cannot_open() {
    let d = tempfile::tempdir().unwrap();
    let key = Key::generate().unwrap();
    drop(filled(d.path()).convert(d.path(), Some(&key)).unwrap());
    let dir = d.path().join(Active::load(d.path()).unwrap().dir.unwrap());
    let open = |k: Option<&Key>| Store::open_active(d.path(), k).map(|_| ());
    assert!(matches!(open(None), Err(Error::Locked)));
    assert!(matches!(open(Some(&Key::generate().unwrap())), Err(Error::WrongKey)));

    // A damaged database, a missing one, and a lost active.json.
    let db = dir.join("yankit.db");
    let good = std::fs::read(&db).unwrap();
    let mut bad = good.clone();
    bad[100..200].fill(0);
    std::fs::write(&db, &bad).unwrap();
    assert!(matches!(open(Some(&key)), Err(Error::Damaged(_))));
    assert_eq!(std::fs::read(&db).unwrap(), bad, "left alone");
    std::fs::remove_file(&db).unwrap();
    assert!(matches!(open(Some(&key)), Err(Error::Damaged(_))));
    assert!(!db.exists());
    std::fs::write(&db, &good).unwrap();
    let active = std::fs::read(d.path().join("active.json")).unwrap();
    std::fs::remove_file(d.path().join("active.json")).unwrap();
    assert!(matches!(open(Some(&key)), Err(Error::Damaged(_))));
    std::fs::write(d.path().join("active.json"), active).unwrap();
    open(Some(&key)).unwrap();
}

#[test]
fn damaged_and_swapped_files_are_noticed() {
    let d = tempfile::tempdir().unwrap();
    let key = Key::generate().unwrap();
    let s = filled(d.path()).convert(d.path(), Some(&key)).unwrap();
    let names = s.blob_names().unwrap();
    let (a, b) = (s.blob_path(&names[0]), s.blob_path(&names[1]));
    let (one, two) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    std::fs::write(&a, &two).unwrap();
    assert!(matches!(s.read_blob(&names[0]), Err(Error::Damaged(_))));
    let mut flipped = one.clone();
    *flipped.last_mut().unwrap() ^= 1;
    for bad in [&flipped[..], &one[..20], b""] {
        std::fs::write(&a, bad).unwrap();
        assert!(matches!(s.read_blob(&names[0]), Err(Error::Damaged(_))));
        assert!(s.convert(d.path(), None).is_err(), "a history that cannot be read in full is not replaced");
        assert!(Active::load(d.path()).unwrap().encrypted());
    }
    std::fs::write(&a, &one).unwrap();
    s.convert(d.path(), None).unwrap();
}

/// `cargo test --release -p yankit-store encryption_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn encryption_speed() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Store::open_active(d.path(), None).unwrap();
    s.conn.pragma_update(None, "synchronous", "OFF").unwrap();
    for n in 0..20_000 {
        s.insert(entry(n, vec![("text/html".into(), format!("<p>{n}</p>").repeat(200).into_bytes())]), n as i64 + 1).unwrap();
    }
    let sizes = [1 << 20, 5 << 20, 50 << 20];
    let images: Vec<i64> = (0..3)
        .map(|i| {
            let data: Vec<u8> = (0..sizes[i]).map(|b| (b as u32).wrapping_mul(2_654_435_761).to_le_bytes()[3]).collect();
            s.insert(entry(30_000 + i as u32, vec![("image/png".into(), data)]), 30_000 + i as i64).unwrap().summary().id
        })
        .collect();
    let time = |what: &str, f: &mut dyn FnMut()| {
        let t = std::time::Instant::now();
        f();
        println!("{what}: {:?}", t.elapsed());
    };
    let measure = |s: &Store| {
        time("  first page", &mut || drop(s.list(&ListParams { limit: 100, ..Default::default() }).unwrap()));
        time("  search", &mut || assert!(search(s, "battery 19999") > 0));
        time("  short search", &mut || assert!(search(s, "99") > 0));
        time("  regex", &mut || {
            s.list(&ListParams { limit: 100, regex: true, query: Some("battery 1999\\d$".into()), ..Default::default() }).unwrap();
        });
        for (id, size) in images.iter().zip(sizes) {
            time(&format!("  read {} MiB", size >> 20), &mut || drop(s.load(*id, "image/png").unwrap()));
        }
    };
    println!("plain");
    measure(&s);
    let key = Key::generate().unwrap();
    let mut new = None;
    time("switch on", &mut || new = Some(s.convert(d.path(), Some(&key)).unwrap()));
    println!("encrypted");
    measure(&new.unwrap());
}

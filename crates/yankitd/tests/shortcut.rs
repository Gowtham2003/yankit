//! The global shortcut, against a fake KDE shortcut service on a private bus.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use yankit_proto::{Client, ClientError, RpcError, ShortcutResult, method};
use serde_json::json;

type Keys = Vec<(Vec<i32>,)>;
type Owner = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
type Actions = Arc<Mutex<BTreeMap<[String; 2], Keys>>>;

const V: i32 = 268435542;

/// The second: actions whose keys KDE listens for. The third: what was unregistered.
struct Kde(Actions, Mutex<std::collections::BTreeSet<[String; 2]>>, Arc<Mutex<Vec<String>>>);

fn id(action: &[String]) -> [String; 2] {
    [action[0].clone(), action[1].clone()]
}

#[zbus::interface(name = "org.kde.KGlobalAccel")]
impl Kde {
    #[zbus(name = "shortcutKeys")]
    fn shortcut_keys(&self, action: Vec<String>) -> Keys {
        let id = id(&action);
        let keys = self.0.lock().unwrap().get(&id).cloned().unwrap_or_default();
        let listens = !id[0].contains(".yankit") || self.1.lock().unwrap().contains(&id);
        if listens { keys } else { Keys::new() }
    }
    #[zbus(name = "setForeignShortcutKeys")]
    fn set_foreign_shortcut_keys(&self, action: Vec<String>, keys: Keys) {
        let mut all = self.0.lock().unwrap();
        let id = id(&action);
        // As in KDE: unknown actions and keys in use are ignored.
        let free = keys.into_iter().filter(|k| !all.iter().any(|(o, ks)| *o != id && ks.contains(k))).collect();
        if let Some(a) = all.get_mut(&id) {
            *a = free;
        }
    }
    #[zbus(name = "setShortcutKeys")]
    fn set_shortcut_keys(&self, action: Vec<String>, keys: Keys, flags: u32) -> Keys {
        assert_eq!(flags, 6);
        self.1.lock().unwrap().insert(id(&action));
        self.set_foreign_shortcut_keys(action.clone(), keys);
        self.shortcut_keys(action)
    }
    #[zbus(name = "doRegister")]
    fn do_register(&self, action: Vec<String>) {
        self.0.lock().unwrap().entry(id(&action)).or_default();
    }
    #[zbus(name = "unregister")]
    fn unregister(&self, component: String, action: String) -> bool {
        self.2.lock().unwrap().push(component.clone());
        self.0.lock().unwrap().remove(&[component, action]).is_some()
    }
    #[zbus(name = "globalShortcutsByKey")]
    fn global_shortcuts_by_key(&self, key: (Vec<i32>,), _match_type: (i32,)) -> Vec<Owner> {
        let all = self.0.lock().unwrap();
        let has = all.iter().filter(|(_, k)| k.contains(&key));
        has.map(|([c, a], _)| (a.clone(), "Show Clipboard".into(), c.clone(), c.clone(), "".into(), "".into(), vec![], vec![])).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_are_taken_only_on_request_and_given_back() {
    let Some((_bus, addr)) = common::bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (_daemon, socket) = common::yankitd(&addr, dir.path()).await;
    let get = || Client::connect_to(&socket).unwrap().call::<ShortcutResult>(method::SHORTCUT_GET, json!({})).unwrap();
    let set = |key: &str, replace: bool| {
        let r = Client::connect_to(&socket).unwrap().call::<ShortcutResult>(method::SHORTCUT_SET, json!({ "key": key, "replace": replace }));
        r.map(|r| r.keys).map_err(|e| match e {
            ClientError::Rpc(e) => e,
            e => panic!("{e}"),
        })
    };

    assert!(!get().supported);
    assert_eq!(set("Meta+V", false).unwrap_err().code, RpcError::NO_SHORTCUTS);

    let klipper = ["plasmashell".to_owned(), "clipboard".to_owned()];
    let other = (vec![67, 0, 0, 0],);
    let v = (vec![V, 0, 0, 0],);
    let actions: Actions = Arc::new(Mutex::new(BTreeMap::from([(klipper.clone(), vec![other.clone(), v.clone()])])));
    let _kde = zbus::connection::Builder::address(addr.as_str())
        .unwrap()
        .serve_at("/kglobalaccel", Kde(Arc::clone(&actions), Default::default(), Default::default()))
        .unwrap()
        .name("org.kde.kglobalaccel")
        .unwrap()
        .build()
        .await
        .unwrap();
    let klippers = || actions.lock().unwrap()[&klipper].clone();
    let record = dir.path().join("data/shortcut.json");

    assert_eq!(get(), ShortcutResult { supported: true, keys: vec![] });
    assert_eq!(set("V", false).unwrap_err().code, RpcError::INVALID_PARAMS);
    let e = set("Meta+V", false).unwrap_err();
    assert_eq!(e.code, RpcError::SHORTCUT_TAKEN);
    assert_eq!(e.message, "Meta+V is already used by “Show Clipboard” (plasmashell)");
    assert_eq!(klippers(), [other.clone(), v.clone()]);
    assert!(!dir.path().join("home/applications").exists(), "nothing is installed by a refusal");

    // A free key; KDE needs a desktop file to know what to run.
    assert_eq!(set("meta+c", false).unwrap(), ["Meta+C"]);
    let entry = std::fs::read_to_string(dir.path().join("home/applications/com.gowthamg.yankit.desktop")).unwrap();
    assert!(entry.contains("Exec=") && entry.contains(" toggle\n"), "{entry}");
    assert!(!record.exists());

    // Taken on request; Klipper keeps its other key.
    assert_eq!(set("Meta+V", true).unwrap(), ["Meta+V"]);
    assert_eq!(klippers(), std::slice::from_ref(&other));
    assert_eq!(set("Meta+V", false).unwrap(), ["Meta+V"], "already ours");
    assert!(record.exists());

    // Given back on a change, and on removal.
    assert_eq!(set("Meta+C", false).unwrap(), ["Meta+C"]);
    assert_eq!(klippers(), [other.clone(), v.clone()]);
    assert!(!record.exists());
    set("Meta+V", true).unwrap();
    assert!(set("", false).unwrap().is_empty());
    assert_eq!(klippers(), [other.clone(), v]);
    assert_eq!(actions.lock().unwrap().len(), 1, "yankit is unregistered");
    assert!(!record.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_can_have_keys() {
    let Some((_bus, addr)) = common::bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (daemon, socket) = common::yankitd(&addr, dir.path()).await;
    let call = |m: &str, p: serde_json::Value| Client::connect_to(&socket).unwrap().call::<serde_json::Value>(m, p);
    let set = |id: Option<i64>, key: &str, replace: bool| {
        call(method::SHORTCUT_SET, json!({ "id": id, "key": key, "replace": replace })).map(|r| r["keys"].clone()).map_err(|e| e.to_string())
    };
    let add = |text: &str| call(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": text }] })).unwrap()["entry"]["id"].as_i64().unwrap();
    let key = |id: i64| call(method::GET, json!({ "id": id })).unwrap()["key"].as_str().map(str::to_owned);
    let (a, b) = (add("first text"), add("beta"));
    assert!(set(Some(a), "Meta+V", false).unwrap_err().contains("not running"));

    let klipper = ["plasmashell".to_owned(), "clipboard".to_owned()];
    let v = (vec![V, 0, 0, 0],);
    let actions: Actions = Arc::new(Mutex::new(BTreeMap::from([(klipper.clone(), vec![v.clone()])])));
    let _kde = zbus::connection::Builder::address(addr.as_str())
        .unwrap()
        .serve_at("/kglobalaccel", Kde(Arc::clone(&actions), Default::default(), Default::default()))
        .unwrap()
        .name("org.kde.kglobalaccel")
        .unwrap()
        .build()
        .await
        .unwrap();
    let klippers = || actions.lock().unwrap()[&klipper].clone();
    let files = || {
        let all = std::fs::read_dir(dir.path().join("home/applications")).into_iter().flatten().flatten();
        all.filter(|f| f.file_name().to_string_lossy().contains(".yankit.key-")).map(|f| f.path()).collect::<Vec<_>>()
    };
    let known = || actions.lock().unwrap().len();
    let wait = async |what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if done() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("{what}");
    };

    // Refused, and nothing is left behind.
    assert!(set(Some(a), "Meta+V", false).unwrap_err().contains("already used by “Show Clipboard”"));
    assert!(set(Some(999), "Meta+B", false).is_err());
    assert!(set(Some(a), "V", false).is_err());
    assert_eq!((files().len(), known(), key(a)), (0, 1, None));

    assert_eq!(set(Some(a), "Meta+V", true).unwrap(), json!(["Meta+V"]));
    assert_eq!((klippers(), key(a).as_deref()), (vec![], Some("Meta+V")));
    let text = std::fs::read_to_string(&files()[0]).unwrap();
    assert!(text.contains(" shortcut --press ") && !text.contains("first text"), "{text}");

    // Another entry, and the popup, can take it.
    assert!(set(Some(b), "Meta+V", false).unwrap_err().contains("the entry “first text”"));
    set(Some(b), "Meta+V", true).unwrap();
    assert_eq!((key(a), key(b).as_deref(), files().len(), known()), (None, Some("Meta+V"), 1, 2));
    set(Some(a), "Meta+C", false).unwrap();
    set(None, "Meta+C", true).unwrap();
    assert_eq!((key(a), files().len(), known()), (None, 1, 3));
    set(None, "", false).unwrap();

    // It moves along when the entry is edited.
    let edited = call(method::EDIT, json!({ "id": b, "text": "beta 2" })).unwrap();
    assert_eq!((edited["key"].as_str(), files().len()), (Some("Meta+V"), 1));
    let b = edited["id"].as_i64().unwrap();

    // Changed, removed.
    set(Some(b), "Meta+B", false).unwrap();
    assert_eq!((key(b).as_deref(), files().len()), (Some("Meta+B"), 1));
    assert_eq!(klippers(), [v], "given back, though it went from entry to entry");
    set(Some(b), "", false).unwrap();
    assert_eq!((key(b), files().len(), known()), (None, 0, 1));

    // Deleted: the key stays while that can be undone, and is free after.
    set(Some(b), "Meta+B", false).unwrap();
    call(method::DELETE, json!({ "ids": [b] })).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!((files().len(), known()), (1, 2));
    call(method::UNDO, json!({})).unwrap();
    assert_eq!(call(method::SHORTCUT_LIST, json!({})).unwrap()[0]["key"], "Meta+B");
    call(method::DELETE, json!({ "ids": [b] })).unwrap();
    assert_eq!(set(Some(a), "Meta+B", false).unwrap(), json!(["Meta+B"]), "nobody uses it");
    call(method::DELETE, json!({ "ids": [a] })).unwrap();
    drop(daemon);
    let (_daemon, _) = common::yankitd(&addr, dir.path()).await; // too late to undo
    wait("freed after a restart", &|| files().is_empty() && known() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_still_work_after_yankit_has_moved() {
    let Some((_bus, addr)) = common::bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let apps = dir.path().join("home/applications");
    std::fs::create_dir_all(&apps).unwrap();
    let (popup, entry) = ("com.gowthamg.yankit.desktop", "com.gowthamg.yankit.key-ab.desktop");
    let old = |args: &str| format!("[Desktop Entry]\nName=mine\nExec=\"/gone/bin/yankit\" {args}\nIcon=edit-paste\n");
    let present = "[Desktop Entry]\nExec=/bin/sh toggle\n"; // someone's own, and it exists
    std::fs::write(apps.join(popup), old("toggle")).unwrap();
    std::fs::write(apps.join(entry), old("shortcut --press ab")).unwrap();
    std::fs::write(apps.join("com.gowthamg.yankit.key-cd.desktop"), present).unwrap();
    std::fs::write(apps.join("other.desktop"), old("x")).unwrap();

    let id = |file: &str| [file.to_owned(), "_launch".to_owned()];
    let (v, b) = (vec![(vec![V, 0, 0, 0],)], vec![(vec![V + 1, 0, 0, 0],)]);
    let actions: Actions = Arc::new(Mutex::new(BTreeMap::from([(id(popup), v.clone()), (id(entry), b.clone())])));
    let forgotten = Arc::new(Mutex::new(Vec::new()));
    let listens = std::collections::BTreeSet::from([id(popup), id(entry)]);
    let _kde = zbus::connection::Builder::address(addr.as_str())
        .unwrap()
        .serve_at("/kglobalaccel", Kde(Arc::clone(&actions), Mutex::new(listens), Arc::clone(&forgotten)))
        .unwrap()
        .name("org.kde.kglobalaccel")
        .unwrap()
        .build()
        .await
        .unwrap();
    let (_daemon, socket) = common::yankitd(&addr, dir.path()).await;
    let read = |f: &str| std::fs::read_to_string(apps.join(f)).unwrap();
    common::eventually("the files are corrected", async || !read(popup).contains("/gone/") && !read(entry).contains("/gone/")).await;
    assert!(read(popup).contains("Name=mine\n") && read(popup).contains(" toggle\nIcon="), "{}", read(popup));
    assert!(read(entry).contains(" shortcut --press ab\n"), "{}", read(entry));
    assert_eq!(read("com.gowthamg.yankit.key-cd.desktop"), present);
    assert!(read("other.desktop").contains("/gone/"));
    let get = || Client::connect_to(&socket).unwrap().call::<ShortcutResult>(method::SHORTCUT_GET, json!({})).unwrap();
    // KDE only looks at the file again if the action is new to it.
    common::eventually("the keys are set anew", async || forgotten.lock().unwrap().len() == 2).await;
    common::eventually("the keys are back", async || *actions.lock().unwrap() == BTreeMap::from([(id(popup), v.clone()), (id(entry), b.clone())])).await;
    assert_eq!(get().keys, ["Meta+V"]);
}

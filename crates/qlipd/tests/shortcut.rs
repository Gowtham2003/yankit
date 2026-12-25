//! The global shortcut, against a fake KDE shortcut service on a private bus.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use qlip_proto::{Client, ClientError, RpcError, ShortcutResult, method};
use serde_json::json;

type Keys = Vec<(Vec<i32>,)>;
type Owner = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
type Actions = Arc<Mutex<BTreeMap<[String; 2], Keys>>>;

const V: i32 = 268435542;

struct Kde(Actions);

fn id(action: &[String]) -> [String; 2] {
    [action[0].clone(), action[1].clone()]
}

#[zbus::interface(name = "org.kde.KGlobalAccel")]
impl Kde {
    #[zbus(name = "shortcutKeys")]
    fn shortcut_keys(&self, action: Vec<String>) -> Keys {
        self.0.lock().unwrap().get(&id(&action)).cloned().unwrap_or_default()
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
    #[zbus(name = "doRegister")]
    fn do_register(&self, action: Vec<String>) {
        self.0.lock().unwrap().entry(id(&action)).or_default();
    }
    #[zbus(name = "unregister")]
    fn unregister(&self, component: String, action: String) -> bool {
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
    let (_daemon, socket) = common::qlipd(&addr, dir.path()).await;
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
        .serve_at("/kglobalaccel", Kde(Arc::clone(&actions)))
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
    let entry = std::fs::read_to_string(dir.path().join("home/applications/io.github.gowtham2003.qlip.desktop")).unwrap();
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
    assert_eq!(actions.lock().unwrap().len(), 1, "qlip is unregistered");
    assert!(!record.exists());
}

//! Hidden groups: without the password nothing may tell that they exist.

mod common;

use serde_json::{Value, json};

use yankit_proto::*;

const SECRET: &str = "sudo restore-everything";

fn call(c: &mut Client, m: &str, p: Value) -> Value {
    c.call(m, p).unwrap_or_else(|e| panic!("{m}: {e}"))
}

/// The answer to anything, also an error, as text.
fn answer(c: &mut Client, m: &str, p: Value) -> String {
    match c.call::<Value>(m, p) {
        Ok(v) => v.to_string(),
        Err(ClientError::Rpc(e)) => format!("{} {}", e.code, e.message),
        Err(e) => panic!("{m}: {e}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_groups() {
    let Some((_bus, addr)) = common::closed_bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (_daemon, socket) = common::yankitd(&addr, dir.path()).await;
    let mut c = Client::connect_to(&socket).unwrap();
    let mut watch = Client::connect_to(&socket).unwrap();
    let c = &mut c;
    let _: Value = watch.call(method::SUBSCRIBE, json!({})).unwrap();
    let add = |c: &mut Client, t: &str| {
        let r: AddResult = c.call(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": t }], "tags": ["cmds"] })).unwrap();
        r.entry.id
    };
    let other = call(c, method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": "other" }] }))["entry"]["id"].as_i64().unwrap();
    call(c, method::LOCKS_SETUP, json!({ "password": "pass" }));
    call(c, method::LOCKS_CLOSE, json!({}));

    // What someone without the password sees, before there is anything hidden.
    let x = 1_000_000_001i64;
    let file = dir.path().join("out.yankit");
    let questions = |c: &mut Client| -> Vec<String> {
        [
            (method::LIST, json!({})),
            (method::LIST, json!({ "query": "restore" })),
            (method::LIST, json!({ "query": "restroe", "similar": true })),
            (method::LIST, json!({ "query": "sudo.*", "regex": true })),
            (method::LIST, json!({ "query": "#cmds" })),
            (method::LIST, json!({ "tag": "cmds" })),
            (method::LIST, json!({ "group": 1 })),
            (method::LIST, json!({ "id": x })),
            (method::GROUPS, json!({})),
            (method::GROUPS_ADD, json!({ "name": "Home" })),
            (method::GROUPS_RENAME, json!({ "id": 1, "name": "x" })),
            (method::GROUPS_REMOVE, json!({ "id": 1 })),
            (method::GROUPS_MOVE, json!({ "ids": [x] })),
            (method::GET, json!({ "id": x })),
            (method::READ, json!({ "id": x, "mime": "text/plain;charset=utf-8" })),
            (method::ACTIVATE, json!({ "id": x })),
            (method::PIN, json!({ "id": x })),
            (method::PIN, json!({ "ids": [x] })),
            (method::PIN_MOVE, json!({ "id": x, "to": x })),
            (method::TAG, json!({ "ids": [x], "tag": "t" })),
            (method::NOTE, json!({ "id": x, "text": "t" })),
            (method::EDIT, json!({ "id": x, "text": "t" })),
            (method::JOIN, json!({ "ids": [x, x + 1] })),
            (method::COMPARE, json!({ "a": x, "b": other })),
            (method::FILE, json!({ "id": x })),
            (method::ACTIONS, json!({ "id": x })),
            (method::RUN_ACTION, json!({ "id": x, "action": "builtin:upper" })),
            (method::TEMPLATE_FIELDS, json!({ "id": x })),
            (method::LOCK, json!({ "id": x, "name": "x" })),
            (method::UNLOCK, json!({ "id": x })),
            (method::LOCKS_READ, json!({ "id": x })),
            (method::LOCKS_STATUS, json!({})),
            (method::DELETE, json!({ "ids": [x] })),
            (method::UNDO, json!({})),
            (method::TAGS, json!({})),
            (method::SHORTCUT_LIST, json!({})),
            (method::EXPORT, json!({ "path": file, "overwrite": true })),
        ]
        .into_iter()
        .map(|(m, p)| format!("{m} {p}: {}", answer(c, m, p.clone())))
        .collect()
    };
    let before = questions(c);
    let stats = call(c, method::STATS, json!({}));

    let open = |c: &mut Client| call(c, method::LOCKS_OPEN, json!({ "password": "pass" }));
    open(c);
    let id = add(c, SECRET);
    let g = call(c, method::GROUPS_ADD, json!({ "name": "Home" }))["id"].as_i64().unwrap();
    assert_eq!(call(c, method::GROUPS_MOVE, json!({ "ids": [id], "group": g }))["count"], 1);
    let items = |c: &mut Client| c.call::<ListResult>(method::LIST, json!({ "group": g })).unwrap().items;
    let e = items(c).remove(0);
    assert_eq!((e.id, e.hidden, e.preview.as_str()), (x, true, SECRET));
    assert!(!answer(c, method::LIST, json!({})).contains("restore")); // not in All either
    let e: Entry = c.call(method::GET, json!({ "id": x })).unwrap();
    assert_eq!(e.text.as_deref(), Some(SECRET));
    assert_eq!(call(c, method::LOCKS_READ, json!({ "id": x }))["text"], SECRET);
    let raw = answer(c, method::READ, json!({ "id": x, "mime": "text/plain;charset=utf-8" }));
    assert!(raw.contains("c3VkbyByZXN0b3JlLWV2ZXJ5dGhpbmc="), "{raw}");
    for m in [method::EDIT, method::NOTE] {
        assert!(answer(c, m, json!({ "id": x, "text": "t" })).contains("hidden group"), "{m}");
    }
    assert!(answer(c, method::LOCKS_SETUP, json!({ "password": "new" })).contains("needed"));

    // Deleted, and closed before undoing it
    assert_eq!(call(c, method::DELETE, json!({ "ids": [x] })), json!({ "count": 1, "undo": true }));
    call(c, method::LOCKS_CLOSE, json!({}));
    assert!(answer(c, method::UNDO, json!({})).contains("nothing"));
    open(c);
    assert_eq!(call(c, method::UNDO, json!({}))["ids"], json!([x]));

    call(c, method::LOCKS_CLOSE, json!({}));
    while let Ok(n) = watch.next_notification() {
        // The last one of closing; from here on, nothing more about it
        if n.method == "locks_changed" && n.params["open"] == false && n.params.as_object().unwrap().len() == 1 {
            break;
        }
    }
    for (a, b) in before.iter().zip(questions(c)) {
        assert_eq!(*a, b);
    }
    let now = call(c, method::STATS, json!({}));
    for k in ["entries", "pinned", "total_bytes", "blob_bytes"] {
        assert_eq!(stats[k], now[k], "{k}");
    }
    call(c, method::CLEAR, json!({ "keep_pinned": false }));

    // Looking at a group is no use of the password, or a window that shows it
    // would keep it open forever.
    let _: Value = c.call(method::CONFIG_SET, json!({ "values": { "privacy": { "relock_after": 1 } } })).unwrap();
    open(c);
    assert_eq!(items(c).len(), 1);
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(350));
        let _ = answer(c, method::LIST, json!({ "group": g }));
    }
    assert!(answer(c, method::GROUPS, json!({})).contains("password"));

    open(c);
    assert_eq!(call(c, method::GROUPS_REMOVE, json!({ "id": g })), json!({ "count": 1 }));
    assert!(answer(c, method::LIST, json!({ "query": "restore" })).contains(SECRET));
}

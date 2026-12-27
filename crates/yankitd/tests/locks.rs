//! Locked entries, with yankitd on a private bus.

mod common;

use yankit_proto::{Client, ClientError, Entry, EntrySummary, ExportResult, ListResult, LockedContent, LocksSetupResult, LocksStatus, RpcError, method};
use serde_json::{Value, json};

fn code(r: Result<Value, ClientError>) -> i64 {
    match r {
        Err(ClientError::Rpc(e)) => e.code,
        r => panic!("not refused: {r:?}"),
    }
}

fn is_open(c: &mut Client) -> bool {
    c.call::<LocksStatus>(method::LOCKS_STATUS, json!({})).unwrap().open
}

#[tokio::test(flavor = "multi_thread")]
async fn locked_entries() {
    let Some((_bus, addr)) = common::closed_bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (_daemon, socket) = common::yankitd(&addr, dir.path()).await;
    let mut c = Client::connect_to(&socket).unwrap();
    let mut watch = Client::connect_to(&socket).unwrap();
    let _: Value = watch.call(method::SUBSCRIBE, json!({})).unwrap();
    let add = |c: &mut Client, t: &str| c.call::<Value>(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": t }] })).unwrap();
    add(&mut c, "hunter2");
    add(&mut c, "other");
    let all = |c: &mut Client| c.call::<ListResult>(method::LIST, json!({})).unwrap().items;
    let id = all(&mut c)[1].id;
    let other = all(&mut c)[0].id;

    assert_eq!(code(c.call(method::LOCK, json!({ "id": id, "name": "x" }))), RpcError::NO_PASSWORD);
    assert_eq!(code(c.call(method::LOCKS_SETUP, json!({ "password": "" }))), RpcError::INVALID_PARAMS);
    let r: LocksSetupResult = c.call(method::LOCKS_SETUP, json!({ "password": "pass", "recovery": true })).unwrap();
    let recovery = r.recovery_key.unwrap();
    let e: EntrySummary = c.call(method::LOCK, json!({ "id": id, "name": " My\nbank " })).unwrap();
    assert!(e.locked && e.preview == "My bank");
    assert_eq!(code(c.call(method::LOCKS_SETUP, json!({ "password": "new" }))), RpcError::INVALID_PARAMS);

    // Whatever does not know about locks finds nothing, even while it is open.
    let e: Entry = c.call(method::GET, json!({ "id": id })).unwrap();
    assert!(e.text.is_none());
    for (m, p) in [
        (method::EDIT, json!({ "id": id, "text": "x" })),
        (method::FILE, json!({ "id": id })),
        (method::JOIN, json!({ "ids": [id] })),
        (method::COMPARE, json!({ "a": id, "b": other })),
        (method::TEMPLATE_FILL, json!({ "id": id, "values": {} })),
        (method::LOCKS_READ, json!({ "id": other })),
        (method::UNLOCK, json!({ "id": other })),
    ] {
        code(c.call(m, p));
    }
    let raw = c.call::<Value>(method::READ, json!({ "id": id, "mime": "application/x-yankit-locked" })).unwrap().to_string();
    assert!(!raw.contains("hunter2") && !raw.contains("aHVudGVyMg"));
    let file = dir.path().join("out.yankit");
    let x: ExportResult = c.call(method::EXPORT, json!({ "path": file })).unwrap();
    assert_eq!((x.entries, x.locked), (1, 1));

    let read = |c: &mut Client| c.call::<Value>(method::LOCKS_READ, json!({ "id": id }));
    assert_eq!(serde_json::from_value::<LockedContent>(read(&mut c).unwrap()).unwrap().text.unwrap(), "hunter2");
    let _: Value = c.call(method::LOCKS_CLOSE, json!({})).unwrap();
    for (m, p) in [(method::LOCKS_READ, json!({ "id": id })), (method::UNLOCK, json!({ "id": id })), (method::LOCK, json!({ "id": other }))] {
        assert_eq!(code(c.call(m, p)), RpcError::LOCKS_CLOSED, "{m}");
    }
    assert_eq!(code(c.call(method::LOCKS_OPEN, json!({ "password": "Pass" }))), RpcError::WRONG_PASSWORD);
    assert_eq!(code(c.call(method::LOCKS_OPEN, json!({ "recovery_key": "ABCD" }))), RpcError::WRONG_PASSWORD);
    assert!(!is_open(&mut c));

    // Forgotten: the recovery key sets a new password.
    let _: Value = c.call(method::LOCKS_PASSWORD, json!({ "recovery_key": recovery, "new": "second" })).unwrap();
    let _: Value = c.call(method::LOCKS_CLOSE, json!({})).unwrap();
    assert_eq!(code(c.call(method::LOCKS_OPEN, json!({ "password": "pass" }))), RpcError::WRONG_PASSWORD);
    let open = |c: &mut Client| c.call::<Value>(method::LOCKS_OPEN, json!({ "password": "second" })).unwrap();
    open(&mut c);
    read(&mut c).unwrap();

    // The screen is locked, or the computer goes to sleep.
    let desktop = zbus::connection::Builder::address(addr.as_str()).unwrap().build().await.unwrap();
    let signal = async |path: &str, interface: &str, member: &str, on: bool| {
        desktop.emit_signal(None::<&str>, path, interface, member, &(on,)).await.unwrap();
    };
    signal("/ScreenSaver", "org.freedesktop.ScreenSaver", "ActiveChanged", false).await;
    signal("/x", "org.example.Other", "ActiveChanged", true).await;
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(is_open(&mut c));
    let closed = |c: &mut Client| (0..100).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); !is_open(c) });
    signal("/ScreenSaver", "org.freedesktop.ScreenSaver", "ActiveChanged", true).await;
    assert!(closed(&mut c));
    open(&mut c);
    signal("/org/freedesktop/login1", "org.freedesktop.login1.Manager", "PrepareForSleep", true).await;
    assert!(closed(&mut c));
    open(&mut c);
    desktop.emit_signal(None::<&str>, "/s", "org.freedesktop.login1.Session", "Lock", &()).await.unwrap();
    assert!(closed(&mut c));

    // After its time, which begins again with each use
    let _: Value = c.call(method::CONFIG_SET, json!({ "values": { "privacy": { "relock_after": 1 } } })).unwrap();
    open(&mut c);
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        read(&mut c).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(1300));
    assert!(!is_open(&mut c));

    open(&mut c);
    let e: EntrySummary = c.call(method::UNLOCK, json!({ "id": id })).unwrap();
    assert!(!e.locked && e.preview == "hunter2");
    let mut opened = 0;
    while let Ok(n) = watch.next_notification() {
        opened += (n.method == "locks_changed" && n.params["open"] == true) as u32;
        if n.method == "entry_updated" && n.params["entry"]["preview"] == "hunter2" {
            break;
        }
    }
    assert!(opened >= 6, "{opened}");
}

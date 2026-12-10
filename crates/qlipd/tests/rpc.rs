//! End-to-end: real socket server + blocking client, synthetic captures
//! (no compositor needed).

use std::sync::Arc;
use std::time::Duration;

use qlip_proto::{
    Client, ClientError, CountResult, DaemonEvent, Entry, EntrySummary, IdParams, IdsParams, Kind, ListParams,
    ListResult, ReadParams, ReadResult, RpcError, Stats, method,
};
use qlip_wayland::{Capture, Representation, Selection};
use qlipd::{config::Config, daemon::Daemon, server};
use serde_json::json;

struct Harness {
    _dir: tempfile::TempDir,
    socket: std::path::PathBuf,
    daemon: Arc<Daemon>,
    rt: tokio::runtime::Runtime,
}

impl Harness {
    fn new(cfg: Config) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("qlip.sock");
        let store = qlip_store::Store::open(&dir.path().join("data")).unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let daemon = Daemon::new(store, cfg, None);
        let listener = rt.block_on(async { server::bind(&socket).unwrap() });
        rt.spawn(server::serve(listener, Arc::clone(&daemon)));
        Self { _dir: dir, socket, daemon, rt }
    }

    fn client(&self) -> Client {
        Client::connect_to(&self.socket).unwrap()
    }

    fn capture(&self, sel: Selection, reps: &[(&str, &[u8])]) {
        let c = Capture {
            selection: sel,
            offered: reps.iter().map(|(m, _)| m.to_string()).collect(),
            reps: reps.iter().map(|(m, d)| Representation { mime: m.to_string(), data: d.to_vec() }).collect(),
            skipped: vec![],
            read_time: Duration::ZERO,
        };
        self.rt.block_on(self.daemon.ingest_capture(c));
    }

    fn text(&self, t: &str) {
        self.capture(Selection::Clipboard, &[("text/plain;charset=utf-8", t.as_bytes())]);
    }
}

fn previews(r: &ListResult) -> Vec<&str> {
    r.items.iter().map(|e| e.preview.as_str()).collect()
}

#[test]
fn capture_list_search_get() {
    let h = Harness::new(Config::default());
    h.text("first");
    h.text("https://kde.org");
    h.text("#7aa2f7");
    h.text("first"); // dedupe → bumped to the top
    h.capture(Selection::Clipboard, &[("text/plain", b"   \n")]); // whitespace skipped

    let mut c = h.client();
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["first", "#7aa2f7", "https://kde.org"]);
    assert_eq!(all.items[0].use_count, 1);

    let urls: ListResult = c.call(method::LIST, ListParams { kinds: vec![Kind::Url], limit: 10, ..Default::default() }).unwrap();
    assert_eq!(previews(&urls), ["https://kde.org"]);

    let found: ListResult = c.call(method::LIST, json!({ "query": "KDE" })).unwrap();
    assert_eq!(found.total, 1);

    let e: Entry = c.call(method::GET, IdParams { id: found.items[0].id }).unwrap();
    assert_eq!(e.text.as_deref(), Some("https://kde.org"));

    let r: ReadResult = c.call(method::READ, ReadParams { id: e.summary.id, mime: "text/plain;charset=utf-8".into() }).unwrap();
    assert_eq!(r.base64.as_deref(), Some("aHR0cHM6Ly9rZGUub3Jn"));
}

#[test]
fn errors_are_reported() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    let err = c.call::<Entry>(method::GET, IdParams { id: 42 }).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::NOT_FOUND, .. })));
    let err = c.call::<serde_json::Value>("nope", json!({})).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::METHOD_NOT_FOUND, .. })));
    let err = c.call::<Entry>(method::GET, json!({ "id": "x" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::INVALID_PARAMS, .. })));
    // Without Wayland, activate explains itself instead of hanging.
    h.text("x");
    let list: ListResult = c.call(method::LIST, json!({})).unwrap();
    let err = c.call::<EntrySummary>(method::ACTIVATE, json!({ "id": list.items[0].id })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::NO_CLIPBOARD, .. })));
}

#[test]
fn pin_delete_clear_and_events() {
    let h = Harness::new(Config::default());
    let mut watcher = h.client();
    let _: serde_json::Value = watcher.call(method::SUBSCRIBE, json!({})).unwrap();

    h.text("keep me");
    h.text("drop me");
    let mut c = h.client();
    let list: ListResult = c.call(method::LIST, json!({})).unwrap();
    let (drop_id, keep_id) = (list.items[0].id, list.items[1].id);

    let pinned: EntrySummary = c.call(method::PIN, IdParams { id: keep_id }).unwrap();
    assert!(pinned.pinned);
    let cleared: CountResult = c.call(method::CLEAR, json!({})).unwrap();
    assert_eq!(cleared.count, 1);
    let left: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&left), ["keep me"]);
    let none: CountResult = c.call(method::DELETE, IdsParams { ids: vec![drop_id] }).unwrap();
    assert_eq!(none.count, 0);

    let mut events = Vec::new();
    for _ in 0..4 {
        let n = watcher.next_notification().unwrap();
        let mut v = n.params;
        v["event"] = json!(n.method);
        events.push(serde_json::from_value::<DaemonEvent>(v).unwrap());
    }
    assert!(matches!(&events[0], DaemonEvent::EntryAdded { entry } if entry.preview == "keep me"));
    assert!(matches!(&events[1], DaemonEvent::EntryAdded { entry } if entry.preview == "drop me"));
    assert!(matches!(&events[2], DaemonEvent::EntryUpdated { entry } if entry.pinned));
    assert_eq!(events[3], DaemonEvent::EntriesRemoved { ids: vec![drop_id] });
}

#[test]
fn pause_retention_and_stats() {
    let mut cfg = Config::default();
    cfg.history.max_entries = 3;
    let h = Harness::new(cfg);
    let mut c = h.client();

    for i in 0..5 {
        h.text(&format!("item {i}"));
    }
    let _: serde_json::Value = c.call(method::PAUSE, json!({})).unwrap();
    h.text("while paused");
    let _: serde_json::Value = c.call(method::RESUME, json!({})).unwrap();

    let list: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&list), ["item 4", "item 3", "item 2"]);
    let s: Stats = c.call(method::STATS, json!({})).unwrap();
    assert_eq!(s.entries, 3);
    assert_eq!(s.protocol, "none");
    assert!(!s.paused);
}

#[test]
fn adjusted_mouse_selections_merge() {
    let mut cfg = Config::default();
    cfg.history.ignore_primary = false;
    let h = Harness::new(cfg);
    let sel = |t: &str| h.capture(Selection::Primary, &[("text/plain;charset=utf-8", t.as_bytes())]);
    sel("First-level");
    sel("the First-level Security"); // extended → replaces
    sel("Security"); // trimmed (case-insensitive) → replaces
    sel("Today, we are releasing"); // unrelated → new entry
    h.text("copied text");
    sel("copied"); // part of a clipboard entry, but the last *selection* is unrelated
    let mut c = h.client();
    let list: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&list), ["copied", "copied text", "Today, we are releasing", "Security"]);

    // Pinned selections are never replaced.
    let id = list.items[0].id;
    let _: EntrySummary = c.call(method::PIN, IdParams { id }).unwrap();
    sel("copied tex");
    let list: ListResult = c.call(method::LIST, json!({ "origin": "primary" })).unwrap();
    assert_eq!(previews(&list), ["copied tex", "copied", "Today, we are releasing", "Security"]);
}

#[test]
fn ui_toggle_reaches_only_ui_subscribers() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    let r: qlip_proto::UiResult = c.call(method::UI_TOGGLE, json!({})).unwrap();
    assert_eq!(r.delivered, 0, "no UI yet");

    let mut ui = h.client();
    let _: serde_json::Value = ui.call(method::SUBSCRIBE, json!({ "ui": true })).unwrap();
    let r: qlip_proto::UiResult = c.call(method::UI_TOGGLE, json!({})).unwrap();
    assert_eq!(r.delivered, 1);
    assert_eq!(ui.next_notification().unwrap().method, "ui_toggle");

    drop(ui);
    // The server notices the closed connection asynchronously. Use `stats` to
    // poll: it emits no event, so only the hang-up itself can free the slot.
    let mut delivered = 1;
    for _ in 0..100 {
        let _: Stats = c.call(method::STATS, json!({})).unwrap();
        delivered = h.daemon.ui_clients.load(std::sync::atomic::Ordering::SeqCst) as u64;
        if delivered == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(delivered, 0);
}

#[test]
fn ignore_primary_and_klipper_reoffer() {
    let h = Harness::new(Config::default()); // ignore_primary is the default
    h.capture(Selection::Primary, &[("text/plain", b"selected text")]);
    h.text("copied");
    h.text("other");
    // Klipper re-offering existing content must not move it to the top.
    h.capture(
        Selection::Clipboard,
        &[("text/plain;charset=utf-8", b"copied"), ("application/x-kde-onlyReplaceEmpty", b"1")],
    );
    let list: ListResult = h.client().call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&list), ["other", "copied"]);
}

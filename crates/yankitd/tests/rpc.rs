//! End-to-end: real socket server + blocking client, synthetic captures
//! (no compositor needed).

use std::sync::Arc;
use std::time::Duration;

use yankit_proto::{
    Client, ClientError, CountResult, DaemonEvent, Entry, EntrySummary, IdParams, IdsParams, Kind, ListParams,
    ListResult, PasteResult, ReadParams, ReadResult, RpcError, Stats, method,
};
use yankit_wayland::{Capture, Representation, Selection};
use yankitd::{config::Config, daemon::Daemon, server};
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
        let socket = dir.path().join("yankit.sock");
        let store = yankit_store::Store::open(&dir.path().join("data")).unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let daemon = Daemon::new(store, cfg, None);
        daemon.set_files_dir(dir.path().join("files"));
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
fn add_entries_by_hand() {
    let mut cfg = Config::default();
    cfg.history.max_entries = 3;
    cfg.history.max_image_size = 100;
    cfg.history.max_text_size = 100;
    cfg.history.ignore_images = true;
    let h = Harness::new(cfg);
    let mut c = h.client();
    let mut add = |p: serde_json::Value| c.call::<yankit_proto::AddResult>(method::ADD, p);
    let text = |t: &str| json!([{ "mime": "text/plain", "text": t }]);

    // Pins and tags protect it from `max_entries` at once, also while paused.
    let _: serde_json::Value = h.client().call(method::PAUSE, json!({})).unwrap();
    let a = add(json!({ "reps": text("a"), "pin": true })).unwrap();
    assert!(a.created && a.entry.pinned);
    let b = add(json!({ "reps": text("b"), "tags": ["#Work", "x y"] })).unwrap();
    assert_eq!(b.entry.tags, ["work", "x-y"]);
    let plain = add(json!({ "reps": text("c") })).unwrap().entry.id;
    add(json!({ "reps": text("d") })).unwrap();
    let list: ListResult = h.client().call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&list), ["d", "b", "a"], "{plain} was removed by the limit");
    let again = add(json!({ "reps": text("b") })).unwrap();
    assert_eq!((again.created, again.entry.id, again.entry.tags.len()), (false, b.entry.id, 2));

    // With only protected entries the limit leaves no room. Say so, and do
    // not let an edit lose the entry.
    let _: serde_json::Value = h.client().call(method::PIN, json!({ "id": list.items[0].id })).unwrap();
    assert!(add(json!({ "reps": text("e") })).unwrap_err().to_string().contains("full"));
    let e = h.client().call::<EntrySummary>(method::EDIT, json!({ "id": a.entry.id, "text": "a2" })).unwrap_err();
    assert!(e.to_string().contains("full"));
    let list: ListResult = h.client().call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&list), ["b", "d", "a"]);
    let _: serde_json::Value = h.client().call(method::DELETE, json!({ "ids": [list.items[1].id] })).unwrap();

    // Files and images, even if copied images are ignored.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.png");
    std::fs::write(&file, b"\x89PNG\r\n\x1a\nxx").unwrap();
    let image = |p: &std::path::Path| json!({ "reps": [{ "mime": "image/png", "path": p }] });
    assert_eq!(add(image(&file)).unwrap().entry.kind, Kind::Image);
    let html = add(json!({ "reps": [{ "mime": "text/html", "base64": "PGI+aGk8L2I+" }] })).unwrap().entry;
    assert_eq!((html.preview.as_str(), html.kind), ("hi", Kind::Text));

    // Everything that cannot be stored whole is refused.
    std::fs::write(&file, [0u8; 101]).unwrap();
    let refused = [
        (image(&file), "larger than"),
        (image(dir.path()), "not a regular file"),
        (image(&dir.path().join("none")), "No such file"),
        (image(std::path::Path::new("x.png")), "not an absolute path"),
        (json!({ "reps": [{ "mime": "text/plain", "text": "ok" }, { "mime": "text/html", "text": "x".repeat(101) }] }), "larger than"),
        (json!({ "reps": [] }), "no text"),
        (json!({ "reps": text("  ") }), "empty"),
        (json!({ "reps": [{ "mime": "text/plain", "base64": "/w==" }] }), "UTF-8"),
        (json!({ "reps": [{ "mime": "text/plain" }] }), "give one of"),
        (json!({ "reps": [{ "mime": "text", "text": "x" }] }), "MIME"),
        (json!({ "reps": text("x"), "tags": [""] }), "tag"),
        (json!({ "reps": text("x"), "copy": true }), "nothing was added"),
    ];
    let before = h.client().call::<Stats>(method::STATS, json!({})).unwrap().entries;
    for (p, why) in refused {
        let e = add(p.clone()).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(h.client().call::<Stats>(method::STATS, json!({})).unwrap().entries, before);
}

#[test]
fn notes_survive_edits_and_merges() {
    let mut cfg = Config::default();
    cfg.history.ignore_primary = false;
    let h = Harness::new(cfg);
    let mut c = h.client();
    let mut note = |id: i64, text: &str| c.call::<EntrySummary>(method::NOTE, json!({ "id": id, "text": text }));
    let list = || h.client().call::<ListResult>(method::LIST, json!({})).unwrap().items;
    h.text("10.0.0.7");
    let id = list()[0].id;
    assert_eq!(note(id, "  staging \n").unwrap().note.as_deref(), Some("staging"));
    assert!(note(id, &"x".repeat(4097)).unwrap_err().to_string().contains("4096"));
    assert!(matches!(note(999, "x").unwrap_err(), ClientError::Rpc(RpcError { code: RpcError::NOT_FOUND, .. })));
    let new: EntrySummary = h.client().call(method::EDIT, json!({ "id": id, "text": "10.0.0.8" })).unwrap();
    assert_eq!((new.note.as_deref(), list().len()), (Some("staging"), 1));
    // A mouse selection being adjusted replaces the last one, but not one with a note.
    h.capture(Selection::Primary, &[("text/plain", b"some te")]);
    note(list()[0].id, "keep").unwrap();
    h.capture(Selection::Primary, &[("text/plain", b"some text")]);
    assert_eq!(list().len(), 3);
    assert!(note(new.id, "").unwrap().note.is_none());
}

#[test]
fn paste_only_when_turned_on() {
    let code = |cfg: Config| {
        let h = Harness::new(cfg);
        h.text("x");
        match h.client().call::<PasteResult>(method::PASTE, json!({ "id": 1 })).unwrap_err() {
            ClientError::Rpc(e) => e.code,
            e => panic!("{e}"),
        }
    };
    assert!(!Config::default().paste.enabled);
    assert_eq!(code(Config::default()), RpcError::INVALID_PARAMS);
    let on = Config { paste: toml::from_str("enabled = true\nkeys = \"ctrl+shift+v\"").unwrap(), ..Config::default() };
    assert_eq!(on.paste.keys.codes(), [29, 42, 47]);
    assert_eq!(code(on), RpcError::NO_CLIPBOARD);
}

#[test]
fn pause_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("paused.json");
    let start = || {
        let h = Harness::new(Config::default());
        h.daemon.set_pause_file(file.clone());
        h.rt.spawn(Arc::clone(&h.daemon).run_pause_timer());
        h
    };
    let count = |h: &Harness| h.client().call::<Stats>(method::STATS, json!({})).unwrap().entries;

    let h = start();
    let _: serde_json::Value = h.client().call(method::PAUSE, json!({})).unwrap();
    drop(h);
    let h = start();
    h.text("secret");
    assert_eq!(count(&h), 0);
    let _: serde_json::Value = h.client().call(method::RESUME, json!({})).unwrap();
    drop(h);
    let h = start();
    h.text("fine");
    assert_eq!(count(&h), 1);

    // A timed pause ends by itself, and says so.
    let mut watcher = h.client();
    let _: serde_json::Value = watcher.call(method::SUBSCRIBE, json!({})).unwrap();
    let r: yankit_proto::PausedResult = h.client().call(method::PAUSE, json!({ "for_secs": 1 })).unwrap();
    assert!(r.paused && r.until.is_some());
    h.text("secret");
    assert_eq!(count(&h), 1);
    let n = watcher.next_notification().unwrap();
    assert_eq!((n.method.as_str(), &n.params["until"]), ("paused_changed", &json!(r.until)));
    let n = watcher.next_notification().unwrap();
    assert_eq!((n.method.as_str(), n.params), ("paused_changed", json!({ "paused": false })));
    assert!(!file.exists());
    h.text("fine again");
    assert_eq!(count(&h), 2);

    // One that ended while yankitd was not running.
    std::fs::write(&file, r#"{"until":1000}"#).unwrap();
    assert!(!start().client().call::<Stats>(method::STATS, json!({})).unwrap().paused);
    // Damaged: stay paused.
    std::fs::write(&file, "{").unwrap();
    let h = start();
    h.text("secret");
    assert_eq!(count(&h), 0);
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
    let r: yankit_proto::UiResult = c.call(method::UI_TOGGLE, json!({})).unwrap();
    assert_eq!(r.delivered, 0, "no UI yet");

    let mut ui = h.client();
    let _: serde_json::Value = ui.call(method::SUBSCRIBE, json!({ "ui": true })).unwrap();
    let r: yankit_proto::UiResult = c.call(method::UI_TOGGLE, json!({})).unwrap();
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

#[test]
fn edit_keeps_pin_and_replaces() {
    let h = Harness::new(Config::default());
    h.text("helo world");
    let mut c = h.client();
    let id = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].id;
    let _: EntrySummary = c.call(method::PIN, IdParams { id }).unwrap();

    let new: EntrySummary = c.call(method::EDIT, json!({ "id": id, "text": "hello world" })).unwrap();
    assert_ne!(new.id, id);
    assert!(new.pinned, "the pin moves to the edited entry");
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["hello world"]);

    let err = c.call::<EntrySummary>(method::EDIT, json!({ "id": new.id, "text": "  \n" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::INVALID_PARAMS, .. })));
    let err = c.call::<EntrySummary>(method::EDIT, json!({ "id": 999, "text": "x" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::NOT_FOUND, .. })));
}

#[test]
fn actions_list_and_run() {
    let cfg = Config::parse(
        r#"
        [[actions]]
        name = "Issue link"
        regex = '^#\d+$'
        command = "printf 'https://bugs.kde.org/%%s' \"${YANKIT_TEXT#\\#}\""
        output = "copy"
        "#,
    )
    .unwrap();
    let h = Harness::new(cfg);
    h.text("#4242");
    h.text("  padded  ");
    let mut c = h.client();
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    let (padded, issue) = (all.items[0].id, all.items[1].id);

    let names = |id| -> Vec<String> {
        let r: yankit_proto::ActionsResult = h.client().call(method::ACTIONS, IdParams { id }).unwrap();
        r.actions.into_iter().map(|a| a.id).collect()
    };
    assert_eq!(names(issue), ["builtin:file-txt", "config:0"]);
    assert!(names(padded).contains(&"builtin:trim".to_string()));

    let r: yankit_proto::RunActionResult = c.call(method::RUN_ACTION, json!({ "id": issue, "action": "config:0" })).unwrap();
    assert_eq!(r.entry.unwrap().preview, "https://bugs.kde.org/4242");
    let r: yankit_proto::RunActionResult = c.call(method::RUN_ACTION, json!({ "id": padded, "action": "builtin:trim" })).unwrap();
    assert_eq!(r.entry.unwrap().preview, "padded");

    let err = c.call::<yankit_proto::RunActionResult>(method::RUN_ACTION, json!({ "id": padded, "action": "config:0" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::INVALID_PARAMS, .. })));
}

#[test]
fn lua_scripts() {
    let h = Harness::new(Config::default());
    let conf = tempfile::tempdir().unwrap();
    let scripts = conf.path().join("scripts");
    std::fs::create_dir(&scripts).unwrap();
    let hook = r#"
        yankit.on("capture", function(e)
          if e.text == "token" then return yankit.DROP end
          if e.kind == "url" then e.text = yankit.url.strip_tracking(e.text) end
        end)
        yankit.action { name = "Shout", kinds = {"text"}, run = function(e) yankit.set_clipboard(e.text:upper() .. "!") end }
    "#;
    std::fs::write(scripts.join("a.lua"), hook).unwrap();
    std::fs::write(scripts.join("bad.lua"), "nope(").unwrap();
    h.daemon.set_config_path(Some(conf.path().join("config.toml")));

    h.text("token");
    let html: &[u8] = b"<a href='https://kde.org/?utm_source=x'>KDE</a>";
    let url: &[u8] = b"https://kde.org/?utm_source=x";
    h.capture(Selection::Clipboard, &[("text/plain;charset=utf-8", url), ("text/html", html)]);
    h.text("hello");
    let mut c = h.client();
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["hello", "https://kde.org/"]);
    let e: Entry = c.call(method::GET, IdParams { id: all.items[1].id }).unwrap();
    assert_eq!(e.mimes, ["text/plain;charset=utf-8"], "no stale HTML with the old link");
    assert_eq!(e.summary.kind, Kind::Url);

    let id = all.items[0].id;
    let r: yankit_proto::ActionsResult = c.call(method::ACTIONS, IdParams { id }).unwrap();
    assert_eq!(r.actions.last().unwrap().name, "Shout");
    let r: yankit_proto::RunActionResult = c.call(method::RUN_ACTION, json!({ "id": id, "action": "lua:a.lua:Shout" })).unwrap();
    assert_eq!(r.entry.unwrap().preview, "HELLO!");

    let s: yankit_proto::ScriptsResult = c.call(method::SCRIPTS, json!({})).unwrap();
    assert_eq!(s.scripts.len(), 2);
    assert_eq!((s.scripts[0].capture_hooks, s.scripts[0].error.as_deref()), (1, None));
    assert!(s.scripts[1].error.is_some());

    // Reloading picks up changed files; switching scripts off removes them.
    std::fs::remove_file(scripts.join("a.lua")).unwrap();
    let _: serde_json::Value = c.call(method::CONFIG_RELOAD, json!({})).unwrap();
    h.text("token");
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(all.items[0].preview, "token");
    let _: serde_json::Value = c.call(method::CONFIG_SET, json!({ "values": { "scripts": { "enabled": false } } })).unwrap();
    let s: yankit_proto::ScriptsResult = c.call(method::SCRIPTS, json!({})).unwrap();
    assert_eq!((s.dir, s.scripts.len()), (None, 0));
}

#[test]
fn tag_entries() {
    let h = Harness::new(Config::default());
    h.text("one");
    h.text("two");
    let mut watcher = h.client();
    let _: serde_json::Value = watcher.call(method::SUBSCRIBE, json!({})).unwrap();
    let mut c = h.client();
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    let (two, one) = (all.items[0].id, all.items[1].id);
    let r: CountResult = c.call(method::TAG, json!({ "ids": [one, two, 99], "tag": " #My Tag" })).unwrap();
    assert_eq!(r.count, 2);
    assert_eq!(watcher.next_notification().unwrap().params["entry"]["tags"], json!(["my-tag"]));
    let _: CountResult = c.call(method::UNTAG, json!({ "ids": [two], "tag": "my-tag" })).unwrap();
    assert!(c.call::<CountResult>(method::TAG, json!({ "ids": [one], "tag": "#" })).is_err());
    let t: yankit_proto::TagsResult = c.call(method::TAGS, json!({})).unwrap();
    assert_eq!(t.tags, [yankit_proto::TagInfo { name: "my-tag".into(), count: 1 }]);
    // Editing keeps tags.
    let e: EntrySummary = c.call(method::EDIT, json!({ "id": one, "text": "uno" })).unwrap();
    assert_eq!(e.tags, ["my-tag"]);
    let r: ListResult = c.call(method::LIST, json!({ "tag": "my-tag" })).unwrap();
    assert_eq!(previews(&r), ["uno"]);
}

#[test]
fn scripts_read_and_copy_formats() {
    let cfg = Config::parse("[scripts.\"a.lua\"]\ncapabilities = [\"exec\"]").unwrap();
    let h = Harness::new(cfg);
    let conf = tempfile::tempdir().unwrap();
    std::fs::create_dir(conf.path().join("scripts")).unwrap();
    let code = r#"
        yankit.on("capture", function(e) if e:get("image/png") then e:tag(tostring(#e:get("image/*"))) end end)
        yankit.action { name = "rich", run = function(e)
          yankit.set_clipboard { ["text/plain"] = "new", ["text/html"] = e:get("text/html") .. "!" }
        end }
        yankit.action { name = "size", kinds = {"image"}, run = function(e)
          yankit.spawn({"cat", input = e:get("image/png")}, function(r)
            yankit.set_clipboard(tostring(r.stdout == e:get("image/png")) .. " " .. #r.stdout)
          end)
        end }
    "#;
    std::fs::write(conf.path().join("scripts/a.lua"), code).unwrap();
    h.daemon.set_config_path(Some(conf.path().join("config.toml")));
    h.rt.spawn(Arc::clone(&h.daemon).run_script_requests());
    let mut c = h.client();
    let run = |c: &mut Client, id: i64, name: &str| -> yankit_proto::RunActionResult {
        c.call(method::RUN_ACTION, json!({ "id": id, "action": format!("lua:a.lua:{name}") })).unwrap()
    };

    h.capture(Selection::Clipboard, &[("text/plain;charset=utf-8", b"old"), ("text/html", b"<b>old</b>")]);
    let id = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].id;
    let new = run(&mut c, id, "rich").entry.unwrap();
    assert_eq!(new.preview, "new");
    let r: ReadResult = c.call(method::READ, ReadParams { id: new.id, mime: "text/html".into() }).unwrap();
    assert_eq!(r.base64.as_deref(), Some("PGI+b2xkPC9iPiE="));

    // Larger than what is stored in the database itself, and not text.
    let png: Vec<u8> = b"\x89PNG\r\n\x1a\n".iter().copied().chain((0..200_000u32).map(|i| (i % 251) as u8)).collect();
    h.capture(Selection::Clipboard, &[("image/png", &png)]);
    let image = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].clone();
    assert_eq!((image.kind, image.tags), (Kind::Image, vec!["200008".to_owned()]));
    let e: Entry = c.call(method::GET, IdParams { id: image.id }).unwrap();
    assert_eq!(e.summary.size_bytes, 200_008, "stored whole after the hook");
    run(&mut c, image.id, "size");
    wait_for(&mut c, "true 200008");
}

#[test]
fn reload_starts_scripts_once() {
    let h = Harness::new(Config::default());
    let conf = tempfile::tempdir().unwrap();
    std::fs::create_dir(conf.path().join("scripts")).unwrap();
    let code = r#"
        yankit.on("startup", function() yankit.store.set("n", (yankit.store.get("n") or 0) + 1) end)
        yankit.action { name = "n", run = function() yankit.set_clipboard("n=" .. yankit.store.get("n")) end }
    "#;
    std::fs::write(conf.path().join("scripts/a.lua"), code).unwrap();
    h.daemon.set_script_data(conf.path().join("data"));
    h.daemon.set_config_path(Some(conf.path().join("config.toml")));
    h.text("x");
    let mut c = h.client();
    let id = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].id;
    let mut started = || {
        let r: yankit_proto::RunActionResult = c.call(method::RUN_ACTION, json!({ "id": id, "action": "lua:a.lua:n" })).unwrap();
        r.entry.unwrap().preview
    };
    assert_eq!(started(), "n=1");
    // Also when the scripts' own settings changed.
    std::fs::write(conf.path().join("config.toml"), "[scripts.\"a.lua\"]\ncapabilities = [\"net\"]").unwrap();
    h.daemon.reload_config().unwrap();
    assert_eq!(started(), "n=2");
}

/// Poll `list` until its first entry reads `want`.
fn wait_for(c: &mut Client, want: &str) {
    let mut first = String::new();
    for _ in 0..100 {
        let all: ListResult = c.call(method::LIST, json!({})).unwrap();
        first = all.items.first().map(|e| e.preview.clone()).unwrap_or_default();
        if first == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("expected {want:?} on top, found {first:?}");
}

#[test]
fn lua_programs_and_auto_reload() {
    let cfg = Config::parse("[scripts.\"a.lua\"]\ncapabilities = [\"exec\"]").unwrap();
    let h = Harness::new(cfg);
    let conf = tempfile::tempdir().unwrap();
    h.daemon.set_config_path(Some(conf.path().join("config.toml")));
    h.rt.spawn(Arc::clone(&h.daemon).run_script_requests());
    h.rt.spawn(yankitd::watch::scripts(Arc::clone(&h.daemon)));
    std::thread::sleep(Duration::from_millis(200));
    let mut c = h.client();
    h.text("hello");
    let id = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].id;

    // The directory does not exist yet; then a file appears, and changes.
    let scripts = conf.path().join("scripts");
    std::fs::create_dir(&scripts).unwrap();
    for (i, program) in ["rev", "tac"].iter().enumerate() {
        let code = format!(
            r#"yankit.action {{ name = "Run{i}", run = function(e)
                 yankit.spawn({{"{program}", input = e.text}}, function(r) yankit.set_clipboard(r.stdout .. "{i}") end)
               end }}"#
        );
        std::fs::write(scripts.join("a.lua"), code).unwrap();
        let name = format!("Run{i}");
        let loaded = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            let r: yankit_proto::ActionsResult = c.call(method::ACTIONS, IdParams { id }).unwrap();
            r.actions.iter().any(|a| a.name == name)
        });
        assert!(loaded, "{name} was not loaded by itself");
        let _: serde_json::Value = c.call(method::RUN_ACTION, json!({ "id": id, "action": format!("lua:a.lua:{name}") })).unwrap();
        wait_for(&mut c, ["olleh0", "hello1"][i]);
    }
}

#[test]
fn import_klipper_history3() {
    let h = Harness::new(Config::default());
    h.text("already here");
    let k = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(k.path().join("history3.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE main (uuid char(40) PRIMARY KEY, added_time REAL NOT NULL, last_used_time REAL,
                            mimetypes TEXT NOT NULL, text NTEXT, starred BOOLEAN);
         CREATE TABLE aux (uuid char(40) NOT NULL, mimetype TEXT NOT NULL, data_uuid char(40) NOT NULL,
                           PRIMARY KEY (uuid, mimetype));
         INSERT INTO main VALUES ('a', 1000.0, 1000.0, 'text/plain', 'old note', 1);
         INSERT INTO main VALUES ('b', 2000.0, 3000.0, 'text/plain', 'https://kde.org', 0);
         INSERT INTO main VALUES ('c', 2500.0, 2500.0, 'text/plain', 'already here', 1);
         INSERT INTO main VALUES ('d', 2600.0, 2600.0, 'text/plain', '   ', 0);",
    )
    .unwrap();
    drop(conn);

    let mut c = h.client();
    let r: yankit_proto::ImportResult =
        c.call(method::IMPORT_KLIPPER, json!({ "path": k.path().to_str().unwrap() })).unwrap();
    assert_eq!(r, yankit_proto::ImportResult { imported: 2, merged: 1, skipped: 1, expired: 0 });
    let strict = Harness::new(Config::parse("[privacy]\nignore_text = ['kde']").unwrap());
    let r: yankit_proto::ImportResult =
        strict.client().call(method::IMPORT_KLIPPER, json!({ "path": k.path().to_str().unwrap() })).unwrap();
    assert_eq!((r.imported, r.skipped), (2, 2), "rules apply to imports");

    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["already here", "https://kde.org", "old note"]);
    assert_eq!((all.items[1].created_at, all.items[1].last_used_at), (2_000_000, 3_000_000));
    assert!(all.items[0].pinned && all.items[2].pinned && !all.items[1].pinned);

    let err = c.call::<yankit_proto::ImportResult>(method::IMPORT_KLIPPER, json!({ "path": "/nonexistent" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::IMPORT_FAILED, .. })));
}

#[test]
fn ignored_text_is_not_stored() {
    let h = Harness::new(Config::parse(r"[privacy]
ignore_text = ['^tok_\w+$', 'BEGIN KEY']").unwrap());
    let conf = tempfile::tempdir().unwrap();
    std::fs::create_dir(conf.path().join("scripts")).unwrap();
    let code = r#"yankit.on("capture", function(e) if e.text == "swap" then e.text = "tok_new" end end)"#;
    std::fs::write(conf.path().join("scripts/a.lua"), code).unwrap();
    h.daemon.set_config_path(Some(conf.path().join("config.toml")));

    h.text("tok_abc");
    h.text("  tok_abc\n"); // as copied from a terminal
    h.text("one\nBEGIN KEY\ntwo");
    h.capture(Selection::Clipboard, &[("text/html", b"<b>tok_</b>abc")]);
    h.capture(Selection::Clipboard, &[("image/png", b"x"), ("text/plain", b"tok_abc")]);
    h.text("swap"); // a script turns it into a match
    h.text("about tok_abc");
    let mut c = h.client();
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["about tok_abc"]);

    // Asked for: saved.
    let r: yankit_proto::AddResult = c.call(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": "tok_mine" }] })).unwrap();
    assert!(r.created);

    // New rules apply at once and remove nothing.
    let r = c.call::<serde_json::Value>(method::CONFIG_SET, json!({ "values": { "privacy": { "ignore_text": ["^hush$"] } } }));
    r.unwrap();
    h.text("hush");
    h.text("tok_abc");
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["tok_abc", "tok_mine", "about tok_abc"]);
}

fn all(c: &mut Client) -> Vec<EntrySummary> {
    c.call::<ListResult>(method::LIST, json!({ "limit": 1000, "pins_first": true })).unwrap().items
}

/// Everything but the ID.
fn content(items: &[EntrySummary]) -> Vec<EntrySummary> {
    items.iter().map(|e| EntrySummary { id: 0, ..e.clone() }).collect()
}

fn import(c: &mut Client, path: &std::path::Path, dry_run: bool) -> yankit_proto::ImportResult {
    c.call(method::IMPORT, json!({ "path": path, "dry_run": dry_run })).unwrap()
}

#[test]
fn export_and_import() {
    use std::os::unix::fs::PermissionsExt;
    let a = Harness::new(Config::default());
    let mut c = a.client();
    let image = [b"\x89PNG".as_slice(), &[7; 100_000]].concat();
    a.text("plain");
    a.capture(Selection::Clipboard, &[("text/plain;charset=utf-8", "ünï\n".as_bytes()), ("text/html", b"<b>x</b>")]);
    a.capture(Selection::Clipboard, &[("image/png", &image)]);
    a.text(&"long ".repeat(20_000));
    for i in 0..450 {
        a.text(&format!("filler {i}"));
    }
    a.text("plain"); // used again
    let ids: Vec<i64> = all(&mut c).iter().map(|e| e.id).collect();
    let (first, rich, png) = (ids[ids.len() - 1], ids[ids.len() - 1], ids[ids.len() - 2]);
    assert_eq!(first, rich);
    // Pinned in another order than they were used.
    for id in [png, ids[5], rich] {
        c.call::<CountResult>(method::PIN, IdsParams { ids: vec![id] }).unwrap();
    }
    c.call::<CountResult>(method::TAG, json!({ "ids": [ids[7]], "tag": "work" })).unwrap();
    c.call::<EntrySummary>(method::NOTE, json!({ "id": ids[8], "text": "my note" })).unwrap();
    let before = all(&mut c);
    // Copies faster than one a millisecond got times ahead of the clock, and
    // an import does not accept the future.
    while before.iter().any(|e| e.last_used_at >= yankitd::daemon::now_ms()) {
        std::thread::sleep(Duration::from_millis(5));
    }

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("h.yankit");
    let r: yankit_proto::ExportResult = c.call(method::EXPORT, json!({ "path": file })).unwrap();
    assert_eq!(r, yankit_proto::ExportResult { entries: 454, encrypted: false, locked: 0 });
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let e = c.call::<yankit_proto::ExportResult>(method::EXPORT, json!({ "path": file })).unwrap_err();
    assert!(matches!(e, ClientError::Rpc(RpcError { code: RpcError::FILE_EXISTS, .. })));
    c.call::<yankit_proto::ExportResult>(method::EXPORT, json!({ "path": file, "overwrite": true })).unwrap();

    // Into an empty history: the same, also a second time.
    let b = Harness::new(Config::default());
    let mut d = b.client();
    let new = yankit_proto::ImportResult { imported: 454, ..Default::default() };
    assert_eq!(import(&mut d, &file, true), new);
    assert_eq!(all(&mut d), []);
    assert_eq!(import(&mut d, &file, false), new);
    let after = all(&mut d);
    assert_eq!(content(&after), content(&before));
    assert_eq!(import(&mut d, &file, false), yankit_proto::ImportResult { merged: 454, ..Default::default() });
    assert_eq!(all(&mut d), after);
    for (x, y) in before.iter().zip(&after) {
        let e: Entry = c.call(method::GET, IdParams { id: x.id }).unwrap();
        let f: Entry = d.call(method::GET, IdParams { id: y.id }).unwrap();
        assert_eq!((&e.text, &e.mimes), (&f.text, &f.mimes));
    }
    let png = after.iter().find(|e| e.kind == Kind::Image).unwrap().id;
    let r: ReadResult = d.call(method::READ, json!({ "id": png, "mime": "image/png" })).unwrap();
    assert_eq!(std::fs::read(r.path.unwrap()).unwrap(), image);

    // Only a part; other notes and tags are added to what is there.
    let work = dir.path().join("work.yankit");
    let r: yankit_proto::ExportResult = c.call(method::EXPORT, json!({ "path": work, "tag": "#Work" })).unwrap();
    assert_eq!(r.entries, 1);
    let r: yankit_proto::ExportResult = c.call(method::EXPORT, json!({ "path": dir.path().join("pins"), "pinned": true })).unwrap();
    assert_eq!(r.entries, 3);
    let noted = after.iter().find(|e| e.note.is_some()).unwrap().id;
    d.call::<EntrySummary>(method::NOTE, json!({ "id": noted, "text": "other" })).unwrap();
    import(&mut d, &file, false);
    assert_eq!(d.call::<Entry>(method::GET, IdParams { id: noted }).unwrap().summary.note.as_deref(), Some("other\nmy note"));

    // A damaged file changes nothing.
    let whole = std::fs::read(&file).unwrap();
    std::fs::write(&work, &whole[..whole.len() - 3000]).unwrap();
    let e = Harness::new(Config::default());
    let r = e.client().call::<yankit_proto::ImportResult>(method::IMPORT, json!({ "path": work }));
    assert!(r.unwrap_err().to_string().contains("damaged"));
    assert_eq!(all(&mut e.client()), []);
    assert!(std::fs::read_dir(dir.path()).unwrap().all(|f| !f.unwrap().file_name().to_string_lossy().starts_with('.')));
}

#[test]
fn import_never_pushes_out_what_is_there() {
    let a = Harness::new(Config::default());
    for i in 0..10 {
        a.text(&format!("new {i}"));
    }
    let mut c = a.client();
    let oldest = all(&mut c)[9].id;
    c.call::<CountResult>(method::PIN, IdsParams { ids: vec![oldest] }).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("h");
    c.call::<yankit_proto::ExportResult>(method::EXPORT, json!({ "path": file })).unwrap();

    let b = Harness::new(Config::parse("[history]\nmax_entries = 5\n[privacy]\nignore_text = ['new 9']").unwrap());
    let mut d = b.client();
    d.call::<yankit_proto::AddResult>(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": "mine 1" }] })).unwrap();
    d.call::<yankit_proto::AddResult>(method::ADD, json!({ "reps": [{ "mime": "text/plain", "text": "mine 2" }] })).unwrap();
    let r = yankit_proto::ImportResult { imported: 3, merged: 0, skipped: 1, expired: 6 };
    assert_eq!(import(&mut d, &file, true), r);
    assert_eq!(import(&mut d, &file, false), r);
    let mut left: Vec<String> = all(&mut d).into_iter().map(|e| e.preview).collect();
    left.sort();
    assert_eq!(left, ["mine 1", "mine 2", "new 0", "new 7", "new 8"]);
}

#[test]
fn edit_refuses_non_text_entries() {
    let h = Harness::new(Config::default());
    let png: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";
    h.capture(Selection::Clipboard, &[("image/png", png)]);
    let mut c = h.client();
    let id = c.call::<ListResult>(method::LIST, json!({})).unwrap().items[0].id;
    let err = c.call::<EntrySummary>(method::EDIT, json!({ "id": id, "text": "oops" })).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(RpcError { code: RpcError::INVALID_PARAMS, .. })));
    assert_eq!(c.call::<ListResult>(method::LIST, json!({})).unwrap().total, 1, "the image is kept");
}

#[test]
fn import_reports_items_dropped_by_limits() {
    let h = Harness::new(Config::parse("[history]\nmax_age = \"30d\"").unwrap());
    let k = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(k.path().join("history3.sqlite")).unwrap();
    let recent = yankitd::daemon::now_ms() as f64 / 1000.0 - 60.0;
    conn.execute_batch(&format!(
        "CREATE TABLE main (uuid char(40) PRIMARY KEY, added_time REAL NOT NULL, last_used_time REAL,
                            mimetypes TEXT NOT NULL, text NTEXT, starred BOOLEAN);
         CREATE TABLE aux (uuid char(40) NOT NULL, mimetype TEXT NOT NULL, data_uuid char(40) NOT NULL,
                           PRIMARY KEY (uuid, mimetype));
         INSERT INTO main VALUES ('a', 1000.0, 1000.0, 'text/plain', 'ancient', 0);
         INSERT INTO main VALUES ('b', {recent}, {recent}, 'text/plain', 'recent', 0);"
    ))
    .unwrap();
    drop(conn);
    let r: yankit_proto::ImportResult =
        h.client().call(method::IMPORT_KLIPPER, json!({ "path": k.path().to_str().unwrap() })).unwrap();
    assert_eq!(r, yankit_proto::ImportResult { imported: 1, merged: 0, skipped: 0, expired: 1 });
}

#[test]
fn config_get_set_reload() {
    let h = Harness::new(Config::default());
    let path = h._dir.path().join("config.toml");
    std::fs::write(&path, "# mine\n[history]\nmax_entries = 50 # small\n").unwrap();
    h.daemon.set_config_path(Some(path.clone()));
    h.daemon.reload_config().unwrap();
    let mut c = h.client();
    let mut sub = h.client();
    let _: serde_json::Value = sub.call(method::SUBSCRIBE, json!({})).unwrap();

    let r: yankit_proto::ConfigResult = c.call(method::CONFIG_GET, json!({})).unwrap();
    assert_eq!(r.config["history"]["max_entries"], 50);
    assert_eq!(r.path.as_deref(), Some(path.to_str().unwrap()));

    let r: yankit_proto::ConfigResult = c
        .call(
            method::CONFIG_SET,
            json!({ "values": { "history": { "max_entries": 3, "max_age": 3600 } },
                    "actions": [{ "name": "Rev", "command": "rev", "output": "copy" }] }),
        )
        .unwrap();
    assert_eq!(r.config["history"]["max_entries"], 3);
    assert_eq!(r.config["history"]["max_age"], 3600);
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.starts_with("# mine\n") && file.contains("max_entries = 3 # small"), "{file}");
    let n = sub.next_notification().unwrap();
    assert_eq!(n.method, "config_changed");

    // The new settings are live: retention and the configured action.
    for t in ["a", "b", "c", "d"] {
        h.text(t);
    }
    let all: ListResult = c.call(method::LIST, json!({})).unwrap();
    assert_eq!(previews(&all), ["d", "c", "b"]);
    let a: yankit_proto::ActionsResult = c.call(method::ACTIONS, IdParams { id: all.items[0].id }).unwrap();
    assert!(a.actions.iter().any(|x| x.name == "Rev"));

    // Invalid changes are refused and leave the file alone.
    let err = c.call::<yankit_proto::ConfigResult>(method::CONFIG_SET, json!({ "values": { "history": { "sync": "sideways" } } }));
    assert!(matches!(err, Err(ClientError::Rpc(RpcError { code: RpcError::INVALID_PARAMS, .. }))));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), file);

    // Hand edits are picked up by reload; a broken file keeps the settings.
    std::fs::write(&path, "[history]\nmax_entries = 9\n").unwrap();
    let r: yankit_proto::ConfigResult = c.call(method::CONFIG_RELOAD, json!({})).unwrap();
    assert_eq!(r.config["history"]["max_entries"], 9);
    std::fs::write(&path, "[history\n").unwrap();
    assert!(c.call::<yankit_proto::ConfigResult>(method::CONFIG_RELOAD, json!({})).is_err());
    assert_eq!(h.daemon.settings().cfg.history.max_entries, 9);
}

#[test]
fn bulk_pin_and_unpin() {
    let h = Harness::new(Config::default());
    for t in ["a", "b", "c"] {
        h.text(t);
    }
    let mut c = h.client();
    let ids: Vec<i64> = c.call::<ListResult>(method::LIST, json!({})).unwrap().items.iter().map(|e| e.id).collect();
    let r: CountResult = c.call(method::PIN, json!({ "ids": [ids[0], ids[2], 999] })).unwrap();
    assert_eq!(r.count, 2, "missing ids are not counted");
    let pinned: ListResult = c.call(method::LIST, json!({ "pinned": true })).unwrap();
    assert_eq!(pinned.total, 2);
    let r: CountResult = c.call(method::UNPIN, json!({ "ids": ids })).unwrap();
    assert_eq!(r.count, 3);
    assert_eq!(c.call::<ListResult>(method::LIST, json!({ "pinned": true })).unwrap().total, 0);
    // The single-id form still returns the entry.
    let e: EntrySummary = c.call(method::PIN, IdParams { id: ids[1] }).unwrap();
    assert!(e.pinned);
}

#[test]
fn join_makes_a_new_entry() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    h.text("one\n");
    h.capture(Selection::Clipboard, &[("text/plain;charset=utf-8", b"two"), ("text/html", b"<b>two</b>")]);
    h.capture(Selection::Clipboard, &[("image/png", b"\x89PNG not really")]);
    h.text("three");
    let mut join = |p: serde_json::Value| c.call::<yankit_proto::JoinResult>(method::JOIN, p);
    let ids: Vec<i64> = {
        let all: ListResult = h.client().call(method::LIST, ListParams { limit: 10, ..Default::default() }).unwrap();
        all.items.iter().map(|e| e.id).collect()
    };
    assert_eq!(ids.len(), 4);
    let text = |id| h.client().call::<Entry>(method::GET, IdParams { id }).unwrap();

    let r = join(json!({"ids": ids, "oldest_first": true})).unwrap();
    assert_eq!((r.joined, r.skipped), (3, 1));
    let e = text(r.entry.id);
    assert_eq!(e.text.as_deref(), Some("one\ntwo\nthree"));
    assert_eq!(e.mimes, ["text/plain;charset=utf-8"]);
    // In the given order, each once, and unknown entries left out.
    let r = join(json!({"ids": [ids[0], ids[3], ids[0], 999], "separator": ", "})).unwrap();
    assert_eq!((text(r.entry.id).text.as_deref(), r.joined, r.skipped), (Some("three, one"), 2, 1));
    let image = ids.iter().copied().find(|id| text(*id).summary.kind == Kind::Image).unwrap();
    assert!(join(json!({"ids": [image]})).is_err());
    // Without a clipboard nothing is stored.
    let before: Stats = h.client().call(method::STATS, json!({})).unwrap();
    assert!(join(json!({"ids": ids, "separator": "-", "copy": true})).is_err());
    let after: Stats = h.client().call(method::STATS, json!({})).unwrap();
    assert_eq!((before.entries, after.entries), (6, 6));
}

#[test]
fn moving_a_pin_tells_everyone_the_order() {
    let h = Harness::new(Config::default());
    let (mut c, mut watcher) = (h.client(), h.client());
    for t in ["a", "b", "c"] {
        h.text(t);
    }
    let all: ListResult = c.call(method::LIST, ListParams { limit: 10, ..Default::default() }).unwrap();
    let ids: Vec<i64> = all.items.iter().rev().map(|e| e.id).collect();
    let _: CountResult = c.call(method::PIN, IdsParams { ids: ids[..2].to_vec() }).unwrap();
    let _: serde_json::Value = watcher.call(method::SUBSCRIBE, json!({})).unwrap();
    let r: yankit_proto::PinOrder = c.call(method::PIN_MOVE, json!({"id": ids[1], "to": ids[0]})).unwrap();
    assert_eq!(r.ids, [ids[1], ids[0]]);
    let n = watcher.next_notification().unwrap();
    assert_eq!((n.method.as_str(), &n.params["ids"]), ("pins_reordered", &json!([ids[1], ids[0]])));
    assert!(c.call::<serde_json::Value>(method::PIN_MOVE, json!({"id": ids[2], "to": ids[0]})).is_err());
}

#[test]
fn join_takes_text_from_html_and_file_lists() {
    let h = Harness::new(Config::default());
    h.capture(Selection::Clipboard, &[("text/html", b"<p>a &amp; <b>b</b></p><p>c</p>")]);
    h.capture(Selection::Clipboard, &[("text/uri-list", b"file:///tmp/my%20file\r\n")]);
    let r: yankit_proto::JoinResult = h.client().call(method::JOIN, json!({"ids": [1, 2]})).unwrap();
    let e: Entry = h.client().call(method::GET, IdParams { id: r.entry.id }).unwrap();
    assert_eq!(e.text.as_deref(), Some("a & b\nc\n/tmp/my file"));
    // Pasting in sequence needs a clipboard.
    assert!(h.client().call::<serde_json::Value>(method::SEQUENCE_START, json!({"ids": [1]})).is_err());
    let s: yankit_proto::SequenceStatus = h.client().call(method::SEQUENCE_STATUS, json!({})).unwrap();
    assert_eq!((s.left, s.total), (0, 0));
}

#[test]
fn reads_text_in_images() {
    let dir = tempfile::tempdir().unwrap();
    // Not Tesseract: the "image" is its own text, unless it says otherwise.
    let program = dir.path().join("reader");
    let cfg = format!("[ocr]\nenabled = true\ncommand = [{program:?}, '{{languages}}']\n[privacy]\nignore_text = ['^tok_']");
    let h = Harness::new(Config::parse(&cfg).unwrap());
    h.rt.spawn(Arc::clone(&h.daemon).run_ocr());
    let mut c = h.client();
    let status = |c: &mut Client| c.call::<yankit_proto::OcrStatus>(method::OCR_STATUS, json!({})).unwrap();
    let wait = |c: &mut Client, read, failed| {
        for _ in 0..200 {
            let s = status(c);
            if (s.read, s.failed, s.waiting) == (read, failed, 0) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("{:?}", status(c));
    };
    h.capture(Selection::Clipboard, &[("image/png", b"first words")]);
    h.capture(Selection::Clipboard, &[("image/png", b"FAIL")]);
    h.capture(Selection::Clipboard, &[("image/png", b"login tok_abc")]);
    std::thread::sleep(Duration::from_millis(200));
    let s = status(&mut c);
    assert_eq!((s.state, s.read, s.waiting), (yankit_proto::OcrState::NoProgram, 0, 3), "they wait");

    // Installed while yankit runs: asking for the state is enough.
    use std::os::unix::fs::PermissionsExt;
    let script = "#!/bin/sh\nt=$(cat); [ \"$t\" = FAIL ] && exit 1; echo \"$t $1\"\n";
    let tmp = dir.path().join("tmp");
    std::fs::write(&tmp, script).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&tmp, &program).unwrap();
    wait(&mut c, 2, 1);
    let find = |c: &mut Client, q: &str| c.call::<ListResult>(method::LIST, json!({ "query": q })).unwrap().items;
    let hit = find(&mut c, "words").remove(0);
    assert_eq!(hit.snippet.as_ref().unwrap().text, "first words eng");
    assert_eq!(c.call::<Entry>(method::GET, IdParams { id: hit.id }).unwrap().image_text.as_deref(), Some("first words eng"));
    assert!(find(&mut c, "login").is_empty(), "it has text that is never saved");

    // A new one is read at once; other languages read all of them again.
    h.capture(Selection::Clipboard, &[("image/png", b"second")]);
    wait(&mut c, 3, 1);
    let conf = dir.path().join("config.toml");
    std::fs::write(&conf, cfg.replace("[ocr]", "[ocr]\nlanguages = ['tam', 'eng']")).unwrap();
    h.daemon.set_config_path(Some(conf));
    h.daemon.reload_config().unwrap();
    wait(&mut c, 3, 1);
    assert_eq!(find(&mut c, "tam+eng").len(), 2);

    // Off: nothing is read, and what was read is still found.
    c.call::<serde_json::Value>(method::CONFIG_SET, json!({ "values": { "ocr": { "enabled": false } } })).unwrap();
    h.capture(Selection::Clipboard, &[("image/png", b"third")]);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(status(&mut c).waiting, 1);
    assert_eq!(find(&mut c, "second").len(), 1);
}

#[test]
fn templates() {
    let h = Harness::new(Config::parse("[privacy]\nignore_text = ['^tok_']").unwrap());
    let mut c = h.client();
    let add = |c: &mut Client, text: &str, tags: &[&str]| {
        let p = json!({ "reps": [{ "mime": "text/plain", "text": text }], "tags": tags });
        c.call::<yankit_proto::AddResult>(method::ADD, p).unwrap().entry.id
    };
    let fill = |c: &mut Client, id: i64, values: serde_json::Value| {
        c.call::<EntrySummary>(method::TEMPLATE_FILL, json!({ "id": id, "values": values }))
    };
    let id = add(&mut c, "Hello {{ask:Name}},\n{{clipboard}} {{ ask:Name }} {{user.name}}", &["template"]);
    let error = fill(&mut c, id, json!({ "Name": "Ada" })).unwrap_err().to_string();
    assert!(error.contains("no text on the clipboard"), "{error}");

    h.capture(Selection::Clipboard, &[("text/plain", b"{{date}}")]);
    let e = fill(&mut c, id, json!({ "Name": "Ada" })).unwrap();
    let e: Entry = c.call(method::GET, IdParams { id: e.id }).unwrap();
    assert_eq!(e.text.as_deref(), Some("Hello Ada,\n{{date}} Ada {{user.name}}"));
    assert!(e.summary.tags.is_empty(), "the result is no template");
    let f: yankit_proto::TemplateFields = c.call(method::TEMPLATE_FIELDS, IdParams { id }).unwrap();
    assert_eq!((f.asks.len(), f.problem), (1, None));
    assert!(fill(&mut c, id, json!({})).unwrap_err().to_string().contains("Name"));

    // What is on the clipboard now is not stored: never the older text instead.
    h.capture(Selection::Clipboard, &[("text/plain", b"tok_secret")]);
    let error = fill(&mut c, id, json!({ "Name": "Ada" })).unwrap_err().to_string();
    assert!(error.contains("not in the history"), "{error}");
    // Nor something that has no text, or that was deleted.
    h.capture(Selection::Clipboard, &[("image/png", b"x")]);
    assert!(fill(&mut c, id, json!({ "Name": "Ada" })).is_err());
    h.capture(Selection::Primary, &[("text/plain", b"highlighted")]);
    assert!(fill(&mut c, id, json!({ "Name": "Ada" })).is_err(), "the mouse selection is not the clipboard");

    // Code is safe without the tag, and nothing is stored if it cannot be copied.
    let code = add(&mut c, "{{date}}", &[]);
    assert!(fill(&mut c, code, json!({})).unwrap_err().to_string().contains("not a template"));
    let before = c.call::<Stats>(method::STATS, json!({})).unwrap().entries;
    let error = c.call::<EntrySummary>(method::TEMPLATE_FILL, json!({ "id": id, "values": { "Name": "x" }, "target": "clipboard" }));
    assert!(error.is_err());
    assert_eq!(c.call::<Stats>(method::STATS, json!({})).unwrap().entries, before);
}

#[test]
fn undo_and_times() {
    let h = Harness::new(Config::default());
    h.rt.spawn(Arc::clone(&h.daemon).run_undo());
    let mut c = h.client();
    let count = |c: &mut Client, p: serde_json::Value| c.call::<ListResult>(method::LIST, p).unwrap().total;
    assert!(c.call::<serde_json::Value>(method::UNDO, json!({})).unwrap_err().to_string().contains("nothing to undo"));
    h.capture(Selection::Clipboard, &[("text/plain", b"one")]);
    h.capture(Selection::Clipboard, &[("text/plain", b"two @today")]);
    let r: CountResult = c.call(method::CLEAR, json!({ "keep_pinned": true })).unwrap();
    assert_eq!((r.count, r.undo, count(&mut c, json!({}))), (2, true, 0));
    let r: yankit_proto::UndoResult = c.call(method::UNDO, json!({})).unwrap();
    assert_eq!((r.ids.len(), count(&mut c, json!({}))), (2, 2));

    assert_eq!(count(&mut c, json!({ "query": "@today" })), 2);
    assert_eq!(count(&mut c, json!({ "query": "@1h one" })), 1);
    assert_eq!(count(&mut c, json!({ "query": "@yesterday" })), 0);
    assert_eq!(count(&mut c, json!({ "query": "^one$", "regex": true, "when": "today" })), 1);
    assert_eq!(count(&mut c, json!({ "query": "^one$", "regex": true, "when": "..2020" })), 0);
    assert!(c.call::<ListResult>(method::LIST, json!({ "when": "soon" })).is_err());
}

#[test]
fn reads_qr_codes_in_images() {
    let png = |text: &str| {
        let code = qrcode::QrCode::new(text).unwrap();
        let (n, colors) = (code.width() as u32, code.to_colors());
        let image = image::GrayImage::from_fn((n + 8) * 4, (n + 8) * 4, |x, y| {
            let (x, y) = ((x / 4).wrapping_sub(4), (y / 4).wrapping_sub(4));
            let dark = x < n && y < n && colors[(y * n + x) as usize] == qrcode::Color::Dark;
            image::Luma([if dark { 0 } else { 255 }])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let h = Harness::new(Config::parse("[privacy]\nignore_text = ['^tok_']").unwrap());
    let mut c = h.client();
    h.capture(Selection::Clipboard, &[("image/png", &png("tok_abc"))]);
    h.capture(Selection::Clipboard, &[("image/png", &png("https://qr.example/1"))]);
    h.rt.spawn(Arc::clone(&h.daemon).run_qr()); // also images from before
    let find = |c: &mut Client, q: &str| c.call::<ListResult>(method::LIST, json!({ "query": q })).unwrap().items;
    for _ in 0..200 {
        if !find(&mut c, "qr.example").is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    h.capture(Selection::Clipboard, &[("image/png", &png("https://qr.example/2"))]);
    for _ in 0..200 {
        if find(&mut c, "qr.example").len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let hits = find(&mut c, "qr.example/2");
    assert_eq!(hits.len(), 1);
    let e: Entry = c.call(method::GET, json!({ "id": hits[0].id })).unwrap();
    assert_eq!(e.codes, ["https://qr.example/2"]);
    // The images are read newest first, so the one with the token was read, too, or is now.
    std::thread::sleep(Duration::from_millis(400));
    assert!(find(&mut c, "tok_").is_empty(), "matches a rule");
    assert_eq!(find(&mut c, "").len(), 3, "the image is kept");
}

#[test]
fn entries_in_other_forms() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    h.capture(Selection::Clipboard, &[("text/plain", b"Hi there"), ("text/html", b"<p>Hi <b>there</b></p>")]);
    h.text("name,age\nAnn,30");
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4, 4).write_to(&mut png, image::ImageFormat::Bmp).unwrap();
    h.capture(Selection::Clipboard, &[("image/bmp", png.get_ref())]);
    let items = all(&mut c);
    let (image, table, rich) = (items[0].id, items[1].id, items[2].id);
    let mut names = |id| {
        let r: yankit_proto::ActionsResult = c.call(method::ACTIONS, IdParams { id }).unwrap();
        r.actions.into_iter().map(|a| a.id).filter(|a| a.contains("file") || a.contains("json") || a.contains("markdown")).collect::<Vec<_>>()
    };
    assert_eq!(names(rich), ["builtin:markdown", "builtin:file-md", "builtin:file-html", "builtin:file-txt"]);
    assert_eq!(names(table), ["builtin:json", "builtin:file-txt"]);
    assert_eq!(names(image), ["builtin:file-png"]);

    let mut file = |id: i64, format: Option<&str>| {
        let r: Result<serde_json::Value, _> = c.call(method::FILE, json!({ "id": id, "format": format }));
        r.map(|r| std::path::PathBuf::from(r["path"].as_str().unwrap()))
    };
    let path = file(rich, Some("md")).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Hi **there**");
    assert!(path.file_name().unwrap().to_str().unwrap().starts_with("Text 20"), "{path:?}");
    assert_eq!(std::fs::read_to_string(file(rich, None).unwrap()).unwrap(), "Hi there");
    assert!(file(table, Some("html")).is_err() && file(table, Some("png")).is_err() && file(image, Some("txt")).is_err() && file(999, None).is_err());
    assert_eq!(file(image, None).unwrap().extension().unwrap(), "bmp");
    assert!(std::fs::read(file(image, Some("png")).unwrap()).unwrap().starts_with(b"\x89PNG"));
    let _: serde_json::Value = c.call(method::DELETE, json!({ "ids": [rich] })).unwrap();
    assert!(!path.exists(), "the file of a deleted entry goes too");
}

#[test]
fn next_copy_is_not_saved() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    let mut skip = |p: serde_json::Value| drop(c.call::<serde_json::Value>(method::SKIP_NEXT, p).unwrap());
    h.text("one");
    let on = || h.client().call::<serde_json::Value>(method::STATS, json!({})).unwrap()["skip_next"] == true;
    let mut watch = h.client();
    let _: serde_json::Value = watch.call(method::SUBSCRIBE, json!({})).unwrap();
    skip(json!({}));
    assert!(on());
    h.text("hidden");
    assert!(!on());
    for active in [true, false] {
        let n = watch.next_notification().unwrap();
        assert_eq!((n.method.as_str(), n.params["active"].as_bool()), ("skip_next_changed", Some(active)));
    }
    h.text("two");
    skip(json!({}));
    skip(json!({ "cancel": true }));
    h.text("three");
    assert_eq!(all(&mut h.client()).iter().map(|e| e.preview.as_str()).collect::<Vec<_>>(), ["three", "two", "one"]);

    // Highlighting the text does not save it either.
    let h = Harness::new(Config::parse("[history]\nignore_primary = false").unwrap());
    let mut c = h.client();
    let _: serde_json::Value = c.call(method::SKIP_NEXT, json!({})).unwrap();
    let primary = |t: &str| h.capture(Selection::Primary, &[("text/plain;charset=utf-8", t.as_bytes())]);
    primary("hidden");
    h.text("hidden");
    primary("hidden");
    primary("shown");
    assert_eq!(all(&mut c).iter().map(|e| e.preview.as_str()).collect::<Vec<_>>(), ["shown"]);
}

#[test]
fn compare_two_entries() {
    let h = Harness::new(Config::default());
    let mut c = h.client();
    h.text("one\ntwo\nthree");
    h.capture(Selection::Clipboard, &[("text/html", b"<p>one</p><p>2</p>")]);
    h.text("one\ntwo  \nthree");
    h.capture(Selection::Clipboard, &[("image/png", b"\x89PNG\r\n\x1a\n")]);
    let e = all(&mut c);
    let id = |i: usize| e[e.len() - 1 - i].id;
    let (first, html, spaces) = (id(0), id(1), id(2));
    let mut compare = |p: serde_json::Value| c.call::<yankit_proto::CompareResult>(method::COMPARE, p);
    let r = compare(json!({ "a": spaces, "b": first, "oldest_first": true })).unwrap();
    assert_eq!((r.left.id, r.right.id, r.identical), (first, spaces, false));
    assert_eq!(r.rows.iter().filter(|r| r.kind != yankit_proto::RowKind::Same).count(), 1);
    let r = compare(json!({ "a": spaces, "b": first, "ignore_spaces": true })).unwrap();
    assert!(r.left.id == spaces && !r.identical && r.rows.iter().all(|r| r.kind == yankit_proto::RowKind::Same));
    assert!(compare(json!({ "a": first, "b": first })).unwrap().identical);
    assert!(compare(json!({ "a": first, "b": html })).unwrap().rows.len() > 2, "formatted text as plain text");
    assert!(compare(json!({ "a": first, "b": 999 })).is_err());
    if e.len() == 4 {
        assert!(compare(json!({ "a": first, "b": id(3) })).is_err(), "an image has no text");
    }
}

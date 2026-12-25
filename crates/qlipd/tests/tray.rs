//! The tray icon, against a fake panel on a private session bus.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use qlip_proto::{Client, SubscribeParams, method};
use serde_json::{Value as Json, json};
use tokio::sync::mpsc;
use zbus::zvariant::{OwnedValue, Value};

struct Killed(Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Watcher(mpsc::UnboundedSender<String>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str) {
        self.0.send(service.into()).unwrap();
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
}

async fn panel(addr: &str) -> (zbus::Connection, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let conn = zbus::connection::Builder::address(addr)
        .unwrap()
        .serve_at("/StatusNotifierWatcher", Watcher(tx))
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .build()
        .await
        .unwrap();
    (conn, rx)
}

async fn next(rx: &mut mpsc::UnboundedReceiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("an icon registers").unwrap()
}

async fn eventually(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if ok().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out: {what}");
}

type Layout = (i32, std::collections::HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// Menu entries as (id, label); separators have no label.
async fn menu(c: &zbus::Connection, icon: &str) -> Vec<(i32, String)> {
    let r = c
        .call_method(Some(icon), "/MenuBar", Some("com.canonical.dbusmenu"), "GetLayout", &(0i32, -1i32, Vec::<&str>::new()))
        .await
        .unwrap();
    let (_, root): (u32, Layout) = r.body().deserialize().unwrap();
    root.2
        .into_iter()
        .filter_map(|v| {
            let (id, props, _): Layout = Value::from(v).try_into().unwrap();
            Some((id, String::try_from(props.get("label")?.try_clone().unwrap()).unwrap()))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn icon_follows_recording_and_settings() {
    let bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut bus) = bus.map(Killed) else {
        eprintln!("skipped: dbus-daemon is not installed");
        return;
    };
    let mut addr = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut addr).unwrap();
    let addr = addr.trim();

    // No panel yet, as at login.
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("qlip.sock");
    let _daemon = Killed(
        Command::new(env!("CARGO_BIN_EXE_qlipd"))
            .arg("--no-wayland")
            .args(["--config".as_ref(), dir.path().join("config.toml").as_os_str()])
            .args(["--data-dir".as_ref(), dir.path().join("data").as_os_str()])
            .args(["--socket".as_ref(), socket.as_os_str()])
            .env("DBUS_SESSION_BUS_ADDRESS", addr)
            .spawn()
            .unwrap(),
    );
    eventually("qlipd starts", async || socket.exists()).await;
    let call = |m: &str, p: Json| -> Json { Client::connect_to(&socket).unwrap().call(m, p).unwrap() };
    let paused = || call(method::STATS, json!({}))["paused"].as_bool().unwrap();
    call(method::PAUSE, json!({}));
    tokio::time::sleep(Duration::from_millis(300)).await;

    let (conn, mut icons) = panel(addr).await;
    let icon = next(&mut icons).await;
    let get = async |name: &str| -> String {
        let p = zbus::Proxy::new(&conn, icon.clone(), "/StatusNotifierItem", "org.kde.StatusNotifierItem").await.unwrap();
        p.get_property::<String>(name).await.unwrap()
    };
    assert_eq!(get("IconName").await, "media-playback-pause");
    let labels: Vec<_> = menu(&conn, &icon).await.into_iter().map(|m| m.1).collect();
    assert_eq!(labels, ["Open history", "Manager", "Resume recording", "Settings"]);

    // A left click asks the running popup to show.
    let mut ui = Client::connect_to(&socket).unwrap();
    let _: Json = ui.call(method::SUBSCRIBE, SubscribeParams { ui: true }).unwrap();
    let click = async |m: &str| {
        conn.call_method(Some(icon.as_str()), "/StatusNotifierItem", Some("org.kde.StatusNotifierItem"), m, &(0i32, 0i32))
            .await
            .unwrap();
    };
    click("Activate").await;
    assert_eq!(ui.next_notification().unwrap().method, "ui_show");

    // A middle click resumes, and the icon goes away.
    let there = async || {
        let dbus = zbus::fdo::DBusProxy::new(&conn).await.unwrap();
        dbus.name_has_owner(icon.as_str().try_into().unwrap()).await.unwrap()
    };
    assert!(there().await);
    click("SecondaryActivate").await;
    eventually("recording resumes", async || !paused()).await;
    eventually("the icon goes away", async || !there().await).await;

    // Always shown: the menu pauses, and the icon stays.
    call(method::CONFIG_SET, json!({ "values": { "ui": { "tray": "always" } } }));
    let icon = next(&mut icons).await;
    let name = async || {
        let p = zbus::Proxy::new(&conn, icon.clone(), "/StatusNotifierItem", "org.kde.StatusNotifierItem").await.unwrap();
        p.get_property::<String>("IconName").await.unwrap()
    };
    assert_eq!(name().await, "edit-paste");
    let items = menu(&conn, &icon).await;
    let id = items.iter().find(|m| m.1 == "Pause for 10 minutes").unwrap().0;
    conn.call_method(Some(icon.as_str()), "/MenuBar", Some("com.canonical.dbusmenu"), "Event", &(id, "clicked", Value::from(0i32), 0u32))
        .await
        .unwrap();
    eventually("the menu pauses", async || paused()).await;
    assert!(call(method::STATS, json!({}))["paused_until"].is_i64());
    eventually("the icon changes", async || name().await == "media-playback-pause").await;

    // The panel restarts.
    drop(icons);
    conn.close().await.unwrap();
    let (_conn, mut icons) = panel(addr).await;
    next(&mut icons).await;

    call(method::CONFIG_SET, json!({ "values": { "ui": { "tray": "never" } } }));
}

//! Encrypting the history with a real GNOME Keyring: its files are in a
//! temporary directory, on a bus that cannot start the user's own services.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use common::{eventually, yankitd};
use yankit_proto::{AddParams, AddRep, Client, EncryptionState, EncryptionStatus, ListParams, ListResult, RecoveryKey, RpcError, UnlockParams, method};
use serde_json::{Value, json};

const SECRET: &str = "correct horse battery";

struct Keyring(Child);
impl Drop for Keyring {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `None` if GNOME Keyring is not installed. Without a password it starts locked.
async fn keyring(addr: &str, dir: &Path, password: Option<&str>) -> Option<Keyring> {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let mut cmd = Command::new("gnome-keyring-daemon");
    cmd.args(["--foreground", "--components=secrets", "--control-directory"]).arg(&run);
    if password.is_some() {
        cmd.arg("--unlock");
    }
    let child = cmd
        .env("DBUS_SESSION_BUS_ADDRESS", addr)
        .env("HOME", dir)
        .env("XDG_DATA_HOME", dir.join("home"))
        .env("XDG_RUNTIME_DIR", &run)
        .env_remove("GNOME_KEYRING_CONTROL")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        eprintln!("skipped: gnome-keyring-daemon is not installed");
        return None;
    };
    child.stdin.take().unwrap().write_all(password.unwrap_or_default().as_bytes()).unwrap();
    let child = Keyring(child);
    let conn = zbus::connection::Builder::address(addr).unwrap().build().await.unwrap();
    let bus = zbus::fdo::DBusProxy::new(&conn).await.unwrap();
    eventually("the keyring starts", async || bus.name_has_owner("org.freedesktop.secrets".try_into().unwrap()).await.unwrap()).await;
    Some(child)
}

/// Clients block, so they may not run on the test's own thread for long.
fn client(socket: &Path) -> Client {
    Client::connect_to(socket).unwrap()
}

fn status(c: &mut Client) -> EncryptionStatus {
    c.call(method::ENCRYPTION_STATUS, json!({})).unwrap()
}

fn add(c: &mut Client, text: &str) {
    let rep = AddRep { mime: "text/plain".into(), text: Some(text.into()), base64: None, path: None };
    let _: Value = c.call(method::ADD, AddParams { reps: vec![rep], ..Default::default() }).unwrap();
}

fn count(c: &mut Client, query: &str) -> usize {
    let p = ListParams { limit: 500, query: Some(query.into()), ..Default::default() };
    c.call::<ListResult>(method::LIST, p).unwrap().items.len()
}

fn code(r: Result<Value, yankit_proto::ClientError>) -> i64 {
    match r {
        Err(yankit_proto::ClientError::Rpc(e)) => e.code,
        r => panic!("expected an error, got {r:?}"),
    }
}

fn files_with_secret(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            found.extend(files_with_secret(&e.path()));
        } else if std::fs::read(e.path()).unwrap().windows(SECRET.len()).any(|w| w == SECRET.as_bytes()) {
            found.push(e.path());
        }
    }
    found
}

fn enable(c: &mut Client) -> Result<EncryptionStatus, yankit_proto::ClientError> {
    let key: RecoveryKey = c.call(method::ENCRYPTION_PREPARE, json!({}))?;
    c.call(method::ENCRYPTION_ENABLE, key)
}

#[tokio::test]
async fn on_locked_unlocked_and_off() {
    let Some((_bus, addr)) = common::closed_bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");

    // Without a password store nothing changes.
    let (daemon, socket) = yankitd(&addr, dir.path()).await;
    let mut c = client(&socket);
    for n in 0..20 {
        add(&mut c, &format!("{SECRET} {n}"));
    }
    add(&mut c, &format!("{SECRET} large {}", "x".repeat(100_000)));
    assert_eq!(code(c.call(method::ENCRYPTION_ENABLE, json!({"recovery_key": "A".repeat(56)}))), RpcError::ENCRYPTION_FAILED);
    let e = enable(&mut c).unwrap_err().to_string();
    assert!(e.contains("no password store"), "{e}");
    assert_eq!(status(&mut c).state, EncryptionState::Off);
    assert!(!data.join("active.json").exists());

    let Some(store) = keyring(&addr, dir.path(), Some("pw")).await else { return };
    let key: RecoveryKey = c.call(method::ENCRYPTION_PREPARE, json!({})).unwrap();
    assert_eq!(status(&mut c).state, EncryptionState::Off, "only prepared");
    let s: EncryptionStatus = c.call(method::ENCRYPTION_ENABLE, key.clone()).unwrap();
    assert_eq!(s.state, EncryptionState::On);
    let old = [data.join("blobs"), data.join("yankit.db")].map(|p| p.to_string_lossy().into_owned());
    assert_eq!(s.readable, old);
    assert_eq!(count(&mut c, SECRET), 21);
    add(&mut c, "written after the switch");

    // An export is readable, and says so; importing it changes nothing.
    let file = dir.path().join("export");
    let r: yankit_proto::ExportResult = c.call(method::EXPORT, json!({ "path": file })).unwrap();
    assert!(r.encrypted);
    assert!(std::fs::read(&file).unwrap().windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    let i: yankit_proto::ImportResult = c.call(method::IMPORT, json!({ "path": file })).unwrap();
    assert_eq!((i.imported, i.merged), (0, r.entries));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(code(c.call(method::ENCRYPTION_PREPARE, json!({}))), RpcError::ENCRYPTION_FAILED);

    // A restart finds the key by itself.
    drop((c, daemon));
    std::fs::remove_file(&socket).unwrap();
    let (daemon, socket) = yankitd(&addr, dir.path()).await;
    let mut c = client(&socket);
    eventually("it unlocks", async || status(&mut c).state == EncryptionState::On).await;
    assert_eq!((count(&mut c, SECRET), count(&mut c, "after the switch")), (21, 1));
    for path in files_with_secret(&data) {
        assert!(!path.to_string_lossy().contains("history-"), "{}", path.display());
    }

    // The keyring is locked: yankit runs, says so, and writes nothing readable.
    drop((c, daemon, store));
    std::fs::remove_file(&socket).unwrap();
    let store = keyring(&addr, dir.path(), None).await.unwrap();
    let (daemon, socket) = yankitd(&addr, dir.path()).await;
    let mut c = client(&socket);
    eventually("it says why", async || status(&mut c).reason.is_some()).await;
    let s = status(&mut c);
    assert_eq!((s.state, s.reason.as_deref()), (EncryptionState::Locked, Some("the password store is locked")));
    assert_eq!(code(c.call(method::LIST, json!({}))), RpcError::LOCKED);
    assert_eq!(code(c.call(method::ENCRYPTION_DISABLE, json!({}))), RpcError::LOCKED);
    assert_eq!(code(c.call(method::EXPORT, json!({ "path": dir.path().join("none") }))), RpcError::LOCKED);
    assert!(!dir.path().join("none").exists());
    let _: Value = c.call(method::CONFIG_GET, json!({})).unwrap();
    // A wrong recovery key, then the right one.
    let wrong = yankit_store::Key::generate().unwrap().recovery().to_string();
    let unlock = |k: &str| UnlockParams { recovery_key: Some(k.into()) };
    assert_eq!(code(c.call(method::ENCRYPTION_UNLOCK, unlock(&wrong))), RpcError::ENCRYPTION_FAILED);
    assert_eq!(status(&mut c).state, EncryptionState::Locked);
    drop(store); // so that saving the key again cannot wait for a dialog
    let s: EncryptionStatus = c.call(method::ENCRYPTION_UNLOCK, unlock(&key.recovery_key.to_lowercase())).unwrap();
    assert_eq!((s.state, s.reason), (EncryptionState::On, None));
    assert_eq!(count(&mut c, SECRET), 21);

    let s: EncryptionStatus = c.call(method::ENCRYPTION_DISABLE, json!({})).unwrap();
    assert_eq!(s.state, EncryptionState::Off);
    assert_eq!((count(&mut c, SECRET), count(&mut c, "after the switch")), (21, 1));
    drop((c, daemon));
    std::fs::remove_file(&socket).unwrap();
    let (_daemon, socket) = yankitd(&addr, dir.path()).await;
    assert_eq!(count(&mut client(&socket), SECRET), 21);
}

/// `kill -9` at any moment of the switch, both ways.
#[tokio::test]
async fn killed_while_switching() {
    let Some((_bus, addr)) = common::closed_bus() else { return };
    let dir = tempfile::tempdir().unwrap();
    let Some(_store) = keyring(&addr, dir.path(), Some("pw")).await else { return };
    let (mut daemon, mut socket) = yankitd(&addr, dir.path()).await;
    let mut c = client(&socket);
    for n in 0..60 {
        add(&mut c, &format!("{SECRET} {n} {}", if n % 3 == 0 { "y".repeat(80_000 + n) } else { String::new() }));
    }
    let started = std::time::Instant::now();
    enable(&mut c).unwrap();
    let takes = started.elapsed();
    let (mut on, mut off) = (0, 0);
    let mut before = true;
    let mut switched = 0;
    for round in 0..24 {
        let encrypted = status(&mut c).state == EncryptionState::On;
        let mut other = client(&socket);
        let switching = std::thread::spawn(move || match encrypted {
            true => other.call::<EncryptionStatus>(method::ENCRYPTION_DISABLE, json!({})).is_ok(),
            false => enable(&mut other).is_ok(),
        });
        tokio::time::sleep(takes * round as u32 / 16).await;
        drop((c, daemon)); // SIGKILL
        switching.join().unwrap();
        std::fs::remove_file(&socket).unwrap();
        (daemon, socket) = yankitd(&addr, dir.path()).await;
        c = client(&socket);
        eventually("it opens", async || status(&mut c).state != EncryptionState::Locked).await;
        assert_eq!(count(&mut c, SECRET), 60, "round {round}");
        let now = status(&mut c).state == EncryptionState::On;
        if now { on += 1 } else { off += 1 }
        switched += (now != before) as u32;
        before = now;
    }
    eprintln!("a switch takes {takes:?}; after the kill {on} times encrypted, {off} times not, {switched} times switched");
    assert!((1..24).contains(&switched), "kills before and after the switch");
}

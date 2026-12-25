//! qlipd on a private session bus.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub struct Killed(Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The bus and its address; `None` if dbus-daemon is not installed.
pub fn bus() -> Option<(Killed, String)> {
    let bus = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).stdout(Stdio::piped()).spawn();
    let Ok(mut bus) = bus.map(Killed) else {
        eprintln!("skipped: dbus-daemon is not installed");
        return None;
    };
    let mut addr = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut addr).unwrap();
    Some((bus, addr.trim().to_owned()))
}

/// Start qlipd with everything it writes under `dir`; returns its socket.
pub async fn qlipd(addr: &str, dir: &Path) -> (Killed, PathBuf) {
    let socket = dir.join("qlip.sock");
    let daemon = Killed(
        Command::new(env!("CARGO_BIN_EXE_qlipd"))
            .arg("--no-wayland")
            .arg("--config")
            .arg(dir.join("config.toml"))
            .arg("--data-dir")
            .arg(dir.join("data"))
            .arg("--socket")
            .arg(&socket)
            .env("DBUS_SESSION_BUS_ADDRESS", addr)
            .env("XDG_DATA_HOME", dir.join("home"))
            .env("XDG_DATA_DIRS", dir.join("none"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .spawn()
            .unwrap(),
    );
    eventually("qlipd starts", async || socket.exists()).await;
    (daemon, socket)
}

pub async fn eventually(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if ok().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out: {what}");
}

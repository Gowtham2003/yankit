//! Reload Lua scripts when their files change.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use tokio::io::unix::AsyncFd;

use crate::daemon::Daemon;

/// Editors write files in several steps: wait until they are done.
const SETTLE: Duration = Duration::from_millis(300);

/// The scripts in `dir`: name, size and modification time.
fn fingerprint(dir: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "lua"))
        .filter_map(|p| std::fs::metadata(&p).ok().map(|m| (p, m.len(), m.modified().ok())))
        .collect();
    out.sort();
    out
}

/// Reload the daemon's scripts whenever a `*.lua` file changes.
pub async fn scripts(daemon: Arc<Daemon>) {
    let Some(dir) = daemon.scripts_dir() else { return };
    let mut seen = fingerprint(&dir);
    loop {
        // Watches are set up anew each time, so a directory that was created
        // or replaced is followed. Changes made in between show up in the
        // fingerprint, which is taken after watching starts.
        let watch = match watch(&dir) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("not watching {}: {e}; use `yankit config reload`", dir.display());
                return;
            }
        };
        let now = fingerprint(&dir);
        if now != seen {
            seen = now;
            if daemon.settings().cfg.scripts.enabled {
                tracing::info!("scripts changed; reloading");
                daemon.load_scripts();
            }
        }
        if watch.readable().await.is_err() {
            return;
        }
        tokio::time::sleep(SETTLE).await;
    }
}

/// Watch `dir`, or the closest existing parent until it is created.
fn watch(dir: &Path) -> std::io::Result<AsyncFd<rustix::fd::OwnedFd>> {
    let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let created = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ONLYDIR;
    let changes =
        created | WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_FROM | WatchFlags::DELETE | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
    let mut result = inotify::add_watch(&fd, dir, changes);
    for parent in dir.ancestors().skip(1) {
        if result != Err(rustix::io::Errno::NOENT) {
            break;
        }
        result = inotify::add_watch(&fd, parent, created);
    }
    result?;
    // SAFETY: `fd` is a freshly opened descriptor that only the `AsyncFd` owns;
    // an `OwnedFd` keeps the same descriptor open until it is dropped.
    Ok(unsafe { AsyncFd::register(fd) }?)
}

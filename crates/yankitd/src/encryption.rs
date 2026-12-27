//! Switching encryption of the history on and off, and waiting for its key.
//!
//! While the key is missing yankit runs with a locked history: new copies stay
//! in memory, and are never written unencrypted.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use yankit_proto::{DaemonEvent, EncryptionState, EncryptionStatus, RecoveryKey, RpcError};
use yankit_store::{Active, Key, NewEntry, Retention, Store};

use crate::daemon::Daemon;
use crate::keyring::{self, Found};

/// Copies kept in memory while the history is locked.
const HELD_BYTES: usize = 64 << 20;

/// The history, or what waits for it.
pub(crate) enum Slot {
    Open(Box<Store>),
    Locked(Held),
}

#[derive(Default)]
pub(crate) struct Held {
    entries: std::collections::VecDeque<(NewEntry, i64)>,
    bytes: usize,
}

fn size(e: &NewEntry) -> usize {
    e.reps.iter().map(|(_, d)| d.len()).sum::<usize>() + e.search_text.len() + e.preview.len()
}

impl Held {
    pub fn push(&mut self, entry: NewEntry, now: i64) {
        self.bytes += size(&entry);
        self.entries.push_back((entry, now));
        while self.bytes > HELD_BYTES
            && let Some((old, _)) = self.entries.pop_front()
        {
            self.bytes -= size(&old);
            tracing::warn!("the history is locked and too much was copied: forgot the oldest copy");
        }
    }
}

#[derive(Default)]
pub(crate) struct Encryption {
    data_dir: Mutex<Option<PathBuf>>,
    /// Made by `prepare`, waiting for its owner to confirm having saved it.
    pending: Mutex<Option<Key>>,
    /// Why the history is locked.
    reason: Mutex<Option<String>>,
    /// One change at a time.
    changing: tokio::sync::Mutex<()>,
}

pub(crate) fn locked() -> RpcError {
    let m = "the history is locked; unlock your password store, or run `yankit encryption unlock`";
    RpcError::new(RpcError::LOCKED, m)
}

fn failed(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(RpcError::ENCRYPTION_FAILED, e.to_string())
}

/// Files and directories holding a history that anyone can read.
fn readable(data_dir: &Path, active: &Active) -> Vec<String> {
    let mut found = Vec::new();
    for e in std::fs::read_dir(data_dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = match name.as_str() {
            _ if active.dir.as_ref() == Some(&name) => false,
            "blobs" => active.dir.is_some() && std::fs::read_dir(e.path()).is_ok_and(|mut d| d.next().is_some()),
            "yankit.db" => active.dir.is_some(),
            _ if name.starts_with("yankit.db.v") => true,
            _ => name.starts_with("history-") && is_plain(&e.path().join("yankit.db")),
        };
        if old {
            found.push(e.path().to_string_lossy().into_owned());
        }
    }
    found.sort();
    found
}

fn is_plain(db: &Path) -> bool {
    use std::io::Read;
    let mut head = [0; 15];
    std::fs::File::open(db).is_ok_and(|mut f| f.read_exact(&mut head).is_ok()) && &head == b"SQLite format 3"
}

impl Daemon {
    /// Where the history is. Encryption cannot be changed before this.
    pub fn set_data_dir(&self, dir: PathBuf) {
        *self.encryption.data_dir.lock().unwrap() = Some(dir);
    }

    fn data_dir(&self) -> Result<PathBuf, RpcError> {
        self.encryption.data_dir.lock().unwrap().clone().ok_or_else(|| failed("there is no data directory"))
    }

    fn is_locked(&self) -> bool {
        matches!(*self.store.lock().unwrap_or_else(|p| p.into_inner()), Slot::Locked(_))
    }

    pub(crate) async fn encryption_status(&self) -> Result<EncryptionStatus, RpcError> {
        let dir = self.data_dir()?;
        let store = Arc::clone(&self.store);
        let reason = self.encryption.reason.lock().unwrap().clone();
        tokio::task::spawn_blocking(move || {
            let (state, held) = match &*store.lock().unwrap_or_else(|p| p.into_inner()) {
                Slot::Open(s) if s.encrypted() => (EncryptionState::On, 0),
                Slot::Open(_) => (EncryptionState::Off, 0),
                Slot::Locked(h) => (EncryptionState::Locked, h.entries.len() as u64),
            };
            let readable = match Active::load(&dir) {
                Ok(active) if state != EncryptionState::Off => readable(&dir, &active),
                _ => Vec::new(),
            };
            EncryptionStatus { state, reason: reason.filter(|_| state == EncryptionState::Locked), held, readable }
        })
        .await
        .map_err(failed)
    }

    /// Make a key to be saved by the user. Nothing changes yet.
    pub(crate) async fn encryption_prepare(&self) -> Result<RecoveryKey, RpcError> {
        if self.encryption_status().await?.state != EncryptionState::Off {
            return Err(failed("the history is already encrypted"));
        }
        let mut pending = self.encryption.pending.lock().unwrap();
        // The same one again: a window opened twice must not make the key
        // that was just written down useless.
        let key = match &*pending {
            Some(k) => k.clone(),
            None => Key::generate().map_err(failed)?,
        };
        let recovery_key = key.recovery().to_string();
        *pending = Some(key);
        Ok(RecoveryKey { recovery_key })
    }

    pub(crate) async fn encryption_enable(&self, recovery_key: &str) -> Result<EncryptionStatus, RpcError> {
        let _one = self.encryption.changing.lock().await;
        let key = Key::from_recovery(recovery_key).map_err(failed)?;
        if self.encryption.pending.lock().unwrap().as_ref().is_none_or(|p| p.as_bytes() != key.as_bytes()) {
            return Err(failed("this is not the recovery key that was just made"));
        }
        if self.encryption_status().await?.state != EncryptionState::Off {
            return Err(failed("the history is already encrypted"));
        }
        // First the key, then anything that needs it.
        keyring::save(&key).await.map_err(failed)?;
        self.convert(Some(key)).await?;
        *self.encryption.pending.lock().unwrap() = None;
        tracing::info!("the history is now encrypted");
        self.encryption_status().await
    }

    pub(crate) async fn encryption_disable(&self) -> Result<EncryptionStatus, RpcError> {
        let _one = self.encryption.changing.lock().await;
        match self.encryption_status().await?.state {
            EncryptionState::Off => return Err(failed("the history is not encrypted")),
            EncryptionState::Locked => return Err(locked()),
            EncryptionState::On => {}
        }
        self.convert(None).await?;
        tracing::info!("the history is no longer encrypted");
        self.encryption_status().await
    }

    /// Everything else waits for the store meanwhile, so nothing is written
    /// to the old history after it was copied.
    async fn convert(&self, key: Option<Key>) -> Result<(), RpcError> {
        let (dir, store) = (self.data_dir()?, Arc::clone(&self.store));
        tokio::task::spawn_blocking(move || {
            let mut slot = store.lock().unwrap_or_else(|p| p.into_inner());
            let Slot::Open(old) = &mut *slot else { return Err(locked()) };
            old.expire(Duration::ZERO); // the old history is not opened again
            let new = old.convert(&dir, key.as_ref());
            match new {
                Ok(new) => *slot = Slot::Open(Box::new(new)),
                Err(e) => {
                    // If the switch itself went through, the old history must
                    // not get any new copies.
                    let switched = Active::load(&dir).map_or(true, |a| a.encrypted() != old.encrypted());
                    if switched {
                        *slot = Slot::Locked(Held::default());
                    }
                    return Err(failed(format!("the history was not changed: {e}")));
                }
            }
            Ok(())
        })
        .await
        .map_err(failed)??;
        self.emit(DaemonEvent::EncryptionChanged);
        Ok(())
    }

    /// Open the locked history with the key from the password store, or with
    /// the recovery key, which is then put into the password store again.
    pub(crate) async fn encryption_unlock(&self, recovery_key: Option<&str>) -> Result<EncryptionStatus, RpcError> {
        let _one = self.encryption.changing.lock().await;
        if !self.is_locked() {
            return self.encryption_status().await;
        }
        match recovery_key {
            Some(text) => {
                let key = Key::from_recovery(text).map_err(failed)?;
                self.open_with(key.clone()).await?;
                if let Err(e) = keyring::save(&key).await {
                    tracing::warn!("the history is open, but its key could not be saved: {e}");
                }
            }
            None => {
                self.open_from_keyring(true).await.map_err(failed)?;
            }
        }
        self.encryption_status().await
    }

    async fn open_from_keyring(&self, ask: bool) -> Result<(), String> {
        let dir = self.data_dir().map_err(|e| e.message)?;
        let active = Active::load(&dir).map_err(|e| e.to_string())?;
        let result = match &active.key_check {
            // Encryption was switched off, and opening it failed then.
            None => self.open_store(None).await,
            Some(check) => match keyring::load(check, ask).await {
                Found::Key(key) => self.open_with(key).await,
                Found::Locked => Err(failed("the password store is locked")),
                Found::Missing => Err(failed("the key is not in the password store; use the recovery key")),
                Found::Unavailable(why) => Err(failed(why)),
            },
        };
        result.map_err(|e| {
            *self.encryption.reason.lock().unwrap() = Some(e.message.clone());
            e.message
        })
    }

    async fn open_with(&self, key: Key) -> Result<(), RpcError> {
        self.open_store(Some(key)).await
    }

    async fn open_store(&self, key: Option<Key>) -> Result<(), RpcError> {
        let (dir, store) = (self.data_dir()?, Arc::clone(&self.store));
        let retention: Retention = self.settings().cfg.retention();
        let now = self.tick();
        tokio::task::spawn_blocking(move || {
            let mut slot = store.lock().unwrap_or_else(|p| p.into_inner());
            let Slot::Locked(held) = &mut *slot else { return Ok(()) };
            let mut open = Store::open_active(&dir, key.as_ref()).map_err(failed)?;
            for (entry, at) in held.entries.drain(..) {
                if let Err(e) = open.insert(entry, at) {
                    tracing::error!("cannot store a copy made while the history was locked: {e}");
                }
            }
            if let Err(e) = open.enforce_retention(&retention, now) {
                tracing::error!("cannot apply the limits: {e}");
            }
            *slot = Slot::Open(Box::new(open));
            Ok::<_, RpcError>(())
        })
        .await
        .map_err(failed)??;
        *self.encryption.reason.lock().unwrap() = None;
        tracing::info!("the history is unlocked");
        self.emit(DaemonEvent::EncryptionChanged);
        Ok(())
    }

    /// Open a locked history once its key can be had. Never shows a dialog:
    /// at login that would be one more nobody asked for.
    pub async fn run_unlock(self: Arc<Self>) {
        let mut tries = 0;
        while self.is_locked() {
            {
                let _one = self.encryption.changing.lock().await;
                match self.open_from_keyring(false).await {
                    Err(why) if tries == 0 => tracing::warn!("the history is locked: {why}"),
                    _ => {}
                }
            }
            tries += 1;
            // Password stores often open within seconds of the login.
            tokio::time::sleep(Duration::from_secs(if tries < 30 { 2 } else { 15 })).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yankit_wayland::{Capture, Representation, Selection};
    use serde_json::json;

    fn entry(n: i64, bytes: usize) -> NewEntry {
        NewEntry {
            kind: yankit_proto::Kind::Image,
            preview: String::new(),
            search_text: String::new(),
            hash: [n as u8; 32],
            reps: vec![("image/png".into(), vec![0; bytes])],
            source_url: None,
            origin: yankit_proto::Origin::Clipboard,
            tags: Vec::new(),
        }
    }

    #[test]
    fn the_oldest_copies_go_first() {
        let mut held = Held::default();
        for n in 0..10 {
            held.push(entry(n, 10 << 20), n);
        }
        assert_eq!(held.entries.iter().map(|(_, at)| *at).collect::<Vec<_>>(), [4, 5, 6, 7, 8, 9]);
        assert_eq!(held.bytes, 60 << 20);
    }

    #[tokio::test]
    async fn copies_made_while_locked_are_stored_later() {
        let dir = tempfile::tempdir().unwrap();
        let d = Daemon::new(None, Default::default(), None);
        d.set_data_dir(dir.path().to_path_buf());
        for text in ["one", "two", "one"] {
            let mime = "text/plain;charset=utf-8".to_owned();
            let reps = vec![Representation { mime: mime.clone(), data: text.as_bytes().to_vec() }];
            d.ingest_capture(Capture { selection: Selection::Clipboard, offered: vec![mime], reps, skipped: vec![], read_time: Duration::ZERO }).await;
        }
        assert_eq!(d.handle("list", json!({})).await.unwrap_err().code, RpcError::LOCKED);
        assert_eq!(d.encryption_status().await.unwrap().held, 3);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is written");
        // A history that is not encrypted needs no password store.
        assert_eq!(d.encryption_unlock(None).await.unwrap().state, EncryptionState::Off);
        let list = d.handle("list", json!({})).await.unwrap();
        let texts: Vec<_> = list["items"].as_array().unwrap().iter().map(|e| e["preview"].as_str().unwrap()).collect();
        assert_eq!(texts, ["one", "two"]);
    }
}

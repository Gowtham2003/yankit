//! Locked entries (see `yankit_store::Vault`): the password, for how long its
//! key stays in memory, and using such entries.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use yankit_proto::{
    DaemonEvent, EntrySummary, LockParams, LockedContent, LocksOpenParams, LocksPasswordParams, LocksSetupResult, LocksStatus,
    RpcError, Target,
};
use yankit_store::{Cost, Key, Vault, is_hidden_id};
use yankit_wayland::{Representation, Selection};

use crate::daemon::{Daemon, not_found};
use crate::wayland::Command;

/// How long a copy of a locked entry stays on the clipboard.
const CLEAR_AFTER: Duration = Duration::from_secs(45);
/// Longest name of a locked entry, in characters.
const MAX_NAME: usize = 200;

struct Open {
    key: Key,
    /// By the clock on the wall: it goes on while the computer sleeps.
    until: Option<SystemTime>,
}

#[derive(Default)]
pub(crate) struct Locks {
    open: Mutex<Option<Open>>,
    wake: tokio::sync::Notify,
    /// One password at a time, so that guessing takes long.
    trying: tokio::sync::Mutex<()>,
}

type Reps = Vec<(String, Vec<u8>)>;

fn invalid(m: impl Into<String>) -> RpcError {
    RpcError::new(RpcError::INVALID_PARAMS, m)
}

pub(crate) fn error(e: yankit_store::Error) -> RpcError {
    let code = match e {
        yankit_store::Error::WrongPassword | yankit_store::Error::BadRecoveryKey => RpcError::WRONG_PASSWORD,
        _ => RpcError::INVALID_PARAMS,
    };
    RpcError::new(code, e.to_string())
}

/// The work with a password takes a moment.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> yankit_store::Result<T> + Send + 'static) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| RpcError::new(RpcError::INTERNAL, e.to_string()))?.map_err(error)
}

fn text_of(reps: &Reps) -> Option<String> {
    let find = |f: fn(&str) -> bool| reps.iter().find(|r| f(&r.0)).map(|r| String::from_utf8_lossy(&r.1).into_owned());
    find(|m| m.starts_with("text/plain") || matches!(m, "UTF8_STRING" | "STRING" | "TEXT"))
        .or_else(|| find(|m| m == "text/html").map(|h| crate::html::to_text(&h)))
        .or_else(|| find(|m| m == "text/uri-list"))
}

impl Daemon {
    pub(crate) async fn locks_status(&self) -> Result<LocksStatus, RpcError> {
        let (password, entries) = self.db(|s| Ok((s.vault()?.is_some(), s.locked_count()?))).await?;
        Ok(LocksStatus { password, open: self.locks_open(), entries })
    }

    pub(crate) fn locks_open(&self) -> bool {
        self.close_if_over();
        self.locks.open.lock().unwrap().is_some()
    }

    /// The key, if it is there. Using it starts its time again.
    pub(crate) fn vault_key(&self) -> Result<Key, RpcError> {
        self.close_if_over();
        let mut open = self.locks.open.lock().unwrap();
        let open = open.as_mut().ok_or_else(|| RpcError::new(RpcError::LOCKS_CLOSED, "this entry is locked; it needs your password"))?;
        open.until = self.relock_at();
        Ok(open.key.clone())
    }

    /// The key, if it is there, without giving it more time.
    pub(crate) fn peek_key(&self) -> Result<Key, RpcError> {
        self.close_if_over();
        let open = self.locks.open.lock().unwrap();
        let open = open.as_ref().ok_or_else(|| RpcError::new(RpcError::LOCKS_CLOSED, "hidden groups need your password"))?;
        Ok(open.key.clone())
    }

    fn relock_at(&self) -> Option<SystemTime> {
        let after = self.settings().cfg.privacy.relock_after;
        (after > 0).then(|| SystemTime::now() + Duration::from_millis(after as u64))
    }

    fn keep_key(&self, key: Key) {
        *self.locks.open.lock().unwrap() = Some(Open { key, until: self.relock_at() });
        self.locks.wake.notify_one();
        self.emit(DaemonEvent::LocksChanged { open: true });
    }

    pub(crate) fn close_locks(&self) {
        if self.locks.open.lock().unwrap().take().is_some() {
            self.emit(DaemonEvent::LocksChanged { open: false });
        }
    }

    /// Returns when to look again.
    fn close_if_over(&self) -> Option<Duration> {
        let until = self.locks.open.lock().unwrap().as_ref()?.until?;
        match until.duration_since(SystemTime::now()) {
            Ok(left) if !left.is_zero() => Some(left),
            _ => {
                self.close_locks();
                None
            }
        }
    }

    /// Forget the key after its time.
    pub async fn run_locks(self: Arc<Self>) {
        loop {
            // At times also without a reason: sleeping does not count the time
            // the computer slept, and a new setting may limit an open key.
            let left = self.close_if_over().unwrap_or(Duration::MAX).min(Duration::from_secs(20));
            let _ = tokio::time::timeout(left + Duration::from_millis(5), self.locks.wake.notified()).await;
            self.limit_open_key();
        }
    }

    /// The time may have been set shorter since the key was opened.
    fn limit_open_key(&self) {
        let new = self.relock_at();
        if let Some(open) = &mut *self.locks.open.lock().unwrap()
            && new.is_some_and(|n| open.until.is_none_or(|u| u > n))
        {
            open.until = new;
        }
    }

    /// Forget the key when the screen is locked or the computer goes to sleep.
    pub async fn run_screen_lock(self: Arc<Self>) {
        let session = watch(zbus::Connection::session().await, "ActiveChanged", |m| {
            m.header().interface().is_some_and(|i| i.ends_with(".ScreenSaver")) && m.body().deserialize::<bool>().unwrap_or(false)
        }, &self);
        let (a, b) = match zbus::Connection::system().await {
            Ok(c) => (Ok(c.clone()), Ok(c)),
            Err(e) => (Err(e.clone()), Err(e)),
        };
        let lock = watch(a, "Lock", |m| m.header().interface().is_some_and(|i| i == "org.freedesktop.login1.Session"), &self);
        let sleep = watch(b, "PrepareForSleep", |m| m.body().deserialize::<bool>().unwrap_or(false), &self);
        tokio::join!(session, lock, sleep);
    }

    /// Choose the first password. Without locked entries, also a new one.
    pub(crate) async fn locks_setup(&self, password: String, recovery: bool) -> Result<LocksSetupResult, RpcError> {
        let _one = self.locks.trying.lock().await;
        if self.db(|s| Ok(s.vault()?.is_some() && s.locked_count()? > 0)).await? {
            return Err(invalid("there is a password already; change it instead"));
        }
        let (vault, key) = blocking(move || Vault::create(&password, Cost::default())).await?;
        self.db(move |s| s.set_vault(&vault)).await?;
        let recovery_key = recovery.then(|| key.recovery().to_string());
        self.keep_key(key);
        Ok(LocksSetupResult { recovery_key })
    }

    /// The vault's key, from the password or the recovery key.
    async fn try_open(&self, p: LocksOpenParams) -> Result<Key, RpcError> {
        let vault = self.db(|s| s.vault()).await?.ok_or_else(no_password)?;
        blocking(move || match (p.password, p.recovery_key) {
            (Some(p), None) => vault.open(&p),
            (None, Some(k)) => vault.recover(&k),
            _ => Err(yankit_store::Error::Vault("give either the password or the recovery key".into())),
        })
        .await
    }

    pub(crate) async fn open_locks(&self, p: LocksOpenParams) -> Result<LocksStatus, RpcError> {
        let _one = self.locks.trying.lock().await;
        let key = self.try_open(p).await?;
        self.keep_key(key);
        self.locks_status().await
    }

    pub(crate) async fn change_password(&self, p: LocksPasswordParams) -> Result<LocksStatus, RpcError> {
        let _one = self.locks.trying.lock().await;
        let key = self.try_open(LocksOpenParams { password: p.password, recovery_key: p.recovery_key }).await?;
        let (vault, key) = blocking(move || Ok((Vault::with_key(&key, &p.new, Cost::default())?, key))).await?;
        self.db(move |s| s.set_vault(&vault)).await?;
        self.keep_key(key);
        self.locks_status().await
    }

    pub(crate) async fn lock_entry(&self, p: LockParams) -> Result<EntrySummary, RpcError> {
        let name = p.name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = if name.is_empty() { "Locked entry".to_owned() } else { name.chars().take(MAX_NAME).collect() };
        if self.db(|s| s.vault()).await?.is_none() {
            return Err(no_password());
        }
        let (id, key) = (p.id, self.vault_key()?);
        let done = self.db(move |s| s.lock_entry(id, &name, &key)).await;
        // Also after an error: it may be locked, and only cleaning up failed.
        if let Some(e) = self.db(move |s| s.summary(id)).await?.filter(|e| e.locked) {
            if let Some(files) = self.files() {
                files.remove(&[id]);
            }
            self.emit(DaemonEvent::EntryUpdated { entry: e });
        }
        done?.ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, format!("no entry with id {id}")))
    }

    pub(crate) async fn unlock_entry(&self, id: i64) -> Result<EntrySummary, RpcError> {
        self.require_locked(id).await?;
        let key = self.vault_key()?;
        let e = self.db(move |s| s.unlock_entry(id, &key)).await?.ok_or_else(|| invalid("this entry is not locked"))?;
        self.emit(DaemonEvent::EntryUpdated { entry: e.clone() });
        Ok(e)
    }

    async fn require_locked(&self, id: i64) -> Result<(), RpcError> {
        let e = self.db(move |s| s.summary(id)).await?.ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, format!("no entry with id {id}")))?;
        if e.locked { Ok(()) } else { Err(invalid("this entry is not locked")) }
    }

    /// Of a locked or hidden entry. A hidden one is not mentioned to anyone
    /// who did not give the password.
    async fn locked_reps(&self, id: i64) -> Result<Reps, RpcError> {
        if is_hidden_id(id) {
            let key = self.vault_key().map_err(|_| not_found(id))?;
            return self.db(move |s| s.open_hidden(id, &key)).await?.ok_or_else(|| not_found(id));
        }
        self.require_locked(id).await?;
        let key = self.vault_key()?;
        self.db(move |s| s.open_locked(id, &key)).await?.ok_or_else(|| invalid("this entry is not locked"))
    }

    pub(crate) async fn read_locked(&self, id: i64) -> Result<LockedContent, RpcError> {
        let reps = self.locked_reps(id).await?;
        Ok(LockedContent { text: text_of(&reps), mimes: reps.into_iter().map(|r| r.0).collect() })
    }

    /// Copy a locked or hidden entry, marked as a secret and only for a while.
    pub(crate) async fn activate_locked(&self, id: i64, target: Target, plain: bool) -> Result<EntrySummary, RpcError> {
        let wl = self.wayland()?;
        let mut reps = self.locked_reps(id).await?;
        if plain {
            let text = text_of(&reps).ok_or_else(|| invalid("this entry has no text"))?;
            reps = vec![("text/plain;charset=utf-8".into(), text.into_bytes())];
        }
        let mut reps = crate::daemon::to_reps(reps);
        reps.retain(|r| r.mime != yankit_wayland::SECRET_HINT_MIME);
        reps.push(Representation { mime: yankit_wayland::SECRET_HINT_MIME.into(), data: b"secret".to_vec() });
        let now = self.tick();
        let summary = if is_hidden_id(id) {
            let key = self.vault_key().map_err(|_| not_found(id))?;
            self.db(move |s| s.touch_hidden(id, now, &key)).await?
        } else {
            self.db(move |s| s.touch(id, now)).await?
        };
        let summary = summary.ok_or_else(|| invalid("this entry was deleted"))?;
        let primary = target != Target::Clipboard && wl.supports_primary;
        if primary {
            wl.send(Command::Set(Selection::Primary, reps.clone()));
        }
        if target != Target::Primary {
            wl.send(Command::Set(Selection::Clipboard, reps));
            self.clipboard_not_stored();
            self.clear_later(Some(CLEAR_AFTER));
        }
        if primary {
            let wl = wl.clone();
            tokio::spawn(async move {
                tokio::time::sleep(CLEAR_AFTER).await;
                let empty = |mime: &str, data: &[u8]| Representation { mime: mime.into(), data: data.into() };
                let reps = vec![empty("text/plain;charset=utf-8", b""), empty(yankit_wayland::SECRET_HINT_MIME, b"secret")];
                wl.send(Command::Set(Selection::Primary, reps));
            });
        }
        self.emit(if summary.hidden { DaemonEvent::GroupsChanged } else { DaemonEvent::EntryUpdated { entry: summary.clone() } });
        Ok(summary)
    }

    /// Whether pasting this locked entry would paste several lines.
    pub(crate) async fn locked_lines(&self, id: i64) -> Result<bool, RpcError> {
        Ok(text_of(&self.locked_reps(id).await?).is_some_and(|t| t.trim_end().contains('\n')))
    }
}

fn no_password() -> RpcError {
    RpcError::new(RpcError::NO_PASSWORD, "there is no password for locked entries yet; choose one with `yankit locks password`")
}

/// Forget the key whenever `locks` says so of a signal.
async fn watch(conn: zbus::Result<zbus::Connection>, member: &str, locks: impl Fn(&zbus::Message) -> bool, daemon: &Daemon) {
    use zbus::export::futures_core::Stream;
    let Ok(conn) = conn else { return }; // no such bus: only the time counts
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).member(member.to_owned()).map(|r| r.build());
    let Ok(rule) = rule else { return };
    let Ok(mut signals) = zbus::MessageStream::for_match_rule(rule, &conn, None).await else { return };
    while let Some(m) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut signals).poll_next(cx)).await {
        if m.is_ok_and(|m| locks(&m)) {
            daemon.close_locks();
        }
    }
}

//! Daemon core: ingest captures into the store, answer RPC methods, and
//! broadcast changes to subscribers.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use qlip_proto::{
    ActivateParams, ClearParams, UiResult, CountResult, DaemonEvent, IdParams, IdsParams, ListParams, PausedResult, ReadParams,
    ReadResult, RpcError, Stats, Target, method,
};
use qlip_store::{InsertOutcome, RepData, Store};
use qlip_wayland::{Capture, Event, IgnoreReason, Representation, Selection};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use crate::config::Config;
use crate::ingest::{self, KLIPPER_REOFFER_MIME};
use crate::wayland::{Command, WaylandHandle, WlMessage};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default)]
struct Runtime {
    paused: bool,
    /// Entry currently on the clipboard as far as qlip knows (for prevent-empty).
    clipboard_entry: Option<i64>,
    /// The last stored mouse selection, for merging adjusted selections.
    last_selection: Option<LastSelection>,
}

struct LastSelection {
    id: i64,
    text: String,
    at: std::time::Instant,
}

/// Whether two selections look like one selection being adjusted.
fn same_selection(old: &str, new: &str) -> bool {
    !old.is_empty() && !new.is_empty() && (new.contains(old) || old.contains(new))
}

pub struct Daemon {
    /// Connected popup UIs (subscribers with `ui: true`).
    pub ui_clients: std::sync::atomic::AtomicUsize,
    /// Last timestamp handed out; keeps recency strictly increasing.
    clock: std::sync::atomic::AtomicI64,
    store: Arc<Mutex<Store>>,
    cfg: Config,
    wl: Option<WaylandHandle>,
    events: broadcast::Sender<DaemonEvent>,
    rt: Mutex<Runtime>,
}

type RpcResult = Result<Value, RpcError>;

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(RpcError::INTERNAL, e.to_string())
}

fn params<T: DeserializeOwned>(v: Value) -> Result<T, RpcError> {
    // Absent params behave like `{}` so defaults apply.
    let v = if v.is_null() { Value::Object(Default::default()) } else { v };
    serde_json::from_value(v).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn json(v: impl Serialize) -> RpcResult {
    serde_json::to_value(v).map_err(internal)
}

fn not_found(id: i64) -> RpcError {
    RpcError::new(RpcError::NOT_FOUND, format!("no entry with id {id}"))
}

impl Daemon {
    pub fn new(store: Store, cfg: Config, wl: Option<WaylandHandle>) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        Arc::new(Self {
            clock: std::sync::atomic::AtomicI64::new(0),
            ui_clients: std::sync::atomic::AtomicUsize::new(0),
            store: Arc::new(Mutex::new(store)),
            cfg,
            wl,
            events,
            rt: Mutex::new(Runtime::default()),
        })
    }

    /// Current time in ms, strictly greater than any earlier result, so two
    /// uses within one millisecond still order correctly.
    fn tick(&self) -> i64 {
        use std::sync::atomic::Ordering;
        let now = now_ms();
        let prev = self
            .clock
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| Some(now.max(last + 1)))
            .expect("closure always returns Some");
        now.max(prev + 1)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DaemonEvent> {
        self.events.subscribe()
    }

    fn emit(&self, e: DaemonEvent) {
        let _ = self.events.send(e); // no subscribers is fine
    }

    /// Run a store operation on the blocking pool.
    async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> qlip_store::Result<T> + Send + 'static,
    ) -> Result<T, RpcError> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || {
            let mut s = store.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut s)
        })
        .await
        .map_err(internal)?
        .map_err(internal)
    }

    // ------------------------------------------------------------ ingest

    /// Consume Wayland events until the Wayland thread stops. Primary-selection
    /// captures are held until they settle, so drag-selections store once.
    pub async fn run_ingest(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<WlMessage>) -> String {
        let settle = Duration::from_millis(self.cfg.history.primary_settle_ms);
        let mut pending_primary: Option<(Capture, Instant)> = None;
        loop {
            let deadline = pending_primary.as_ref().map(|(_, d)| *d);
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(WlMessage::Event(Event::Captured(c))) if c.selection == Selection::Primary => {
                        pending_primary = Some((c, Instant::now() + settle));
                    }
                    Some(WlMessage::Event(e)) => self.handle_event(e).await,
                    Some(WlMessage::Fatal(e)) => return e,
                    None => return "Wayland thread exited".into(),
                },
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    if let Some((c, _)) = pending_primary.take() {
                        self.ingest_capture(c).await;
                    }
                }
            }
        }
    }

    async fn handle_event(&self, e: Event) {
        match e {
            Event::Captured(c) => self.ingest_capture(c).await,
            Event::Cleared(Selection::Clipboard) if self.cfg.history.prevent_empty => self.refill_clipboard().await,
            Event::Cleared(sel) => tracing::debug!(?sel, "selection cleared"),
            Event::Ignored { selection, reason, offered } => match reason {
                IgnoreReason::OwnSource => {}
                IgnoreReason::Secret => tracing::info!(?selection, "skipped a secret (password manager hint)"),
                r => tracing::debug!(?selection, ?r, ?offered, "capture ignored"),
            },
        }
    }

    /// Store one capture (public so tests can feed synthetic captures).
    pub async fn ingest_capture(&self, c: Capture) {
        if self.rt.lock().unwrap().paused {
            return;
        }
        if c.selection == Selection::Primary && self.cfg.history.ignore_primary {
            return;
        }
        let entry = match ingest::prepare(&c, &self.cfg.history) {
            Ok(e) => e,
            Err(skip) => {
                tracing::debug!(?skip, selection = ?c.selection, "capture not stored");
                return;
            }
        };
        let is_reoffer = c.offered.iter().any(|m| m == KLIPPER_REOFFER_MIME);
        let selection = c.selection;

        // A mouse selection that extends or trims the previous one (made moments
        // ago and not used since) replaces it instead of adding a fragment.
        let textual = !matches!(entry.kind, qlip_proto::Kind::Image | qlip_proto::Kind::Files);
        let selection_text = (selection == Selection::Primary && textual).then(|| entry.search_text.to_lowercase());
        let merge_window = std::time::Duration::from_secs(self.cfg.history.primary_merge_secs);
        let merge_with = match (&selection_text, &self.rt.lock().unwrap().last_selection) {
            (Some(new), Some(last)) if last.at.elapsed() < merge_window && same_selection(&last.text, new) => {
                Some(last.id)
            }
            _ => None,
        };

        let retention = self.cfg.retention();
        let now = self.tick();
        let result = self
            .db(move |s| {
                // Klipper re-offering something we already have is not a new copy.
                if is_reoffer
                    && let Some(id) = s.find_by_hash(&entry.hash)? {
                        return Ok((None, Some(id), Vec::new()));
                    }
                let outcome = s.insert(entry, now)?;
                let id = outcome.summary().id;
                let mut removed = Vec::new();
                if let Some(old) = merge_with.filter(|&old| old != id)
                    && let Some(o) = s.summary(old)?
                    && o.origin == qlip_proto::Origin::Primary
                    && o.use_count == 0
                    && !o.pinned
                {
                    removed.extend(s.delete(&[old])?);
                }
                removed.extend(s.enforce_retention(&retention, now)?);
                Ok((Some(outcome), Some(id), removed))
            })
            .await;
        match result {
            Ok((outcome, id, removed)) => {
                {
                    let mut rt = self.rt.lock().unwrap();
                    if selection == Selection::Clipboard {
                        rt.clipboard_entry = id;
                    }
                    if let (Some(text), Some(id)) = (selection_text, id) {
                        rt.last_selection = Some(LastSelection { id, text, at: std::time::Instant::now() });
                    }
                }
                match outcome {
                    Some(InsertOutcome::Inserted(s)) => {
                        tracing::debug!(id = s.id, kind = ?s.kind, "stored");
                        self.emit(DaemonEvent::EntryAdded { entry: s });
                    }
                    Some(InsertOutcome::Bumped(s)) => self.emit(DaemonEvent::EntryUpdated { entry: s }),
                    None => {}
                }
                if !removed.is_empty() {
                    self.emit(DaemonEvent::EntriesRemoved { ids: removed });
                }
            }
            Err(e) => tracing::error!("cannot store capture: {e}"),
        }
    }

    /// Prevent an empty clipboard: re-offer the last known clipboard entry.
    async fn refill_clipboard(&self) {
        let Some(wl) = &self.wl else { return };
        let known = self.rt.lock().unwrap().clipboard_entry;
        let reps = self
            .db(move |s| {
                let id = match known {
                    Some(id) if s.summary(id)?.is_some() => Some(id),
                    _ => s.newest()?,
                };
                match id {
                    Some(id) => Ok(Some((id, s.load_all(id)?))),
                    None => Ok(None),
                }
            })
            .await;
        if let Ok(Some((id, reps))) = reps {
            tracing::debug!(id, "clipboard emptied; re-offering");
            self.rt.lock().unwrap().clipboard_entry = Some(id);
            wl.send(Command::Refill(Selection::Clipboard, to_reps(reps)));
        }
    }

    // ------------------------------------------------------------ RPC

    pub async fn handle(&self, method: &str, p: Value) -> RpcResult {
        match method {
            method::LIST => {
                let p: ListParams = params(p)?;
                json(self.db(move |s| s.list(&p)).await?)
            }
            method::GET => {
                let IdParams { id } = params(p)?;
                json(self.db(move |s| s.get(id)).await?.ok_or_else(|| not_found(id))?)
            }
            method::READ => {
                let ReadParams { id, mime } = params(p)?;
                let m = mime.clone();
                let rep = self.db(move |s| s.rep(id, &m)).await?;
                let result = match rep {
                    None => return Err(RpcError::new(RpcError::NOT_FOUND, format!("entry {id} has no {mime}"))),
                    Some(RepData::File(path)) => ReadResult {
                        mime,
                        path: Some(path.to_string_lossy().into_owned()),
                        base64: None,
                    },
                    Some(RepData::Inline(data)) => ReadResult {
                        mime,
                        path: None,
                        base64: Some(base64::engine::general_purpose::STANDARD.encode(data)),
                    },
                };
                json(result)
            }
            method::ACTIVATE => {
                let ActivateParams { id, target } = params(p)?;
                self.activate(id, target).await
            }
            method::PIN | method::UNPIN => {
                let IdParams { id } = params(p)?;
                let pinned = method == method::PIN;
                let s = self.db(move |s| s.set_pinned(id, pinned)).await?.ok_or_else(|| not_found(id))?;
                self.emit(DaemonEvent::EntryUpdated { entry: s.clone() });
                json(s)
            }
            method::DELETE => {
                let IdsParams { ids } = params(p)?;
                let removed = self.db(move |s| s.delete(&ids)).await?;
                self.removed(removed)
            }
            method::CLEAR => {
                let ClearParams { keep_pinned } = params(p)?;
                let removed = self.db(move |s| s.clear(keep_pinned)).await?;
                self.removed(removed)
            }
            method::STATS => {
                let st = self.db(|s| s.stats()).await?;
                json(Stats {
                    entries: st.entries,
                    pinned: st.pinned,
                    total_bytes: st.total_bytes,
                    db_bytes: st.db_bytes,
                    blob_bytes: st.blob_bytes,
                    protocol: self.wl.as_ref().map_or("none".into(), |w| w.protocol.clone()),
                    paused: self.rt.lock().unwrap().paused,
                    version: env!("CARGO_PKG_VERSION").into(),
                })
            }
            method::PAUSE | method::RESUME => {
                let paused = method == method::PAUSE;
                let changed = {
                    let mut rt = self.rt.lock().unwrap();
                    std::mem::replace(&mut rt.paused, paused) != paused
                };
                if changed {
                    tracing::info!(paused, "capture {}", if paused { "paused" } else { "resumed" });
                    self.emit(DaemonEvent::PausedChanged { paused });
                }
                json(PausedResult { paused })
            }
            method::UI_TOGGLE | method::UI_SHOW => {
                let delivered = self.ui_clients.load(std::sync::atomic::Ordering::SeqCst) as u64;
                if delivered > 0 {
                    self.emit(if method == method::UI_SHOW { DaemonEvent::UiShow } else { DaemonEvent::UiToggle });
                }
                json(UiResult { delivered })
            }
            other => Err(RpcError::new(RpcError::METHOD_NOT_FOUND, format!("unknown method {other:?}"))),
        }
    }

    fn removed(&self, ids: Vec<i64>) -> RpcResult {
        let count = ids.len() as u64;
        {
            let mut rt = self.rt.lock().unwrap();
            if rt.clipboard_entry.is_some_and(|c| ids.contains(&c)) {
                rt.clipboard_entry = None;
            }
        }
        if !ids.is_empty() {
            self.emit(DaemonEvent::EntriesRemoved { ids });
        }
        json(CountResult { count })
    }

    async fn activate(&self, id: i64, target: Target) -> RpcResult {
        let wl = self
            .wl
            .as_ref()
            .ok_or_else(|| RpcError::new(RpcError::NO_CLIPBOARD, "qlipd is running without Wayland"))?;
        if target != Target::Clipboard && !wl.supports_primary {
            return Err(RpcError::new(
                RpcError::NO_CLIPBOARD,
                "this compositor cannot set the primary selection",
            ));
        }
        let now = self.tick();
        let (summary, reps) = self
            .db(move |s| {
                let reps = s.load_all(id)?;
                Ok((s.touch(id, now)?, reps))
            })
            .await?;
        let summary = summary.ok_or_else(|| not_found(id))?;
        let reps = to_reps(reps);
        if matches!(target, Target::Clipboard | Target::Both) {
            wl.send(Command::Set(Selection::Clipboard, reps.clone()));
            self.rt.lock().unwrap().clipboard_entry = Some(id);
        }
        if matches!(target, Target::Primary | Target::Both) {
            wl.send(Command::Set(Selection::Primary, reps));
        }
        self.emit(DaemonEvent::EntryUpdated { entry: summary.clone() });
        json(summary)
    }
}

fn to_reps(reps: Vec<(String, Vec<u8>)>) -> Vec<Representation> {
    reps.into_iter().map(|(mime, data)| Representation { mime, data }).collect()
}

//! Daemon core: ingest captures into the store, answer RPC methods, and
//! broadcast changes to subscribers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use yankit_lua::{Engine as ScriptEngine, Request, Verdict};
use yankit_proto::{ExportParams, ExportResult, FillParams, ImportFileParams, PressParams, PressResult, CompareParams, CompareResult, LocksSetupParams, FileFormat, FileParams, FileResult, SkipNextParams, ShortcutGetParams, ShortcutResult, ShortcutSetParams, UndoResult};
use crate::{compare, convert};
use crate::shortcut::EntryKeys;
use yankit_proto::{
    AddParams, AddRep, AddResult, NoteParams, PasteResult, PasteStatus,
    ActionsResult, ActivateParams, ClearParams, ConfigResult, ConfigSetParams, CountResult, DaemonEvent, EditParams, Entry, EntrySummary, IdParams, IdsParams,
    ImportParams, ImportResult, Kind, ListParams, PauseParams, PausedResult, ReadParams, ReadResult, RpcError, RunActionParams,
    RunActionResult, ScriptsResult, Stats, Target, UiResult, method, JoinParams, JoinResult, MovePinParams, PasteParams, PinOrder, RecoveryKey, SequenceParams, SequenceStatus, TagParams, TagsResult, UnlockParams,
};
use yankit_store::{InsertOutcome, RepData, Store, is_hidden_id};
use yankit_wayland::{Capture, Event, IgnoreReason, Representation, Selection};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use crate::rules::Rules;
use crate::{template, transfer};
use crate::actions::{self, Action, Outcome};
use crate::config::{Config, Sync};
use crate::encryption::{Encryption, Held, Slot, locked};
use crate::import;
use crate::pause::{self, Pause};
use crate::ingest::{self, KLIPPER_REOFFER_MIME};
use crate::wayland::{Command, WaylandHandle, WlMessage};

async fn keyboard() -> Result<yankit_wayland::Keyboard, String> {
    let k = tokio::task::spawn_blocking(yankit_wayland::Keyboard::connect).await.map_err(|e| e.to_string())?;
    k.map_err(|e| e.to_string())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default)]
struct Runtime {
    paused: Option<Pause>,
    /// Entry currently on the clipboard as far as yankit knows (for prevent-empty).
    clipboard_entry: Option<i64>,
    /// What the clipboard has now.
    clip: Clip,
    skip_next: Option<SkipNext>,
    /// The text of the copy that was not saved, while it is on the clipboard.
    skipped: Option<Vec<u8>>,
    /// The last stored mouse selection, for merging adjusted selections.
    last_selection: Option<LastSelection>,
    /// What sync last copied, and when: the same content coming back soon
    /// after is another tool echoing it, not a new copy (loop guard).
    last_synced: Option<([u8; 32], std::time::Instant)>,
    /// Entries being pasted one after another.
    sequence: Option<Sequence>,
}

/// What the clipboard has. `clipboard_entry` stays at the last stored entry
/// when something that is not stored is copied, such as a password.
#[derive(Default, Clone, Copy)]
enum Clip {
    #[default]
    Empty,
    NotStored,
    Entry(i64),
}

/// The next copy is not saved.
struct SkipNext {
    until: Instant,
    clear_after: Option<Duration>,
}

struct Sequence {
    /// After the one on the clipboard.
    rest: VecDeque<i64>,
    total: usize,
    /// Last read by a tool that looks at every copy.
    watched: Option<Instant>,
    /// The clipboard was pasted: when to go on.
    next_at: Option<Instant>,
}

/// `skip_next` is about a copy within this time.
const SKIP_WITHIN: Duration = Duration::from_secs(60);
/// How long a deletion can be undone.
const UNDO_TIME: Duration = Duration::from_secs(60);
/// How long the key of an entry may be held; after that it is only copied.
const KEYS_HELD: Duration = Duration::from_secs(5);

/// Klipper and other tools read every new clipboard at once. Reads this soon
/// after an entry was set are not taken for a paste. Not longer than needed:
/// Qt programs keep what they read, so a paste missed here is not seen again
/// when it is repeated.
const SEQUENCE_GRACE: Duration = Duration::from_millis(200);
/// Reads that follow such a read this closely belong to it.
const SEQUENCE_BURST: Duration = Duration::from_millis(80);
/// Programs may read several formats for one paste: wait until they are done.
const SEQUENCE_QUIET: Duration = Duration::from_millis(150);

/// How long synced content is remembered by the loop guard.
const SYNC_ECHO_WINDOW: Duration = Duration::from_secs(2);

struct LastSelection {
    id: i64,
    text: String,
    at: std::time::Instant,
}

/// Whether two selections look like one selection being adjusted.
fn same_selection(old: &str, new: &str) -> bool {
    !old.is_empty() && !new.is_empty() && (new.contains(old) || old.contains(new))
}

/// Settings in effect; replaced as a whole on reload.
pub struct Settings {
    pub cfg: Config,
    pub actions: Vec<Action>,
    pub ignore: Rules,
}

pub struct Daemon {
    /// Something was deleted that can be undone.
    trash_wake: tokio::sync::Notify,
    /// Deleted entries are gone for good, and with them their keys.
    keys_wake: tokio::sync::Notify,
    /// For the files made of entries.
    files_dir: Mutex<Option<std::path::PathBuf>>,
    /// Counts the changes of the clipboard.
    clip_turn: Arc<std::sync::atomic::AtomicU64>,
    keys_lock: tokio::sync::Mutex<()>,
    press_lock: tokio::sync::Mutex<()>,
    pub(crate) locks: crate::locks::Locks,
    /// Look again whether images can be read.
    pub(crate) ocr_wake: tokio::sync::Notify,
    /// Connected popup UIs (subscribers with `ui: true`).
    pub ui_clients: std::sync::atomic::AtomicUsize,
    /// Last timestamp handed out; keeps recency strictly increasing.
    clock: std::sync::atomic::AtomicI64,
    pub(crate) store: Arc<Mutex<Slot>>,
    pub(crate) encryption: Encryption,
    settings: std::sync::RwLock<Arc<Settings>>,
    config_path: Mutex<Option<std::path::PathBuf>>,
    /// Lua scripts; `None` if they are off or there is no config directory.
    scripts: std::sync::RwLock<Option<Arc<ScriptEngine>>>,
    /// Where `yankit.store` keeps its files.
    script_data: Mutex<Option<std::path::PathBuf>>,
    script_requests: mpsc::UnboundedSender<Request>,
    script_requests_rx: Mutex<Option<mpsc::UnboundedReceiver<Request>>>,
    wl: Option<WaylandHandle>,
    events: broadcast::Sender<DaemonEvent>,
    rt: Arc<Mutex<Runtime>>,
    /// Where the paused state is saved.
    pause_file: Mutex<Option<std::path::PathBuf>>,
    pause_changed: tokio::sync::Notify,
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

pub(crate) fn not_found(id: i64) -> RpcError {
    RpcError::new(RpcError::NOT_FOUND, format!("no entry with id {id}"))
}

/// Run a store operation on this thread, which may wait for others.
pub(crate) fn with_store<T>(
    store: &Mutex<Slot>,
    f: impl FnOnce(&mut Store) -> yankit_store::Result<T>,
) -> Result<T, RpcError> {
    match &mut *store.lock().unwrap_or_else(|p| p.into_inner()) {
        Slot::Open(s) => f(s).map_err(|e| match e {
            yankit_store::Error::Pattern(m) => RpcError::new(RpcError::BAD_PATTERN, m),
            e @ (yankit_store::Error::Vault(_) | yankit_store::Error::WrongPassword) => crate::locks::error(e),
            e => internal(e),
        }),
        Slot::Locked(_) => Err(locked()),
    }
}

/// The data of one format given to `add`, checked against the size limits.
fn read_rep(r: AddRep, limits: &crate::config::History) -> Result<(String, Vec<u8>), String> {
    let mime = r.mime.trim();
    if !mime.contains('/') || mime.len() > 200 || mime.contains(char::is_control) {
        return Err(format!("{mime:?} is not a MIME type"));
    }
    let mime = if mime == "text/plain" { "text/plain;charset=utf-8" } else { mime }.to_owned();
    let limit = if mime.starts_with("image/") { limits.max_image_size } else { limits.max_text_size };
    let too_large = || format!("{mime} is larger than {} bytes, the limit in the settings", limit);
    let data = match (r.text, r.base64, r.path) {
        (Some(t), None, None) => t.into_bytes(),
        (None, Some(b), None) => {
            base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| format!("{mime}: bad base64: {e}"))?
        }
        (None, None, Some(path)) => {
            use std::io::Read;
            let err = |e: std::io::Error| format!("{path}: {e}");
            if !path.starts_with('/') {
                return Err(format!("{path}: not an absolute path"));
            }
            // Checked before opening, as opening a pipe would block.
            if !std::fs::metadata(&path).map_err(err)?.is_file() {
                return Err(format!("{path}: not a regular file"));
            }
            let mut data = Vec::new();
            std::fs::File::open(&path).map_err(err)?.take(limit.saturating_add(1)).read_to_end(&mut data).map_err(err)?;
            data
        }
        _ => return Err(format!("{mime}: give one of text, base64 and path")),
    };
    if data.len() as u64 > limit {
        return Err(too_large());
    }
    if mime.starts_with("text/plain") && std::str::from_utf8(&data).is_err() {
        return Err("the text is not UTF-8".into());
    }
    Ok((mime, data))
}

impl Daemon {
    /// Without a store the history is locked, see `run_unlock`.
    pub fn new(store: impl Into<Option<Store>>, cfg: Config, wl: Option<WaylandHandle>) -> Arc<Self> {
        let store = store.into().map_or_else(|| Slot::Locked(Held::default()), |s| Slot::Open(Box::new(s)));
        let (events, _) = broadcast::channel(256);
        let (script_requests, script_requests_rx) = mpsc::unbounded_channel();
        // main() validates the configured actions; tests may pass anything.
        let actions = actions::build(&cfg.actions).unwrap_or_else(|e| {
            tracing::error!("{e}; using only the built-in actions");
            actions::build(&[]).expect("built-ins are valid")
        });
        let ignore = Rules::new(&cfg.privacy.ignore_text).unwrap_or_else(|e| {
            tracing::error!("{e}; no text is ignored");
            Rules::default()
        });
        let settings = std::sync::RwLock::new(Arc::new(Settings { cfg, actions, ignore }));
        Arc::new(Self {
            clock: std::sync::atomic::AtomicI64::new(0),
            ui_clients: std::sync::atomic::AtomicUsize::new(0),
            store: Arc::new(Mutex::new(store)),
            encryption: Encryption::default(),
            settings,
            config_path: Mutex::new(None),
            scripts: std::sync::RwLock::new(None),
            script_data: Mutex::new(None),
            script_requests,
            script_requests_rx: Mutex::new(Some(script_requests_rx)),
            wl,
            events,
            rt: Default::default(),
            pause_file: Mutex::new(None),
            pause_changed: tokio::sync::Notify::new(),
            ocr_wake: tokio::sync::Notify::new(),
            trash_wake: tokio::sync::Notify::new(),
            keys_wake: tokio::sync::Notify::new(),
            files_dir: Default::default(),
            clip_turn: Default::default(),
            keys_lock: Default::default(),
            press_lock: Default::default(),
            locks: Default::default(),
        })
    }

    /// Restore the paused state from `path` and keep it there. Call before
    /// `run_ingest`: the first capture is what is on the clipboard already.
    pub fn set_pause_file(&self, path: std::path::PathBuf) {
        let saved = pause::load(&path);
        *self.pause_file.lock().unwrap() = Some(path);
        self.rt.lock().unwrap().paused = saved;
        if let Some(p) = self.paused() {
            tracing::warn!(until = p.until, "recording is still paused; `yankit resume` starts it again");
        }
    }

    /// The pause in effect now, if any.
    pub(crate) fn paused(&self) -> Option<Pause> {
        self.rt.lock().unwrap().paused.filter(|p| !p.is_over(now_ms()))
    }

    pub(crate) fn set_paused(&self, new: Option<Pause>) {
        let old = std::mem::replace(&mut self.rt.lock().unwrap().paused, new);
        if old == new {
            return;
        }
        if let Some(path) = &*self.pause_file.lock().unwrap()
            && let Err(e) = pause::save(path, new)
        {
            tracing::error!("cannot remember whether recording is paused: {}: {e}", path.display());
        }
        tracing::info!(paused = new.is_some(), until = new.and_then(|p| p.until), "recording changed");
        self.pause_changed.notify_one();
        self.emit(DaemonEvent::PausedChanged { paused: new.is_some(), until: new.and_then(|p| p.until) });
    }

    /// Ends timed pauses. `paused` already ignores one that is over; this
    /// tells everyone else.
    pub async fn run_pause_timer(self: Arc<Self>) {
        loop {
            let paused = self.rt.lock().unwrap().paused;
            match paused {
                Some(p) if p.is_over(now_ms()) => self.set_paused(None),
                Some(Pause { until: Some(t) }) => {
                    // In steps: this clock stops while the computer sleeps.
                    let left = Duration::from_millis((t - now_ms()).clamp(1, 10_000) as u64);
                    let _ = tokio::time::timeout(left, self.pause_changed.notified()).await;
                }
                _ => self.pause_changed.notified().await,
            }
        }
    }

    /// Current time in ms, strictly greater than any earlier result, so two
    /// uses within one millisecond still order correctly.
    pub(crate) fn tick(&self) -> i64 {
        use std::sync::atomic::Ordering;
        let now = now_ms();
        let prev = self
            .clock
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| Some(now.max(last + 1)))
            .expect("closure always returns Some");
        now.max(prev + 1)
    }

    /// The settings in effect now.
    pub fn settings(&self) -> Arc<Settings> {
        Arc::clone(&self.settings.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// The config file `config.set` writes and `config.reload` reads. Scripts
    /// are loaded from `scripts/` next to it.
    pub fn set_config_path(&self, path: Option<std::path::PathBuf>) {
        *self.config_path.lock().unwrap() = path;
        self.load_scripts();
    }

    /// Where scripts keep their data. Call before `set_config_path`.
    pub fn set_script_data(&self, dir: std::path::PathBuf) {
        *self.script_data.lock().unwrap() = Some(dir);
    }

    pub fn scripts_dir(&self) -> Option<std::path::PathBuf> {
        self.config_path.lock().unwrap().as_ref().and_then(|p| Some(p.parent()?.join("scripts")))
    }

    /// (Re)load all Lua scripts.
    pub fn load_scripts(&self) {
        let cfg = self.settings().cfg.scripts.clone();
        let requests = self.script_requests.clone();
        let engine = self.scripts_dir().filter(|_| cfg.enabled).map(|dir| {
            let capabilities = cfg.scripts.into_iter().map(|(name, s)| {
                let list = s.capabilities.into_iter().map(|c| match c {
                    crate::config::Capability::Exec => yankit_lua::Capability::Exec,
                    crate::config::Capability::Net => yankit_lua::Capability::Net,
                    crate::config::Capability::Fs => yankit_lua::Capability::Fs,
                });
                (name, list.collect())
            });
            Arc::new(ScriptEngine::new(yankit_lua::Options {
                dir,
                data_dir: self.script_data.lock().unwrap().clone(),
                capabilities: capabilities.collect(),
                host: Arc::new(move |r| drop(requests.send(r))),
            }))
        });
        *self.scripts.write().unwrap_or_else(|p| p.into_inner()) = engine;
    }

    /// Do what scripts ask for. Runs until the daemon stops.
    pub async fn run_script_requests(self: Arc<Self>) {
        let Some(mut rx) = self.script_requests_rx.lock().unwrap().take() else { return };
        while let Some(r) = rx.recv().await {
            match r {
                Request::Copy(clip) => {
                    if let Err(e) = self.add_reps(clip.0, true).await {
                        tracing::warn!("cannot copy what a script made: {}", e.message);
                    }
                }
                Request::Tag { id, tag } => {
                    if let Err(e) = self.set_tag(vec![id], &tag, true).await {
                        tracing::warn!("cannot add a script's tag: {}", e.message);
                    }
                }
                Request::StatusChanged => self.emit(DaemonEvent::ScriptsChanged),
                other => crate::host::perform(other, self.settings().cfg.history.max_text_size as usize),
            }
        }
    }

    fn scripts(&self) -> Option<Arc<ScriptEngine>> {
        self.scripts.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Scripts are loaded again if their settings changed, or if `reload_scripts`.
    fn apply_config(&self, cfg: Config, reload_scripts: bool) -> Result<(), String> {
        let actions = actions::build(&cfg.actions)?;
        let ignore = Rules::new(&cfg.privacy.ignore_text)?;
        crate::ocr::check(&cfg.ocr)?;
        if let Some(wl) = &self.wl {
            wl.send(Command::Options(cfg.read_options()));
        }
        let scripts_changed = cfg.scripts != self.settings().cfg.scripts;
        *self.settings.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(Settings { cfg, actions, ignore });
        if scripts_changed || reload_scripts {
            self.load_scripts();
        }
        self.emit(DaemonEvent::ConfigChanged);
        Ok(())
    }

    /// Re-read the config file and the scripts (`config.reload`, SIGHUP). A
    /// bad config file keeps the current settings and scripts.
    pub fn reload_config(&self) -> Result<(), String> {
        let path = self.config_path.lock().unwrap().clone().ok_or("yankitd has no config file")?;
        let cfg = Config::load(&path)?;
        self.apply_config(cfg, true)?;
        tracing::info!(path = %path.display(), "settings reloaded");
        Ok(())
    }

    fn config_result(&self) -> RpcResult {
        json(ConfigResult {
            path: self.config_path.lock().unwrap().as_ref().map(|p| p.to_string_lossy().into_owned()),
            config: serde_json::to_value(&self.settings().cfg).map_err(internal)?,
        })
    }

    async fn set_config(&self, p: ConfigSetParams) -> RpcResult {
        let path = self
            .config_path
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "yankitd has no config file"))?;
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(internal(format!("{}: {e}", path.display()))),
        };
        let (new_text, cfg) = crate::settings::apply(&text, &p.values, p.actions.as_deref())
            .map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e))?;
        if new_text != text {
            crate::settings::write(&path, &new_text).map_err(|e| internal(format!("{}: {e}", path.display())))?;
            tracing::info!(path = %path.display(), "settings changed");
        }
        self.apply_config(cfg, false).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e))?;
        self.config_result()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DaemonEvent> {
        self.events.subscribe()
    }

    pub(crate) fn emit(&self, e: DaemonEvent) {
        let _ = self.events.send(e); // no subscribers is fine
    }

    /// Run a store operation on the blocking pool.
    pub(crate) async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> yankit_store::Result<T> + Send + 'static,
    ) -> Result<T, RpcError> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || with_store(&store, f)).await.map_err(internal)?
    }

    // ------------------------------------------------------------ ingest

    /// Consume Wayland events until the Wayland thread stops. Primary-selection
    /// captures are held until they settle, so drag-selections store once.
    pub async fn run_ingest(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<WlMessage>) -> String {
        // A settling selection, and whether it may still be synced to the
        // clipboard: not once the clipboard changed after it (a quick Ctrl+C
        // must not be overwritten by the older highlight) or the selection
        // itself went away.
        let mut pending_primary: Option<(Capture, Instant, bool)> = None;
        loop {
            let deadline = pending_primary.as_ref().map(|(_, d, _)| *d);
            let next_at = self.rt.lock().unwrap().sequence.as_ref().and_then(|s| s.next_at);
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(WlMessage::Event(Event::Captured(c))) if c.selection == Selection::Primary => {
                        let settle = Duration::from_millis(self.settings().cfg.history.primary_settle_ms);
                        pending_primary = Some((c, Instant::now() + settle, true));
                    }
                    Some(WlMessage::Event(Event::Read { after })) => {
                        if let Some(s) = self.rt.lock().unwrap().sequence.as_mut() {
                            let now = Instant::now();
                            if after < SEQUENCE_GRACE || s.watched.is_some_and(|w| now - w < SEQUENCE_BURST) {
                                s.watched = Some(now);
                            } else {
                                s.next_at = Some(now + SEQUENCE_QUIET);
                            }
                        }
                    }
                    Some(WlMessage::Event(e)) => {
                        if let Some(p) = pending_primary.as_mut() {
                            match &e {
                                // A secret highlight replaces the pending one: forget both.
                                Event::Ignored { selection: Selection::Primary, reason: IgnoreReason::Secret, .. } => {
                                    pending_primary = None;
                                }
                                _ => p.2 = false,
                            }
                        }
                        self.handle_event(e).await
                    }
                    Some(WlMessage::Fatal(e)) => return e,
                    None => return "Wayland thread exited".into(),
                },
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    if let Some((c, _, sync)) = pending_primary.take() {
                        self.ingest(c, sync).await;
                    }
                }
                _ = tokio::time::sleep_until(next_at.unwrap_or_else(Instant::now)), if next_at.is_some() => {
                    if let Err(e) = self.sequence_next().await {
                        tracing::warn!("paste in sequence stopped: {}", e.message);
                    }
                }
            }
        }
    }

    async fn handle_event(&self, e: Event) {
        // Something else was copied: a sequence must not overwrite it.
        if let Event::Captured(Capture { selection: Selection::Clipboard, .. })
        | Event::Ignored { selection: Selection::Clipboard, reason: IgnoreReason::Secret, .. } = &e
        {
            self.rt.lock().unwrap().sequence = None;
        }
        if let Event::Ignored { selection: Selection::Clipboard, reason, .. } = &e
            && !matches!(reason, IgnoreReason::OwnSource)
        {
            let skip = {
                let mut rt = self.rt.lock().unwrap();
                (rt.clip, rt.skipped) = (Clip::NotStored, None);
                rt.skip_next.take()
            };
            let after = self.skip_over(skip);
            self.clear_later(after);
        }
        match e {
            Event::Read { .. } => {} // see `run_ingest`
            Event::Captured(c) => self.ingest_capture(c).await,
            Event::Cleared(Selection::Clipboard) if self.settings().cfg.history.prevent_empty => self.refill_clipboard().await,
            Event::Cleared(sel) => {
                tracing::debug!(?sel, "selection cleared");
                if sel == Selection::Clipboard {
                    self.rt.lock().unwrap().clip = Clip::Empty;
                }
            }
            Event::Ignored { selection, reason, offered } => match reason {
                IgnoreReason::OwnSource => {}
                IgnoreReason::Secret => tracing::info!(?selection, "skipped a secret (password manager hint)"),
                r => tracing::debug!(?selection, ?r, ?offered, "capture ignored"),
            },
        }
    }

    /// Store one capture (public so tests can feed synthetic captures).
    pub async fn ingest_capture(&self, c: Capture) {
        self.ingest(c, true).await
    }

    async fn ingest(&self, c: Capture, may_sync: bool) {
        if c.selection == Selection::Clipboard {
            self.rt.lock().unwrap().clip = Clip::NotStored; // until it is
        }
        // Paused (e.g. while copying something sensitive) also stops syncing.
        if self.skips(&c) || self.paused().is_some() {
            return;
        }
        let st = self.settings();
        if st.ignore.match_capture(&c) {
            tracing::debug!(selection = ?c.selection, "capture matches privacy.ignore_text; not stored");
            return;
        }
        let on_clipboard = may_sync && self.sync_selections(&c, &st.cfg) || c.selection == Selection::Clipboard;
        if c.selection == Selection::Primary && st.cfg.history.ignore_primary {
            return;
        }
        let mut entry = match ingest::prepare(&c, &st.cfg.history) {
            Ok(e) => e,
            Err(skip) => {
                tracing::debug!(?skip, selection = ?c.selection, "capture not stored");
                return;
            }
        };
        if let Some(scripts) = self.scripts() {
            // Lent to `e:get` while the hooks run, without copying large images.
            let reps = Arc::new(std::mem::take(&mut entry.reps));
            let (verdict, tags) = scripts.capture(script_entry(&entry, &reps)).await;
            entry.reps = Arc::try_unwrap(reps).unwrap_or_else(|r| (*r).clone());
            entry.tags = tags;
            match verdict {
                Verdict::Keep => {}
                Verdict::Drop => {
                    tracing::debug!("a script dropped the capture");
                    return;
                }
                // The other formats (HTML…) still hold the old text: drop them.
                Verdict::Replace(text) => {
                    let new = synthetic_capture(vec![("text/plain;charset=utf-8".to_owned(), text.into_bytes())]);
                    if st.ignore.match_capture(&new) {
                        tracing::debug!("text changed by a script matches privacy.ignore_text; not stored");
                        return;
                    }
                    entry = match ingest::prepare(&new, &st.cfg.history) {
                        Ok(e) => yankit_store::NewEntry { source_url: entry.source_url, origin: entry.origin, tags: entry.tags, ..e },
                        Err(skip) => {
                            tracing::debug!(?skip, "text changed by a script not stored");
                            return;
                        }
                    };
                }
            }
        }
        let is_reoffer = c.offered.iter().any(|m| m == KLIPPER_REOFFER_MIME);
        let selection = c.selection;

        // A mouse selection that extends or trims the previous one (made moments
        // ago and not used since) replaces it instead of adding a fragment.
        let textual = !matches!(entry.kind, yankit_proto::Kind::Image | yankit_proto::Kind::Files);
        let selection_text = (selection == Selection::Primary && textual).then(|| entry.search_text.to_lowercase());
        let merge_window = std::time::Duration::from_secs(st.cfg.history.primary_merge_secs);
        let merge_with = match (&selection_text, &self.rt.lock().unwrap().last_selection) {
            (Some(new), Some(last)) if last.at.elapsed() < merge_window && same_selection(&last.text, new) => {
                Some(last.id)
            }
            _ => None,
        };

        let retention = st.cfg.retention();
        let now = self.tick();
        if let Slot::Locked(held) = &mut *self.store.lock().unwrap_or_else(|p| p.into_inner()) {
            held.push(entry, now);
            return;
        }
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
                    && o.origin == yankit_proto::Origin::Primary
                    && o.use_count == 0
                    && !o.pinned
                    && o.tags.is_empty()
                    && o.note.is_none()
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
                    if on_clipboard && let Some(id) = id {
                        rt.clip = Clip::Entry(id);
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

    /// `history.sync`: copy a new clipboard to the selection, and (with
    /// `both`) a settled selection to the clipboard; true if it did the latter. Our own sets are not
    /// captured again, so this cannot loop.
    fn sync_selections(&self, c: &Capture, cfg: &Config) -> bool {
        let Some(wl) = self.wl.as_ref().filter(|w| w.supports_primary) else { return false };
        let target = match (cfg.history.sync, c.selection) {
            (Sync::ToSelection | Sync::Both, Selection::Clipboard) => Selection::Primary,
            (Sync::Both, Selection::Primary) => Selection::Clipboard,
            _ => return false,
        };
        if c.reps.is_empty() || c.offered.iter().any(|m| m == KLIPPER_REOFFER_MIME) {
            return false;
        }
        let mut h = blake3::Hasher::new();
        for r in &c.reps {
            h.update(&(r.mime.len() as u64).to_le_bytes()).update(r.mime.as_bytes());
            h.update(&(r.data.len() as u64).to_le_bytes()).update(&r.data);
        }
        let hash = *h.finalize().as_bytes();
        {
            let mut rt = self.rt.lock().unwrap();
            if rt.last_synced.is_some_and(|(last, at)| last == hash && at.elapsed() < SYNC_ECHO_WINDOW) {
                tracing::debug!(?c.selection, "not syncing an echo of what was just synced");
                return false;
            }
            rt.last_synced = Some((hash, std::time::Instant::now()));
        }
        if target == Selection::Clipboard {
            let mut rt = self.rt.lock().unwrap();
            rt.sequence = None;
            rt.clip = Clip::NotStored; // until it is
        }
        wl.send(Command::Set(target, c.reps.clone()));
        target == Selection::Clipboard
    }

    /// Prevent an empty clipboard: re-offer the last known clipboard entry.
    async fn refill_clipboard(&self) {
        let Some(wl) = &self.wl else { return };
        let known = self.rt.lock().unwrap().clipboard_entry;
        let reps = self
            .db(move |s| {
                let id = match known {
                    Some(id) if s.summary(id)?.is_some_and(|e| !e.locked) => Some(id),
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
            let mut rt = self.rt.lock().unwrap();
            (rt.clipboard_entry, rt.clip) = (Some(id), Clip::Entry(id));
            drop(rt);
            wl.send(Command::Refill(Selection::Clipboard, to_reps(reps)));
        }
    }

    // ------------------------------------------------------------ RPC

    pub async fn handle(self: &Arc<Self>, method: &str, p: Value) -> RpcResult {
        self.check_hidden(method, &p)?;
        match method {
            method::LIST => {
                let mut p: ListParams = params(p)?;
                crate::when::resolve(&mut p, chrono::Local::now()).map_err(|m| RpcError::new(RpcError::INVALID_PARAMS, m))?;
                if let Some(group) = p.group {
                    return json(self.list_hidden(group, p).await?);
                }
                json(self.db(move |s| s.list(&p)).await?)
            }
            method::GET => {
                let IdParams { id } = params(p)?;
                let e = if is_hidden_id(id) { self.get_hidden(id).await? } else { self.db(move |s| s.get(id)).await? };
                json(e.ok_or_else(|| not_found(id))?)
            }
            method::READ => {
                let ReadParams { id, mime } = params(p)?;
                let m = mime.clone();
                let rep = if is_hidden_id(id) { self.read_hidden(id, &m).await? } else { self.db(move |s| s.rep(id, &m)).await? };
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
                let ActivateParams { id, target, plain, file } = params(p)?;
                if let Some(format) = file {
                    return json(self.activate_file(id, format, target).await?);
                }
                self.activate(id, target, plain).await
            }
            method::PIN | method::UNPIN if p.get("ids").is_some() => {
                // Bulk form: {ids} → {count} of entries that exist.
                let IdsParams { ids } = params(p)?;
                let pinned = method == method::PIN;
                let changed = self
                    .db(move |s| {
                        let mut out = Vec::new();
                        for id in ids {
                            if let Some(e) = s.set_pinned(id, pinned)? {
                                out.push(e);
                            }
                        }
                        Ok(out)
                    })
                    .await?;
                let count = changed.len() as u64;
                for entry in changed {
                    self.emit(DaemonEvent::EntryUpdated { entry });
                }
                json(CountResult { count, undo: false })
            }
            method::PIN | method::UNPIN => {
                let IdParams { id } = params(p)?;
                let pinned = method == method::PIN;
                let s = self.db(move |s| s.set_pinned(id, pinned)).await?.ok_or_else(|| not_found(id))?;
                self.emit(DaemonEvent::EntryUpdated { entry: s.clone() });
                json(s)
            }
            method::PIN_MOVE => {
                let MovePinParams { id, to } = params(p)?;
                let ids = self.db(move |s| s.place_pin(id, to)).await?;
                let ids = ids.ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "only pinned entries can be moved"))?;
                self.emit(DaemonEvent::PinsReordered { ids: ids.clone() });
                json(PinOrder { ids })
            }
            method::JOIN => json(self.join(params(p)?).await?),
            method::LOCK => json(self.lock_entry(params(p)?).await?),
            method::UNLOCK => {
                let IdParams { id } = params(p)?;
                json(self.unlock_entry(id).await?)
            }
            method::LOCKS_STATUS => json(self.locks_status().await?),
            method::LOCKS_SETUP => {
                let LocksSetupParams { password, recovery } = params(p)?;
                json(self.locks_setup(password, recovery).await?)
            }
            method::LOCKS_OPEN => json(self.open_locks(params(p)?).await?),
            method::LOCKS_CLOSE => {
                self.close_locks();
                json(self.locks_status().await?)
            }
            method::LOCKS_PASSWORD => json(self.change_password(params(p)?).await?),
            method::LOCKS_READ => {
                let IdParams { id } = params(p)?;
                json(self.read_locked(id).await?)
            }
            method::COMPARE => json(self.compare(params(p)?).await?),
            method::TEMPLATE_FIELDS => {
                let IdParams { id } = params(p)?;
                let (text, cx) = self.template(id).await?;
                json(template::fields(&text, &cx))
            }
            method::TEMPLATE_FILL => json(self.fill_template(params(p)?).await?),
            method::SEQUENCE_START => json(self.sequence_start(params(p)?).await?),
            method::SEQUENCE_STATUS => json(self.sequence_status()),
            method::SEQUENCE_NEXT => {
                self.sequence_next().await?;
                json(self.sequence_status())
            }
            method::SEQUENCE_STOP => {
                self.rt.lock().unwrap().sequence = None;
                json(self.sequence_status())
            }
            method::TAG | method::UNTAG => {
                let TagParams { ids, tag } = params(p)?;
                let count = self.set_tag(ids, &tag, method == method::TAG).await?;
                json(CountResult { count, undo: false })
            }
            method::TAGS => json(TagsResult { tags: self.db(|s| s.tags()).await? }),
            method::GROUPS => json(self.groups().await?),
            method::GROUPS_ADD => json(self.add_group(params(p)?).await?),
            method::GROUPS_RENAME => json(self.rename_group(params(p)?).await?),
            method::GROUPS_REMOVE => json(self.remove_group(params(p)?).await?),
            method::GROUPS_MOVE => json(self.move_to_group(params(p)?).await?),
            method::DELETE => {
                let IdsParams { ids } = params(p)?;
                let (hidden, ids): (Vec<i64>, Vec<i64>) = ids.into_iter().partition(|id| is_hidden_id(*id));
                if ids.is_empty() && !hidden.is_empty() {
                    let (removed, undo) = self.delete_hidden(hidden).await?;
                    return self.trashed(removed, undo);
                }
                let (removed, undo) = self.db(move |s| s.trash(&ids)).await?;
                self.trashed(removed, undo)
            }
            method::CLEAR => {
                let ClearParams { keep_pinned } = params(p)?;
                let (removed, undo) = self.db(move |s| s.trash_all(keep_pinned)).await?;
                self.trashed(removed, undo)
            }
            method::UNDO => {
                let open = self.locks_open();
                let ids = self.db(move |s| s.undelete(open)).await?;
                let ids = ids.ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, "there is nothing to undo"))?;
                self.emit(DaemonEvent::HistoryChanged);
                if ids.iter().any(|id| is_hidden_id(*id)) {
                    self.emit(DaemonEvent::GroupsChanged);
                }
                json(UndoResult { ids })
            }
            method::STATS => {
                let paused = self.paused();
                let st = self.db(|s| s.stats()).await?;
                json(Stats {
                    entries: st.entries,
                    pinned: st.pinned,
                    total_bytes: st.total_bytes,
                    db_bytes: st.db_bytes,
                    blob_bytes: st.blob_bytes,
                    protocol: self.wl.as_ref().map_or("none".into(), |w| w.protocol.clone()),
                    paused: paused.is_some(),
                    paused_until: paused.and_then(|p| p.until),
                    skip_next: self.skipping(),
                    version: env!("CARGO_PKG_VERSION").into(),
                })
            }
            method::PAUSE => {
                let PauseParams { for_secs } = params(p)?;
                let until = for_secs.map(|s| now_ms().saturating_add(s.saturating_mul(1000).min(i64::MAX as u64) as i64));
                self.set_paused(Some(Pause { until }));
                json(PausedResult { paused: true, until })
            }
            method::RESUME => {
                self.set_paused(None);
                json(PausedResult { paused: false, until: None })
            }
            method::ADD => json(self.add(params(p)?).await?),
            method::NOTE => {
                let NoteParams { id, text } = params(p)?;
                let text = text.trim().to_owned();
                if text.len() > yankit_proto::MAX_NOTE {
                    let m = format!("a note can have at most {} bytes", yankit_proto::MAX_NOTE);
                    return Err(RpcError::new(RpcError::INVALID_PARAMS, m));
                }
                let s = self.db(move |s| s.set_note(id, &text, now_ms())).await?.ok_or_else(|| not_found(id))?;
                self.emit(DaemonEvent::EntryUpdated { entry: s.clone() });
                json(s)
            }
            method::EDIT => {
                let EditParams { id, text } = params(p)?;
                self.edit(id, text).await
            }
            method::ACTIONS => {
                let IdParams { id } = params(p)?;
                let e = self.entry(id).await?;
                let mut actions: Vec<_> = self
                    .settings()
                    .actions
                    .iter()
                    .filter(|a| a.applies(e.summary.kind, e.text.as_deref(), has_html(&e)))
                    .map(Action::info)
                    .collect();
                if let Some(scripts) = self.scripts() {
                    actions.extend(scripts.actions(self.stored_entry(e)).await);
                }
                json(ActionsResult { actions })
            }
            method::RUN_ACTION => {
                let RunActionParams { id, action } = params(p)?;
                self.run_action(id, &action).await
            }
            method::IMPORT_KLIPPER => {
                let ImportParams { path } = params(p)?;
                self.import_klipper(path).await
            }
            method::OCR_STATUS => json(self.ocr_status().await),
            method::EXPORT => json(self.export(params(p)?).await?),
            method::IMPORT => json(self.import(params(p)?).await?),
            method::SCRIPTS => json(match self.scripts() {
                Some(s) => {
                    ScriptsResult { dir: Some(s.dir().to_string_lossy().into_owned()), scripts: s.status().await }
                }
                None => ScriptsResult::default(),
            }),
            method::CONFIG_GET => self.config_result(),
            method::CONFIG_SET => self.set_config(params(p)?).await,
            method::CONFIG_RELOAD => {
                self.reload_config().map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e))?;
                self.config_result()
            }
            method::PASTE => {
                let PasteParams { id, plain, file } = params(p)?;
                json(self.paste(id, plain, file).await?)
            }
            method::FILE => {
                let FileParams { id, format } = params(p)?;
                let path = self.make_file(id, format).await?;
                json(FileResult { uri: file_uri(&path), path: path.to_string_lossy().into_owned() })
            }
            method::SKIP_NEXT => {
                let p: SkipNextParams = params(p)?;
                if p.cancel {
                    self.cancel_skip();
                } else {
                    self.skip_next(p.clear_after_secs.map(Duration::from_secs));
                }
                json(serde_json::json!({}))
            }
            method::PASTE_STATUS => json(PasteStatus {
                enabled: self.settings().cfg.paste.enabled,
                unsupported: keyboard().await.err(),
            }),
            method::ENCRYPTION_STATUS => json(self.encryption_status().await?),
            method::ENCRYPTION_PREPARE => json(self.encryption_prepare().await?),
            method::ENCRYPTION_ENABLE => {
                let p: RecoveryKey = params(p)?;
                json(self.encryption_enable(&p.recovery_key).await?)
            }
            method::ENCRYPTION_DISABLE => json(self.encryption_disable().await?),
            method::ENCRYPTION_UNLOCK => {
                let p: UnlockParams = params(p)?;
                json(self.encryption_unlock(p.recovery_key.as_deref()).await?)
            }
            method::SHORTCUT_GET => {
                let ShortcutGetParams { id } = params(p)?;
                json(match id {
                    None => crate::shortcut::get().await?,
                    Some(id) => ShortcutResult {
                        supported: crate::shortcut::supported().await,
                        keys: self.db(move |s| s.summary(id)).await?.ok_or_else(|| not_found(id))?.key.into_iter().collect(),
                    },
                })
            }
            method::SHORTCUT_SET => json(self.set_shortcut(params(p)?).await?),
            method::SHORTCUT_LIST => {
                let items: Vec<EntrySummary> = self.db(|s| s.keyed()).await?.into_iter().map(|(_, e)| e).collect();
                json(items)
            }
            method::SHORTCUT_PRESS => {
                let PressParams { slot } = params(p)?;
                json(self.press(slot).await?)
            }
            method::UI_TOGGLE => json(UiResult { delivered: self.to_ui(DaemonEvent::UiToggle) }),
            method::UI_SHOW => json(UiResult { delivered: self.show_ui() }),
            other => Err(RpcError::new(RpcError::METHOD_NOT_FOUND, format!("unknown method {other:?}"))),
        }
    }

    /// Ask running popups to show; returns how many there are.
    pub(crate) fn show_ui(&self) -> u64 {
        self.to_ui(DaemonEvent::UiShow)
    }

    fn to_ui(&self, e: DaemonEvent) -> u64 {
        let delivered = self.ui_clients.load(std::sync::atomic::Ordering::SeqCst) as u64;
        if delivered > 0 {
            self.emit(e);
        }
        delivered
    }

    async fn set_tag(&self, ids: Vec<i64>, tag: &str, on: bool) -> Result<u64, RpcError> {
        let tag = yankit_proto::normalize_tag(tag).ok_or_else(|| {
            RpcError::new(RpcError::INVALID_PARAMS, "a tag needs 1 to 40 characters")
        })?;
        let changed = self.db(move |s| s.set_tag(&ids, &tag, on)).await?;
        let count = changed.len() as u64;
        for entry in changed {
            self.emit(DaemonEvent::EntryUpdated { entry });
        }
        Ok(count)
    }

    async fn entry(&self, id: i64) -> Result<Entry, RpcError> {
        self.db(move |s| s.get(id)).await?.ok_or_else(|| not_found(id))
    }

    /// Store `text` as an entry (or bump the identical one), and copy it if `copy`.
    async fn add_text(&self, text: String, copy: bool) -> Result<EntrySummary, RpcError> {
        self.add_reps(vec![("text/plain;charset=utf-8".to_owned(), text.into_bytes())], copy).await
    }

    async fn add_reps(&self, reps: Vec<(String, Vec<u8>)>, copy: bool) -> Result<EntrySummary, RpcError> {
        let hist = self.settings().cfg.history.clone();
        Ok(self.store_new(reps, hist, Vec::new(), false, copy).await?.entry)
    }

    /// `add`: an entry the user made. Unlike a capture it is stored while
    /// paused and with `ignore_images`, and never in part.
    async fn add(&self, p: AddParams) -> Result<AddResult, RpcError> {
        let invalid = |m: String| RpcError::new(RpcError::INVALID_PARAMS, m);
        let mut tags = Vec::new();
        for t in &p.tags {
            tags.push(yankit_proto::normalize_tag(t).ok_or_else(|| invalid("a tag needs 1 to 40 characters".into()))?);
        }
        if p.copy && self.wl.is_none() {
            return Err(RpcError::new(RpcError::NO_CLIPBOARD, "no clipboard access; nothing was added"));
        }
        let mut hist = self.settings().cfg.history.clone();
        hist.ignore_images = false;
        let limits = hist.clone();
        let reps = tokio::task::spawn_blocking(move || p.reps.into_iter().map(|r| read_rep(r, &limits)).collect::<Result<Vec<_>, _>>())
            .await
            .map_err(internal)?
            .map_err(invalid)?;
        if !p.copy {
            self.keep_refill().await?;
        }
        self.store_new(reps, hist, tags, p.pin, p.copy).await
    }

    /// If the clipboard is emptied before anything is copied, the newest entry
    /// is offered. That must not become one that is about to be added.
    async fn keep_refill(&self) -> Result<(), RpcError> {
        if self.rt.lock().unwrap().clipboard_entry.is_none() {
            let newest = self.db(|s| s.newest()).await?;
            self.rt.lock().unwrap().clipboard_entry = newest;
        }
        Ok(())
    }

    async fn export(&self, p: ExportParams) -> Result<ExportResult, RpcError> {
        let (store, now) = (Arc::clone(&self.store), now_ms());
        let entries = tokio::task::spawn_blocking(move || transfer::export(&store, &p, now)).await.map_err(internal)??;
        let encrypted = self.db(|s| Ok(s.encrypted())).await?;
        tracing::info!(entries, "exported the history");
        let locked = self.db(|s| s.locked_count()).await?;
        Ok(ExportResult { entries, encrypted, locked })
    }

    async fn import(&self, p: ImportFileParams) -> Result<ImportResult, RpcError> {
        if !p.dry_run {
            self.keep_refill().await?;
        }
        let (store, st, now, dry_run) = (Arc::clone(&self.store), self.settings(), self.tick(), p.dry_run);
        let result = tokio::task::spawn_blocking(move || {
            // A backup is wanted as a whole, whatever is recorded now.
            let hist = crate::config::History { ignore_images: false, ..st.cfg.history.clone() };
            let retention = st.cfg.retention();
            transfer::Import { path: &p.path, dry_run, hist: &hist, retention: &retention, rules: &st.ignore, now }.run(&store)
        })
        .await
        .map_err(internal)?;
        if !dry_run {
            // Also after an error: some entries may be there.
            self.emit(DaemonEvent::HistoryChanged);
        }
        tracing::info!(?result, dry_run, "imported a file");
        result
    }

    async fn store_new(
        &self,
        reps: Vec<(String, Vec<u8>)>,
        hist: crate::config::History,
        tags: Vec<String>,
        pin: bool,
        copy: bool,
    ) -> Result<AddResult, RpcError> {
        let now = self.tick();
        let retention = self.settings().cfg.retention();
        let capture = synthetic_capture(reps);
        // Hashing and previewing large text happens off the async thread.
        let (result, removed, reps) = self
            .db(move |s| {
                let entry = match ingest::prepare(&capture, &hist) {
                    Ok(e) => e,
                    Err(skip) => return Ok(Err(skip)),
                };
                let outcome = s.insert(entry, now)?;
                let created = matches!(outcome, InsertOutcome::Inserted(_));
                let mut summary = outcome.summary().clone();
                // Before the limits are applied: both protect the entry.
                if pin {
                    summary = s.set_pinned(summary.id, true)?.unwrap_or(summary);
                }
                for t in &tags {
                    summary = s.set_tag(&[summary.id], t, true)?.pop().unwrap_or(summary);
                }
                Ok(Ok((AddResult { entry: summary, created }, s.enforce_retention(&retention, now)?, capture.reps)))
            })
            .await?
            .map_err(|skip| {
                let why = match skip {
                    ingest::Skip::Whitespace => "it is empty",
                    ingest::Skip::TooLarge => "it is larger than the limits in the settings",
                    ingest::Skip::Nothing => "it has no text, image or files",
                };
                RpcError::new(RpcError::INVALID_PARAMS, format!("this cannot be stored: {why}"))
            })?;
        // Pinned and tagged entries alone can fill the history.
        if !copy && removed.contains(&result.entry.id) {
            self.emit(DaemonEvent::EntriesRemoved { ids: removed });
            return Err(RpcError::new(
                RpcError::INVALID_PARAMS,
                "the history is full of pinned, tagged and noted entries; raise its limits in the settings",
            ));
        }
        let entry = result.entry.clone();
        self.emit(if result.created { DaemonEvent::EntryAdded { entry } } else { DaemonEvent::EntryUpdated { entry } });
        if !removed.is_empty() {
            self.emit(DaemonEvent::EntriesRemoved { ids: removed });
        }
        if copy && let Some(wl) = &self.wl {
            self.set_clipboard(wl, result.entry.id, reps);
        }
        Ok(result)
    }

    /// Replace entry `id` with `text`. The new entry keeps the pin, tags and note, and is
    /// copied if the old one was the clipboard's content.
    async fn edit(&self, id: i64, text: String) -> RpcResult {
        let entry = self.db(move |s| s.get(id)).await?.ok_or_else(|| not_found(id))?;
        if entry.text.is_none() || matches!(entry.summary.kind, Kind::Image | Kind::Files) {
            return Err(RpcError::new(
                RpcError::INVALID_PARAMS,
                format!("entry {id} is not text ({}) and cannot be edited", entry.summary.kind.as_str()),
            ));
        }
        let old = entry.summary;
        let was_clipboard = self.rt.lock().unwrap().clipboard_entry == Some(id);
        let reps = vec![("text/plain;charset=utf-8".to_owned(), text.into_bytes())];
        // Copied below: only once it is certain that the new entry was kept.
        let mut new = self.add_reps(reps.clone(), false).await?;
        if was_clipboard && let Some(wl) = &self.wl {
            self.set_clipboard(wl, new.id, synthetic_capture(reps).reps);
        }
        if new.id != id {
            let new_id = new.id;
            let (kept, removed) = self
                .db(move |s| {
                    s.copy_tags(id, new_id)?;
                    s.copy_note(id, new_id)?;
                    s.move_key(id, new_id)?;
                    let kept = if old.pinned {
                        s.move_pin(id, new_id)?
                    } else if !old.tags.is_empty() || old.note.is_some() || old.key.is_some() {
                        s.summary(new_id)?
                    } else {
                        None
                    };
                    Ok((kept, s.delete(&[id])?))
                })
                .await?;
            if let Some(p) = kept {
                new = p;
                self.emit(DaemonEvent::EntryUpdated { entry: new.clone() });
            }
            self.removed(removed)?;
        }
        json(new)
    }

    async fn run_action(&self, id: i64, action_id: &str) -> RpcResult {
        let e = self.entry(id).await?;
        if action_id.starts_with("lua:") {
            let scripts = self.scripts().ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, "scripts are off"))?;
            tracing::info!(id, action = %action_id, "running action");
            let copied = scripts
                .run(action_id, self.stored_entry(e))
                .await
                .map_err(|e| RpcError::new(RpcError::ACTION_FAILED, e))?;
            let entry = match copied {
                Some(clip) => Some(self.add_reps(clip.0, true).await?),
                None => None,
            };
            return json(RunActionResult { entry, file: None });
        }
        let formatted = has_html(&e);
        let (kind, text) = (e.summary.kind, e.text);
        let st = self.settings();
        let action = st
            .actions
            .iter()
            .find(|a| a.id == action_id)
            .ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, format!("no action {action_id:?}")))?;
        if !action.applies(kind, text.as_deref(), formatted) {
            return Err(RpcError::new(
                RpcError::INVALID_PARAMS,
                format!("action {:?} does not apply to entry {id}", action.name),
            ));
        }
        tracing::info!(id, action = %action.id, "running action");
        let html = match action.run {
            crate::actions::Run::Markdown => self.db(move |s| s.load(id, "text/html")).await?.map(|d| convert::decode(&d)),
            _ => None,
        };
        let outcome = action
            .run(id, text.as_deref().unwrap_or(""), html, st.cfg.history.max_text_size as usize)
            .await
            .map_err(|e| RpcError::new(RpcError::ACTION_FAILED, format!("{}: {e}", action.name)))?;
        let entry = match outcome {
            Outcome::Nothing => None,
            Outcome::File(format) => {
                self.activate_file(id, format, Target::Clipboard).await?;
                return json(RunActionResult { entry: None, file: Some(format) });
            }
            Outcome::Copy(text) => Some(self.add_text(text, true).await?),
        };
        json(RunActionResult { entry, file: None })
    }

    async fn import_klipper(&self, path: Option<String>) -> RpcResult {
        let path = path
            .map(std::path::PathBuf::from)
            .or_else(import::default_dir)
            .ok_or_else(|| RpcError::new(RpcError::IMPORT_FAILED, "no data directory"))?;
        let st = self.settings();
        let hist = st.cfg.history.clone();
        let retention = st.cfg.retention();
        // Read Klipper's files without holding the store.
        let items = tokio::task::spawn_blocking(move || import::klipper(&path))
            .await
            .map_err(internal)?
            .map_err(|e| RpcError::new(RpcError::IMPORT_FAILED, e))?;
        let now = self.tick();
        let result = self
            .db(move |s| {
                let mut r = ImportResult::default();
                let mut added = transfer::Added::default();
                // Oldest first, so equal timestamps keep Klipper's order.
                for item in items.into_iter().rev() {
                    let capture = synthetic_capture(item.reps);
                    if st.ignore.match_capture(&capture) {
                        r.skipped += 1;
                        continue;
                    }
                    match ingest::prepare(&capture, &hist) {
                        Err(_) => r.skipped += 1,
                        Ok(entry) => match s.import(entry, item.created_ms, item.last_used_ms, item.pinned)? {
                            InsertOutcome::Inserted(e) => {
                                r.imported += 1;
                                added.push(transfer::New {
                                    id: e.id,
                                    protected: e.pinned,
                                    last_used: e.last_used_at,
                                    size: e.size_bytes,
                                });
                            }
                            InsertOutcome::Bumped(_) => r.merged += 1,
                        },
                    }
                }
                r.expired = added.fit(s, &retention, now)?.len() as u64;
                r.imported -= r.expired;
                Ok(r)
            })
            .await?;
        tracing::info!(?result, "imported Klipper history");
        self.emit(DaemonEvent::HistoryChanged);
        json(result)
    }

    /// Own the clipboard with entry `id` (and the selection, with `sync`).
    fn set_clipboard(&self, wl: &WaylandHandle, id: i64, reps: Vec<Representation>) {
        if self.settings().cfg.history.sync != Sync::Off && wl.supports_primary {
            wl.send(Command::Set(Selection::Primary, reps.clone()));
        }
        wl.send(Command::Set(Selection::Clipboard, reps));
        let mut rt = self.rt.lock().unwrap();
        (rt.clipboard_entry, rt.clip) = (Some(id), Clip::Entry(id));
        rt.sequence = None;
        drop(rt);
        self.clear_later(None);
    }

    /// Next to the database, for what is not part of the history.
    fn state_file(&self, name: &str) -> Option<std::path::PathBuf> {
        self.pause_file.lock().unwrap().as_ref().map(|p| p.with_file_name(name))
    }

    fn entry_keys(&self) -> Result<EntryKeys, RpcError> {
        self.state_file("keys.json").map(EntryKeys::new).ok_or_else(|| RpcError::new(RpcError::INTERNAL, "no data directory"))
    }

    async fn set_shortcut(&self, p: ShortcutSetParams) -> Result<ShortcutResult, RpcError> {
        let _one = self.keys_lock.lock().await;
        let entries = self.db(|s| s.keyed()).await?.into_iter().map(|(slot, e)| (slot, e.preview.chars().take(40).collect())).collect();
        let Some(id) = p.id else {
            let (result, lost) = crate::shortcut::set(&p, self.state_file("shortcut.json"), &self.entry_keys()?, &entries).await?;
            self.lost_keys(lost).await?;
            return Ok(result);
        };
        self.db(move |s| s.summary(id)).await?.ok_or_else(|| not_found(id))?;
        let slot = self.db(move |s| s.key_slot(id)).await?;
        if p.key.trim().is_empty() {
            self.lost_keys(slot.into_iter().collect()).await?;
            return Ok(ShortcutResult { supported: true, keys: Vec::new() });
        }
        let slot = slot.map_or_else(yankit_store::random_id, Ok).map_err(internal)?;
        let (key, lost) = self.entry_keys()?.set(&slot, &p.key, p.replace, &entries).await?;
        let text = key.clone();
        let entry = self
            .db(move |s| {
                s.set_key(id, &slot, &text)?;
                s.summary(id)
            })
            .await?;
        self.lost_keys(lost).await?;
        if let Some(entry) = entry {
            self.emit(DaemonEvent::EntryUpdated { entry });
        }
        Ok(ShortcutResult { supported: true, keys: vec![key] })
    }

    /// These entries have no key anymore.
    async fn lost_keys(&self, slots: Vec<String>) -> Result<(), RpcError> {
        for slot in slots {
            if let Some(entry) = self.db(move |s| s.remove_key(&slot)).await? {
                self.emit(DaemonEvent::EntryUpdated { entry });
            }
        }
        self.free_keys().await
    }

    /// Free the keys of entries that are gone.
    async fn free_keys(&self) -> Result<(), RpcError> {
        let used = self.db(|s| s.slots()).await?; // fails while it is locked
        self.entry_keys()?.clean(&used).await
    }

    pub async fn run_keys(self: Arc<Self>) {
        let mut events = self.subscribe();
        {
            let _one = self.keys_lock.lock().await;
            crate::shortcut::repair().await;
        }
        loop {
            {
                let _one = self.keys_lock.lock().await;
                match self.free_keys().await {
                    Err(e) if !matches!(e.code, RpcError::LOCKED | RpcError::NO_SHORTCUTS) => {
                        tracing::warn!("cannot free the keys of deleted entries: {}", e.message);
                    }
                    _ => {}
                }
            }
            loop {
                use tokio::sync::broadcast::error::RecvError;
                tokio::select! {
                    _ = self.keys_wake.notified() => break,
                    e = events.recv() => match e {
                        Ok(DaemonEvent::EntriesRemoved { .. } | DaemonEvent::EncryptionChanged) | Err(RecvError::Lagged(_)) => break,
                        Ok(_) => {}
                        Err(RecvError::Closed) => return,
                    }
                }
            }
        }
    }

    /// The key of an entry was pressed: paste it, or copy it if pasting is off.
    async fn press(&self, slot: String) -> Result<PressResult, RpcError> {
        let id = self.db(move |s| s.entry_of_slot(&slot)).await?.ok_or_else(|| RpcError::new(RpcError::NOT_FOUND, "no entry has this key"))?;
        let _one = self.press_lock.lock().await; // pressed again before it was done
        let mut paste = id;
        if self.db(move |s| s.is_locked(id)).await? && !self.locks_open() {
            return Ok(PressResult { id, form: self.to_ui(DaemonEvent::UiFill { id }) == 0 });
        }
        if self.db(move |s| s.summary(id)).await?.is_some_and(|e| e.tags.iter().any(|t| t == template::TAG)) {
            let (text, cx) = self.template(id).await?;
            let fields = template::fields(&text, &cx);
            if !fields.asks.is_empty() || fields.problem.is_some() {
                return Ok(PressResult { id, form: self.to_ui(DaemonEvent::UiFill { id }) == 0 });
            }
            paste = self.fill_template(FillParams { id, values: Default::default(), target: None }).await?.id;
        }
        if !self.settings().cfg.paste.enabled {
            self.activate(paste, Target::Clipboard, false).await?;
            return Ok(PressResult { id, form: false });
        }
        let released = tokio::task::spawn_blocking(|| yankit_wayland::wait_released(KEYS_HELD)).await.map_err(internal)?;
        if matches!(released, Ok(true)) {
            self.paste(paste, false, None).await?;
        } else {
            tracing::info!(id, ?released, "only copied: the keys were not released");
            self.activate(paste, Target::Clipboard, false).await?;
        }
        Ok(PressResult { id, form: false })
    }

    fn trashed(&self, ids: Vec<i64>, undo: bool) -> RpcResult {
        let count = ids.len() as u64;
        self.removed(ids)?;
        self.wake_trash(undo);
        json(CountResult { count, undo })
    }

    pub(crate) fn wake_trash(&self, undo: bool) {
        if undo {
            self.trash_wake.notify_one();
        }
    }

    /// Really forget deleted entries when it is too late to undo it.
    pub async fn run_undo(self: Arc<Self>) {
        loop {
            self.trash_wake.notified().await;
            while let Ok(Some(rest)) = self.db(|s| Ok(s.expire(UNDO_TIME))).await {
                tokio::time::sleep(rest + Duration::from_millis(50)).await;
            }
            self.keys_wake.notify_one();
        }
    }

    pub(crate) fn removed(&self, ids: Vec<i64>) -> RpcResult {
        let count = ids.len() as u64;
        {
            let mut rt = self.rt.lock().unwrap();
            if rt.clipboard_entry.is_some_and(|c| ids.contains(&c)) {
                rt.clipboard_entry = None;
            }
        }
        if !ids.is_empty() {
            if let Some(files) = self.files() {
                files.remove(&ids);
            }
            self.emit(DaemonEvent::EntriesRemoved { ids });
        }
        json(CountResult { count, undo: false })
    }

    /// `join`: the result is a normal new entry; the others stay as they are.
    async fn join(&self, p: JoinParams) -> Result<JoinResult, RpcError> {
        if p.copy {
            self.wayland()?; // before anything is stored
        }
        let ids = unique(p.ids);
        let asked = ids.len() as u64;
        let mut entries = self
            .db(move |s| ids.into_iter().filter_map(|id| text_of(s, id).transpose()).collect::<Result<Vec<_>, _>>())
            .await?;
        if p.oldest_first {
            entries.sort_by_key(|(e, _)| (e.last_used_at, e.id));
        }
        let texts: Vec<String> = entries.into_iter().filter_map(|(_, text)| text).collect();
        if texts.is_empty() {
            return Err(RpcError::new(RpcError::INVALID_PARAMS, "none of these entries has text"));
        }
        let joined = texts.len() as u64;
        // A line copied with its line break must not leave an empty line.
        let lines: Vec<&str> = texts.iter().map(|t| t.strip_suffix('\n').unwrap_or(t)).collect();
        let text = lines.join(p.separator.as_deref().unwrap_or("\n"));
        let entry = self.add_reps(vec![("text/plain;charset=utf-8".into(), text.into_bytes())], false).await?;
        if p.copy {
            self.activate(entry.id, Target::Clipboard, false).await?;
        }
        Ok(JoinResult { entry, joined, skipped: asked - joined })
    }

    async fn compare(&self, p: CompareParams) -> Result<CompareResult, RpcError> {
        let invalid = |m: String| RpcError::new(RpcError::INVALID_PARAMS, m);
        let (a, b) = self.db(move |s| Ok((text_of(s, p.a)?, text_of(s, p.b)?))).await?;
        let (mut a, mut b) = (a.ok_or_else(|| not_found(p.a))?, b.ok_or_else(|| not_found(p.b))?);
        if p.oldest_first && (a.0.last_used_at, a.0.id) > (b.0.last_used_at, b.0.id) {
            std::mem::swap(&mut a, &mut b);
        }
        let ((left, old), (right, new)) = (a, b);
        let text = |e: &EntrySummary, t: Option<String>| match t {
            None => Err(invalid(format!("entry {} has no text to compare", e.id))),
            Some(t) if t.len() > compare::MAX_TEXT => Err(invalid(format!("entry {} is too large to compare", e.id))),
            Some(t) => Ok(t),
        };
        let (old, new) = (text(&left, old)?, text(&right, new)?);
        let identical = old == new;
        let rows = tokio::task::spawn_blocking(move || compare::rows(&old, &new, p.ignore_spaces)).await.map_err(internal)?;
        Ok(CompareResult { left, right, identical, rows })
    }

    /// The text of a template, and what its fields are filled with.
    async fn template(&self, id: i64) -> Result<(String, template::Context), RpcError> {
        let clip = self.rt.lock().unwrap().clip;
        let (entry, clipboard) = self
            .db(move |s| {
                let clipboard = match clip {
                    Clip::Entry(c) => text_of(s, c)?.map(|(_, text)| text),
                    Clip::NotStored => None,
                    Clip::Empty => Some(None),
                };
                Ok((text_of(s, id)?, clipboard))
            })
            .await?;
        let (e, text) = entry.ok_or_else(|| not_found(id))?;
        let invalid = |m: &str| RpcError::new(RpcError::INVALID_PARAMS, m);
        if !e.tags.iter().any(|t| t == template::TAG) {
            return Err(invalid("this entry is not a template; give it the tag \"template\" first"));
        }
        let text = text.ok_or_else(|| invalid("this entry has no text"))?;
        let clipboard = match clipboard {
            Some(Some(text)) => Ok(text),
            Some(None) => Err("there is no text on the clipboard".into()),
            None => Err("what is on the clipboard is not in the history".into()),
        };
        Ok((text, template::Context { now: chrono::Local::now(), clipboard }))
    }

    async fn fill_template(&self, p: FillParams) -> Result<EntrySummary, RpcError> {
        if p.target.is_some() {
            self.wayland()?; // before anything is stored
        }
        let (text, cx) = self.template(p.id).await?;
        let text = template::fill(&text, &cx, &p.values).map_err(|m| RpcError::new(RpcError::INVALID_PARAMS, m))?;
        if text.is_empty() {
            return Err(RpcError::new(RpcError::INVALID_PARAMS, "the result is empty"));
        }
        let entry = self.add_reps(vec![("text/plain;charset=utf-8".into(), text.into_bytes())], false).await?;
        if let Some(target) = p.target {
            self.activate(entry.id, target, false).await?;
        }
        Ok(entry)
    }

    /// Put the first entry on the clipboard. Each time it is pasted, the next
    /// one follows, until something else is copied.
    async fn sequence_start(&self, p: SequenceParams) -> Result<SequenceStatus, RpcError> {
        self.wayland()?;
        let ids = unique(p.ids);
        let mut found = self.db(move |s| ids.into_iter().filter_map(|id| s.summary(id).transpose()).collect::<Result<Vec<_>, _>>()).await?;
        if p.oldest_first {
            found.sort_by_key(|e| (e.last_used_at, e.id));
        }
        if found.is_empty() {
            return Err(RpcError::new(RpcError::INVALID_PARAMS, "none of these entries exist"));
        }
        let total = found.len();
        self.sequence_set(found.into_iter().map(|e| e.id).collect(), total).await?;
        Ok(self.sequence_status())
    }

    async fn sequence_next(&self) -> Result<(), RpcError> {
        let Some(s) = self.rt.lock().unwrap().sequence.take() else { return Ok(()) };
        self.sequence_set(s.rest, s.total).await
    }

    /// Go on with the first of `rest` that still exists. After the last one
    /// the sequence is over, and that entry stays on the clipboard.
    async fn sequence_set(&self, mut rest: VecDeque<i64>, total: usize) -> Result<(), RpcError> {
        while let Some(id) = rest.pop_front() {
            match self.activate(id, Target::Clipboard, false).await {
                Ok(_) => {
                    self.rt.lock().unwrap().sequence = Some(Sequence { rest, total, watched: None, next_at: None });
                    return Ok(());
                }
                Err(e) if e.code == RpcError::NOT_FOUND => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn sequence_status(&self) -> SequenceStatus {
        match &self.rt.lock().unwrap().sequence {
            Some(s) => SequenceStatus { left: s.rest.len() as u64 + 1, total: s.total as u64 },
            None => SequenceStatus::default(),
        }
    }

    pub(crate) fn wayland(&self) -> Result<&WaylandHandle, RpcError> {
        self.wl.as_ref().ok_or_else(|| RpcError::new(RpcError::NO_CLIPBOARD, "yankitd is running without Wayland"))
    }

    pub fn set_files_dir(&self, dir: std::path::PathBuf) {
        *self.files_dir.lock().unwrap() = Some(dir);
    }

    pub(crate) fn files(&self) -> Option<convert::Files> {
        self.files_dir.lock().unwrap().clone().map(convert::Files::new)
    }

    /// Make a file of an entry, for programs that want one.
    async fn make_file(&self, id: i64, format: Option<FileFormat>) -> Result<std::path::PathBuf, RpcError> {
        let made = self
            .db(move |s| {
                let Some((e, text)) = text_of(s, id)? else { return Ok(None) };
                Ok(Some((e, text, s.load_all(id)?)))
            })
            .await?;
        let (e, text, reps) = made.ok_or_else(|| not_found(id))?;
        if e.kind == Kind::Files {
            return Err(RpcError::new(RpcError::INVALID_PARAMS, "this entry is about files already"));
        }
        let files = self.files().ok_or_else(|| RpcError::new(RpcError::INTERNAL, "no directory for files"))?;
        tokio::task::spawn_blocking(move || {
            let (data, extension) =
                convert::file(&reps, text.as_deref(), format).map_err(|m| RpcError::new(RpcError::INVALID_PARAMS, m))?;
            let copied = chrono::DateTime::from_timestamp_millis(e.last_used_at).unwrap_or_default().with_timezone(&chrono::Local);
            let name = format!("{} {}.{extension}", if e.kind == Kind::Image { "Image" } else { "Text" }, copied.format("%Y-%m-%d %H-%M-%S"));
            files.write(id, &name, &data).map_err(|e| RpcError::new(RpcError::INTERNAL, format!("cannot write the file: {e}")))
        })
        .await
        .map_err(internal)?
    }

    /// Copy an entry as a file. That is not stored: the file does not stay.
    async fn activate_file(&self, id: i64, format: FileFormat, target: Target) -> Result<EntrySummary, RpcError> {
        let wl = self.wayland()?;
        let path = self.make_file(id, Some(format)).await?;
        let reps = to_reps(vec![("text/uri-list".into(), format!("{}\r\n", file_uri(&path)).into_bytes())]);
        let now = self.tick();
        let summary = self.db(move |s| s.touch(id, now)).await?.ok_or_else(|| not_found(id))?;
        if target != Target::Clipboard && wl.supports_primary {
            wl.send(Command::Set(Selection::Primary, reps.clone()));
        }
        if target != Target::Primary {
            wl.send(Command::Set(Selection::Clipboard, reps));
            let mut rt = self.rt.lock().unwrap();
            (rt.clipboard_entry, rt.clip, rt.sequence) = (Some(id), Clip::NotStored, None);
            drop(rt);
            self.clear_later(None);
        }
        self.emit(DaemonEvent::EntryUpdated { entry: summary.clone() });
        Ok(summary)
    }

    /// The clipboard has something that must not be offered again.
    pub(crate) fn clipboard_not_stored(&self) {
        let mut rt = self.rt.lock().unwrap();
        (rt.clipboard_entry, rt.clip, rt.sequence) = (None, Clip::NotStored, None);
    }

    /// The clipboard has changed: start the time after which it is emptied.
    pub(crate) fn clear_later(&self, after: Option<Duration>) {
        let turn = self.clip_turn.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let setting = self.settings().cfg.privacy.clear_after;
        let setting = (setting > 0).then(|| Duration::from_millis(setting as u64));
        let Some(after) = after.into_iter().chain(setting).min() else { return };
        let (Some(wl), current) = (self.wl.clone(), Arc::clone(&self.clip_turn)) else { return };
        let rt = Arc::clone(&self.rt);
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            if current.load(std::sync::atomic::Ordering::SeqCst) != turn {
                return; // something else was copied since
            }
            wl.send(Command::Clear);
            let mut rt = rt.lock().unwrap();
            (rt.clipboard_entry, rt.clip, rt.sequence) = (None, Clip::Empty, None);
        });
    }

    /// Do not save what is copied next; `clear_after` that, empty the clipboard.
    pub(crate) fn skip_next(self: &Arc<Self>, clear_after: Option<Duration>) {
        let until = Instant::now() + SKIP_WITHIN;
        self.rt.lock().unwrap().skip_next = Some(SkipNext { until, clear_after });
        self.emit(DaemonEvent::SkipNextChanged { active: true });
        let daemon = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(SKIP_WITHIN).await;
            let over = daemon.rt.lock().unwrap().skip_next.take_if(|s| s.until == until);
            daemon.skip_over(over);
        });
    }

    pub(crate) fn cancel_skip(&self) {
        let skip = self.rt.lock().unwrap().skip_next.take();
        self.skip_over(skip);
    }

    /// Whether the next copy is not saved.
    pub(crate) fn skipping(&self) -> bool {
        self.rt.lock().unwrap().skip_next.is_some()
    }

    /// Say that `skip`, if any, was used or has ended.
    fn skip_over(&self, skip: Option<SkipNext>) -> Option<Duration> {
        let skip = skip?;
        self.emit(DaemonEvent::SkipNextChanged { active: false });
        skip.clear_after
    }

    /// Whether this capture is the one that `skip_next` is about.
    fn skips(&self, c: &Capture) -> bool {
        let text = |c: &Capture| c.reps.iter().find(|r| r.mime.starts_with("text/plain")).map(|r| r.data.clone());
        let mut rt = self.rt.lock().unwrap();
        let armed = rt.skip_next.as_ref().is_some_and(|s| Instant::now() < s.until);
        if c.selection == Selection::Primary {
            // Highlighted to be copied, or a moment ago.
            return armed || rt.skipped.is_some() && rt.skipped == text(c);
        }
        let skip = rt.skip_next.take().filter(|_| armed);
        rt.skipped = skip.as_ref().and_then(|_| text(c));
        drop(rt);
        let skips = skip.is_some();
        let after = self.skip_over(skip);
        self.clear_later(after);
        if skips {
            tracing::info!("this copy is not saved, as asked");
        }
        skips
    }

    async fn activate(&self, id: i64, target: Target, plain: bool) -> RpcResult {
        let wl = self.wayland()?;
        if target != Target::Clipboard && !wl.supports_primary {
            return Err(RpcError::new(
                RpcError::NO_CLIPBOARD,
                "this compositor cannot set the primary selection",
            ));
        }
        if is_hidden_id(id) || self.db(move |s| s.is_locked(id)).await? {
            return json(self.activate_locked(id, target, plain).await?);
        }
        let now = self.tick();
        let (summary, reps) = self
            .db(move |s| {
                let reps = if plain {
                    let text = text_of(s, id)?.and_then(|(_, text)| text);
                    text.map(|t| ("text/plain;charset=utf-8".to_owned(), t.into_bytes())).into_iter().collect()
                } else {
                    s.load_all(id)?
                };
                if plain && reps.is_empty() {
                    return Ok((s.summary(id)?, reps));
                }
                Ok((s.touch(id, now)?, reps))
            })
            .await?;
        let summary = summary.ok_or_else(|| not_found(id))?;
        if plain && reps.is_empty() {
            return Err(RpcError::new(RpcError::INVALID_PARAMS, "this entry has no text"));
        }
        let reps = to_reps(reps);
        match target {
            Target::Clipboard => self.set_clipboard(wl, id, reps),
            Target::Primary => {
                wl.send(Command::Set(Selection::Primary, reps));
            }
            Target::Both => {
                wl.send(Command::Set(Selection::Primary, reps.clone()));
                wl.send(Command::Set(Selection::Clipboard, reps));
                let mut rt = self.rt.lock().unwrap();
                (rt.clipboard_entry, rt.clip) = (Some(id), Clip::Entry(id));
                rt.sequence = None;
                drop(rt);
                self.clear_later(None);
            }
        }
        self.emit(DaemonEvent::EntryUpdated { entry: summary.clone() });
        if let Some(scripts) = self.scripts()
            && let Ok(e) = self.entry(id).await
        {
            scripts.activated(self.stored_entry(e));
        }
        json(summary)
    }

    /// Copy an entry and send the paste keys to the focused window. The
    /// caller has closed its own window by now.
    async fn paste(&self, id: i64, plain: bool, file: Option<FileFormat>) -> Result<PasteResult, RpcError> {
        let cfg = self.settings().cfg.paste.clone();
        // Only when the user turned it on: any program can ask.
        if !cfg.enabled {
            let m = "pasting is off; turn it on with `yankit config set paste.enabled true`";
            return Err(RpcError::new(RpcError::INVALID_PARAMS, m));
        }
        // GNOME-style terminals paste the mouse selection with Shift+Insert.
        let primary = cfg.keys == crate::config::PasteKeys::ShiftInsert && self.wl.as_ref().is_some_and(|w| w.supports_primary);
        let target = if primary { Target::Both } else { Target::Clipboard };
        match file {
            Some(format) => drop(self.activate_file(id, format, target).await?),
            None => drop(self.activate(id, target, plain).await?),
        }
        let only_copied = |reason: String| Ok(PasteResult { pasted: false, reason: Some(reason) });
        let several_lines = async || {
            if !is_hidden_id(id) {
                let entry = self.entry(id).await?;
                if !entry.summary.locked {
                    return Ok(entry.text.is_some_and(|t| t.trim_end().contains('\n')));
                }
            }
            self.locked_lines(id).await
        };
        if !cfg.multiline && file.is_none() && several_lines().await? {
            return only_copied("it has several lines".into());
        }
        let mut keyboard = match keyboard().await {
            Ok(k) => k,
            Err(e) => return only_copied(e),
        };
        tokio::time::sleep(Duration::from_millis(cfg.delay_ms.min(2000))).await;
        match tokio::task::spawn_blocking(move || keyboard.chord(cfg.keys.codes())).await.map_err(internal)? {
            Ok(()) => Ok(PasteResult { pasted: true, reason: None }),
            Err(e) => only_copied(e.to_string()),
        }
    }

    /// A stored entry as scripts see it.
    fn stored_entry(&self, e: Entry) -> yankit_lua::Entry {
        let (id, mimes, store) = (e.summary.id, e.mimes.clone(), Arc::clone(&self.store));
        let data = yankit_lua::Data::new(move |want| {
            let Some(mime) = yankit_lua::find_mime(&mimes, want) else { return Ok(None) };
            // The script's clock is running: do not wait out a long import.
            let started = std::time::Instant::now();
            let store = loop {
                match store.try_lock() {
                    Ok(s) => break s,
                    Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                    Err(_) if started.elapsed() > Duration::from_millis(300) => return Err("the history is busy".into()),
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            };
            match &*store {
                Slot::Open(s) => s.load(id, mime).map_err(|e| e.to_string()),
                Slot::Locked(_) => Err(locked().message),
            }
        });
        yankit_lua::Entry { data, ..stored_entry(e) }
    }
}

fn stored_entry(e: Entry) -> yankit_lua::Entry {
    yankit_lua::Entry {
        id: Some(e.summary.id),
        kind: e.summary.kind,
        text: e.text,
        mimes: e.mimes,
        source_url: e.summary.source_url,
        created_at: e.summary.created_at,
        pinned: e.summary.pinned,
        tags: e.summary.tags,
        note: e.summary.note,
        data: Default::default(),
    }
}

/// A capture about to be stored, as scripts see it.
fn script_entry(e: &yankit_store::NewEntry, reps: &Arc<Vec<(String, Vec<u8>)>>) -> yankit_lua::Entry {
    let mimes: Vec<String> = reps.iter().map(|(m, _)| m.clone()).collect();
    let (known, reps) = (mimes.clone(), Arc::downgrade(reps));
    let data = yankit_lua::Data::new(move |want| {
        let reps = reps.upgrade().ok_or("in capture hooks, e:get only works until the hook returns")?;
        let mime = yankit_lua::find_mime(&known, want);
        Ok(mime.and_then(|m| reps.iter().find(|(r, _)| r == m)).map(|(_, d)| d.clone()))
    });
    yankit_lua::Entry {
        id: None,
        kind: e.kind,
        text: (e.kind != Kind::Image).then(|| e.search_text.clone()),
        mimes,
        source_url: e.source_url.clone(),
        created_at: now_ms(),
        pinned: false,
        tags: Vec::new(),
        note: None,
        data,
    }
}

/// A capture made up by yankit itself (edits, action output, imports).
pub(crate) fn synthetic_capture(reps: Vec<(String, Vec<u8>)>) -> Capture {
    Capture {
        selection: Selection::Clipboard,
        offered: reps.iter().map(|(m, _)| m.clone()).collect(),
        reps: to_reps(reps),
        skipped: Vec::new(),
        read_time: Duration::ZERO,
    }
}

fn file_uri(path: &std::path::Path) -> String {
    format!("file://{}", ingest::percent_encode(&path.to_string_lossy()))
}

fn has_html(e: &Entry) -> bool {
    e.mimes.iter().any(|m| m == "text/html")
}

fn unique(ids: Vec<i64>) -> Vec<i64> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().filter(|id| seen.insert(*id)).collect()
}

/// An entry and its text without formatting: `None` for images.
fn text_of(s: &Store, id: i64) -> yankit_store::Result<Option<(EntrySummary, Option<String>)>> {
    let Some(e) = s.get(id)? else { return Ok(None) };
    let load = |mime| Ok::<_, yankit_store::Error>(s.load(id, mime)?.map(|d| String::from_utf8_lossy(&d).into_owned()));
    let text = if e.summary.kind == Kind::Image {
        None
    } else if e.text.is_some() {
        e.text
    } else if let Some(uris) = load("text/uri-list")? {
        let lines = uris.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        let paths: Vec<String> =
            lines.map(|l| l.strip_prefix("file://").map_or_else(|| l.to_owned(), ingest::percent_decode)).collect();
        Some(paths.join("\n"))
    } else {
        load("text/html")?.map(|h| crate::html::to_text(&h))
    };
    Ok(Some((e.summary, text.filter(|t| !t.is_empty()))))
}

pub(crate) fn to_reps(reps: Vec<(String, Vec<u8>)>) -> Vec<Representation> {
    reps.into_iter().map(|(mime, data)| Representation { mime, data }).collect()
}

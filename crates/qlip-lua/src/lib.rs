//! Lua scripting engine: capture hooks and actions (DESIGN.md §8).
//!
//! Every script has its own Lua state with its own memory limit; all of them
//! live on one worker thread. Calls are bounded twice:
//!
//! - an instruction hook stops Lua code that exceeds its time budget;
//! - Lua cannot interrupt a slow C function (a pathological pattern in
//!   `string.find`), nor code that catches the budget error in a loop. A
//!   script that is still running after [`HANG`] is disabled and the worker is
//!   replaced, so scripts can never stall capture for long.

mod api;
mod script;
mod util;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use qlip_proto::{ActionInfo, Kind, ScriptInfo};
use tokio::sync::oneshot;

use script::Script;

/// Time budget of one capture hook.
pub const CAPTURE_BUDGET: Duration = Duration::from_millis(50);
/// Time budget of an action's `match` function.
pub const MATCH_BUDGET: Duration = Duration::from_millis(50);
/// Time budget of loading a script, and of running an action.
pub const RUN_BUDGET: Duration = Duration::from_millis(500);
/// A script still running after this is abandoned with its worker thread.
pub const HANG: Duration = Duration::from_millis(1500);
/// Memory limit of each script.
pub const MEMORY_LIMIT: usize = 64 << 20;
/// Capture hooks are turned off after this many failures in a row.
pub const MAX_STRIKES: u32 = 3;

/// What scripts see of an entry.
#[derive(Debug, Clone)]
pub struct Entry {
    /// `None` in capture hooks: the entry is not stored yet.
    pub id: Option<i64>,
    pub kind: Kind,
    pub text: Option<String>,
    pub mimes: Vec<String>,
    pub source_url: Option<String>,
    pub created_at: i64,
    pub pinned: bool,
}

/// What the capture hooks decided.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Keep,
    Drop,
    /// Store this text instead.
    Replace(String),
}

enum Job {
    Capture(Arc<Entry>, oneshot::Sender<Verdict>),
    Actions(Arc<Entry>, oneshot::Sender<Vec<ActionInfo>>),
    /// Run an action by ID; the reply is the text it copied, if any.
    Run(String, Arc<Entry>, oneshot::Sender<Result<Option<String>, String>>),
}

/// What a worker is doing, shared with the watchdog.
#[derive(Default)]
struct Watch {
    /// The script being executed, and since when.
    current: Mutex<Option<(String, Instant)>>,
    /// The worker was replaced: nobody waits for it any more.
    abandoned: AtomicBool,
}
type Running = Arc<Watch>;
type Status = Arc<RwLock<Vec<ScriptInfo>>>;

#[derive(Clone)]
struct Worker {
    generation: u64,
    tx: mpsc::Sender<Job>,
    running: Running,
    status: Status,
}

struct State {
    worker: Worker,
    /// Scripts that hung since the last load: name → reason.
    hung: BTreeMap<String, String>,
}

/// The loaded scripts of one directory. Dropping it stops the worker.
pub struct Engine {
    dir: PathBuf,
    state: Mutex<State>,
}

impl Engine {
    /// Load `dir/*.lua` in name order. Returns at once: loading happens on
    /// the worker, and calls made meanwhile wait for it.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let worker = spawn(0, &dir, &BTreeMap::new());
        Self { dir, state: Mutex::new(State { worker, hung: BTreeMap::new() }) }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Pass a new capture through every script's hooks.
    pub async fn capture(&self, e: Entry) -> Verdict {
        let e = Arc::new(e);
        self.call(|tx| Job::Capture(Arc::clone(&e), tx)).await.unwrap_or(Verdict::Keep)
    }

    /// The scripts' actions that apply to `e`.
    pub async fn actions(&self, e: Entry) -> Vec<ActionInfo> {
        let e = Arc::new(e);
        self.call(|tx| Job::Actions(Arc::clone(&e), tx)).await.unwrap_or_default()
    }

    /// Run action `id` on `e`; returns the text it put on the clipboard.
    pub async fn run(&self, id: &str, e: Entry) -> Result<Option<String>, String> {
        let e = Arc::new(e);
        self.call(|tx| Job::Run(id.to_owned(), Arc::clone(&e), tx))
            .await
            .unwrap_or_else(|| Err("the script engine stopped".into()))
    }

    /// Every script in the directory, with its error if it failed.
    pub async fn status(&self) -> Vec<ScriptInfo> {
        // An empty job waits until loading is done.
        let _ = self.actions(Entry::empty()).await;
        let state = self.state.lock().unwrap();
        let mut list = state.worker.status.read().unwrap().clone();
        list.extend(state.hung.iter().map(|(name, why)| ScriptInfo {
            name: name.clone(),
            error: Some(why.clone()),
            ..Default::default()
        }));
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// Send a job and wait for its reply. If a script hangs meanwhile, it is
    /// disabled and the job starts over on a new worker without it.
    async fn call<T>(&self, job: impl Fn(oneshot::Sender<T>) -> Job) -> Option<T> {
        loop {
            let worker = self.state.lock().unwrap().worker.clone();
            let (tx, mut rx) = oneshot::channel();
            worker.tx.send(job(tx)).ok()?;
            loop {
                match tokio::time::timeout(Duration::from_millis(100), &mut rx).await {
                    Ok(reply) => return reply.ok(),
                    Err(_) if self.replace_if_hung(&worker) => break,
                    Err(_) => {}
                }
            }
        }
    }

    /// Whether `seen` is no longer the worker to wait for.
    fn replace_if_hung(&self, seen: &Worker) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.worker.generation != seen.generation {
            return true; // another caller replaced it
        }
        let hung = match &*seen.running.current.lock().unwrap() {
            Some((name, since)) if since.elapsed() >= HANG => name.clone(),
            _ => return false,
        };
        tracing::error!(script = %hung, "script does not stop; disabled until scripts are reloaded");
        seen.running.abandoned.store(true, Ordering::Relaxed);
        state.hung.insert(hung, "disabled: it did not stop when its time was up".into());
        state.worker = spawn(seen.generation + 1, &self.dir, &state.hung);
        true
    }
}

impl Entry {
    fn empty() -> Self {
        Self {
            id: None,
            kind: Kind::Other,
            text: None,
            mimes: Vec::new(),
            source_url: None,
            created_at: 0,
            pinned: false,
        }
    }
}

fn spawn(generation: u64, dir: &Path, skip: &BTreeMap<String, String>) -> Worker {
    let (tx, rx) = mpsc::channel();
    let worker = Worker { generation, tx, running: Running::default(), status: Status::default() };
    let (running, status) = (Arc::clone(&worker.running), Arc::clone(&worker.status));
    let (dir, skip) = (dir.to_owned(), skip.keys().cloned().collect::<Vec<_>>());
    let spawned = std::thread::Builder::new().name("qlip-lua".into()).spawn(move || work(&dir, &skip, rx, running, status));
    if let Err(e) = spawned {
        // The receiver is gone, so every call returns its default.
        tracing::error!("cannot start the script thread: {e}");
    }
    worker
}

/// `*.lua` files in name order; a missing directory has none.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "lua") && p.is_file())
        .collect();
    out.sort();
    out
}

fn work(dir: &Path, skip: &[String], rx: mpsc::Receiver<Job>, running: Running, status: Status) {
    let mut scripts = Vec::new();
    for path in files(dir) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !skip.contains(&name) {
            scripts.push(Script::load(name, &path, Arc::clone(&running)));
        }
    }
    let publish = |scripts: &[Script]| *status.write().unwrap() = scripts.iter().map(Script::info).collect();
    publish(&scripts);

    while let Ok(job) = rx.recv() {
        match job {
            Job::Capture(e, reply) => {
                let mut verdict = Verdict::Keep;
                let mut entry = Entry::clone(&e);
                for s in &mut scripts {
                    match s.capture(&entry) {
                        Verdict::Keep => {}
                        Verdict::Drop => {
                            verdict = Verdict::Drop;
                            break;
                        }
                        Verdict::Replace(text) => {
                            entry.text = Some(text.clone());
                            verdict = Verdict::Replace(text);
                        }
                    }
                }
                publish(&scripts);
                let _ = reply.send(verdict);
            }
            Job::Actions(e, reply) => {
                let _ = reply.send(scripts.iter().flat_map(|s| s.actions(&e)).collect());
            }
            Job::Run(id, e, reply) => {
                let result = scripts
                    .iter()
                    .find_map(|s| s.run(&id, &e))
                    .unwrap_or_else(|| Err(format!("no script action {id:?}")));
                let _ = reply.send(result);
            }
        }
    }
}

#[cfg(test)]
mod tests;

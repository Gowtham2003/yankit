//! Lua scripting engine: hooks, actions and timers (DESIGN.md §8).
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
mod files;
mod host;
mod kv;
mod script;
mod util;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use qlip_proto::{ActionInfo, Kind, ScriptInfo};
use tokio::sync::oneshot;

pub use host::{Clip, Host, Reply, Request, Response};
use script::Script;

/// Time budget of one capture hook.
pub const CAPTURE_BUDGET: Duration = Duration::from_millis(50);
/// Time budget of an action's `match` function.
pub const MATCH_BUDGET: Duration = Duration::from_millis(50);
/// Time budget of loading a script, and of running an action, timer, event
/// handler or callback.
pub const RUN_BUDGET: Duration = Duration::from_millis(500);
/// A script still running after this is abandoned with its worker thread.
pub const HANG: Duration = Duration::from_millis(1500);
/// Memory limit of each script.
pub const MEMORY_LIMIT: usize = 64 << 20;
/// Capture hooks, and timers, are turned off after this many failures in a row.
pub const MAX_STRIKES: u32 = 3;

/// Something a script may only do if the user allows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    /// `qlip.spawn`
    Exec,
    /// `qlip.http`
    Net,
    /// `qlip.fs`
    Fs,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Exec => "exec",
            Capability::Net => "net",
            Capability::Fs => "fs",
        }
    }
}

/// Where scripts are, and what they may do.
#[derive(Clone)]
pub struct Options {
    /// Load `dir/*.lua`.
    pub dir: PathBuf,
    /// Where `qlip.store` keeps its files.
    pub data_dir: Option<PathBuf>,
    /// By file name; scripts that are not listed have none.
    pub capabilities: BTreeMap<String, Vec<Capability>>,
    pub host: Host,
}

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
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub data: Data,
}

/// Loads an entry's data by MIME type when a script asks for it (`e:get`).
/// Called on the script thread, so it must answer quickly.
#[derive(Clone, Default)]
pub struct Data(Option<Arc<LoadData>>);

type LoadData = dyn Fn(&str) -> Result<Option<Vec<u8>>, String> + Send + Sync;

impl Data {
    pub fn new(load: impl Fn(&str) -> Result<Option<Vec<u8>>, String> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(load)))
    }

    fn load(&self, mime: &str) -> Result<Option<Vec<u8>>, String> {
        self.0.as_ref().map_or(Ok(None), |f| f(mime))
    }
}

impl std::fmt::Debug for Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Data")
    }
}

/// The one of `mimes` that `e:get(want)` means: the same type, ignoring
/// parameters such as the charset; `image/*` is any image.
pub fn find_mime<'a>(mimes: &'a [String], want: &str) -> Option<&'a String> {
    let base = |m: &str| m.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let wanted = base(want);
    mimes.iter().find(|m| *m == want).or_else(|| {
        mimes.iter().find(|m| match wanted.strip_suffix('*') {
            Some(group) => group.ends_with('/') && base(m).starts_with(group),
            None => base(m) == wanted,
        })
    })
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
    Capture(Arc<Entry>, oneshot::Sender<(Verdict, Vec<String>)>),
    Actions(Arc<Entry>, oneshot::Sender<Vec<ActionInfo>>),
    /// Run an action by ID; the reply is what it copied, if any.
    Run(String, Arc<Entry>, oneshot::Sender<Result<Option<Clip>, String>>),
    /// An entry was copied from the history.
    Activate(Arc<Entry>),
    /// The answer to a script's request `id`.
    Done { script: String, id: u64, result: Result<Response, String> },
    /// The worker is not needed any more. (It holds a sender itself, so the
    /// channel never closes.)
    Stop,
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
    options: Options,
    state: Mutex<State>,
}

impl Engine {
    /// Load the scripts in name order. Returns at once: loading happens on
    /// the worker, and calls made meanwhile wait for it.
    pub fn new(options: Options) -> Self {
        let worker = spawn(0, &options, &BTreeMap::new());
        Self { options, state: Mutex::new(State { worker, hung: BTreeMap::new() }) }
    }

    pub fn dir(&self) -> &Path {
        &self.options.dir
    }

    /// Pass a new capture through every script's hooks.
    /// Also returns the tags the hooks added.
    pub async fn capture(&self, e: Entry) -> (Verdict, Vec<String>) {
        let e = Arc::new(e);
        self.call(|tx| Job::Capture(Arc::clone(&e), tx)).await.unwrap_or((Verdict::Keep, Vec::new()))
    }

    /// The scripts' actions that apply to `e`.
    pub async fn actions(&self, e: Entry) -> Vec<ActionInfo> {
        let e = Arc::new(e);
        self.call(|tx| Job::Actions(Arc::clone(&e), tx)).await.unwrap_or_default()
    }

    /// Run action `id` on `e`; returns what it copied.
    pub async fn run(&self, id: &str, e: Entry) -> Result<Option<Clip>, String> {
        let e = Arc::new(e);
        self.call(|tx| Job::Run(id.to_owned(), Arc::clone(&e), tx))
            .await
            .unwrap_or_else(|| Err("the script engine stopped".into()))
    }

    /// Tell scripts that `e` was copied from the history. Does not wait.
    pub fn activated(&self, e: Entry) {
        let _ = self.state.lock().unwrap().worker.tx.send(Job::Activate(Arc::new(e)));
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
        let _ = seen.tx.send(Job::Stop);
        const WHY: &str = "disabled: it did not stop when its time was up";
        script_error(&self.options.host, &hung, WHY);
        state.hung.insert(hung, WHY.into());
        state.worker = spawn(seen.generation + 1, &self.options, &state.hung);
        true
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|p| p.into_inner());
        let _ = state.worker.tx.send(Job::Stop);
    }
}

/// Tell the user about a script that was turned off.
fn script_error(host: &Host, script: &str, error: &str) {
    host(Request::Notify { title: format!("qlip: {script}"), body: error.to_owned() });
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
            pinned: false, tags: Vec::new(), note: None, data: Data::default(),
        }
    }
}

fn spawn(generation: u64, options: &Options, skip: &BTreeMap<String, String>) -> Worker {
    let (tx, rx) = mpsc::channel();
    let worker = Worker { generation, tx: tx.clone(), running: Running::default(), status: Status::default() };
    let (running, status) = (Arc::clone(&worker.running), Arc::clone(&worker.status));
    let (options, skip) = (options.clone(), skip.keys().cloned().collect::<Vec<_>>());
    let spawned = std::thread::Builder::new().name("qlip-lua".into()).spawn(move || work(&options, &skip, tx, rx, running, status));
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

fn work(
    options: &Options,
    skip: &[String],
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Job>,
    running: Running,
    status: Status,
) {
    let mut scripts = Vec::new();
    for path in files(&options.dir) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !skip.contains(&name) {
            scripts.push(Script::load(name, &path, options, tx.clone(), Arc::clone(&running)));
        }
    }
    let publish = |scripts: &[Script]| {
        let new: Vec<_> = scripts.iter().map(Script::info).collect();
        let changed = *status.read().unwrap() != new;
        if changed {
            *status.write().unwrap() = new;
            (options.host)(Request::StatusChanged);
        }
    };
    *status.write().unwrap() = scripts.iter().map(Script::info).collect();
    (options.host)(Request::StatusChanged); // even if there are none (any more)
    for s in &scripts {
        s.started();
    }

    loop {
        let job = match scripts.iter().filter_map(Script::next_timer).min() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        if running.abandoned.load(Ordering::Relaxed) {
            return;
        }
        // Also when jobs keep coming: they must not starve the timers.
        let now = Instant::now();
        if scripts.iter().filter_map(Script::next_timer).any(|at| at <= now) {
            for s in &mut scripts {
                s.run_timers(now);
            }
            publish(&scripts);
        }
        let job = match job {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        match job {
            Job::Stop => return,
            Job::Activate(e) => {
                for s in &scripts {
                    s.activated(&e);
                }
            }
            Job::Done { script, id, result } => {
                if let Some(s) = scripts.iter().find(|s| s.name() == script) {
                    s.done(id, result);
                }
            }
            Job::Capture(e, reply) => {
                let mut entry = Entry::clone(&e);
                let keep = scripts.iter_mut().all(|s| s.capture(&mut entry));
                publish(&scripts);
                let verdict = match entry.text {
                    _ if !keep => Verdict::Drop,
                    Some(t) if e.text.as_ref() != Some(&t) => Verdict::Replace(t),
                    _ => Verdict::Keep,
                };
                let _ = reply.send((verdict, entry.tags));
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

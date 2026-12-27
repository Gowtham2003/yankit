//! One loaded script: its Lua state, hooks, actions and failures.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use yankit_proto::{ActionInfo, Kind, ScriptInfo};
use regex::Regex;

use crate::files::Files;
use crate::host::{Clip, Host, Reply, Request, Response};
use crate::kv::Kv;
use crate::{
    CAPTURE_BUDGET, Capability, Entry, Job, MATCH_BUDGET, MAX_STRIKES, MEMORY_LIMIT, Options, RUN_BUDGET, Running,
    api, script_error,
};

/// Requests of one script that may be unanswered at a time.
const MAX_PENDING: usize = 16;
/// Notifications a script may show per minute.
const MAX_NOTIFICATIONS: u32 = 10;

/// What the script is doing, which decides what it may do.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Idle,
    /// Hooks, actions and timers can only be added now.
    Loading,
    /// A capture hook or `match`: only looks at an entry.
    Looking,
    /// An action: what it copies is the action's result.
    Action,
    /// A timer, event handler or callback.
    Background,
}

/// What the script registered and asked for; shared with its `yankit` functions.
pub(crate) struct Registry {
    pub script: String,
    pub capabilities: Vec<Capability>,
    pub host: Host,
    tx: mpsc::Sender<Job>,
    pub mode: Cell<Mode>,
    pub startup: RefCell<Vec<Function>>,
    pub activate: RefCell<Vec<Function>>,
    pub timers: RefCell<Vec<Timer>>,
    pub store: RefCell<Kv>,
    pub files: Files,
    /// Callbacks waiting for an answer.
    pending: RefCell<HashMap<u64, Function>>,
    next_id: Cell<u64>,
    /// Start of the current minute, and notifications shown in it.
    notified: Cell<Option<(Instant, u32)>>,
    pub capture: RefCell<Vec<Function>>,
    pub actions: RefCell<Vec<Action>>,
    /// What the running action copied.
    pub clipboard: RefCell<Option<Clip>>,
}

impl Registry {
    /// Remember `callback` for the answer to a request.
    pub fn expect(&self, callback: Function) -> Result<Reply, String> {
        let mut pending = self.pending.borrow_mut();
        if pending.len() >= MAX_PENDING {
            return Err(format!("{MAX_PENDING} requests are still waiting for an answer"));
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        pending.insert(id, callback);
        Ok(Reply { tx: self.tx.clone(), script: self.script.clone(), id, sent: false })
    }

    /// Show a notification, unless the script shows too many.
    pub fn notify(&self, title: String, body: String) {
        let (since, count) = match self.notified.get() {
            Some((at, n)) if at.elapsed() < Duration::from_secs(60) => (at, n + 1),
            _ => (Instant::now(), 1),
        };
        self.notified.set(Some((since, count)));
        if count <= MAX_NOTIFICATIONS {
            (self.host)(Request::Notify { title, body });
        } else {
            tracing::warn!(script = %self.script, "too many notifications; not shown: {title}");
        }
    }

    /// Forget everything a script that failed to load registered.
    fn clear(&self) {
        self.capture.borrow_mut().clear();
        self.actions.borrow_mut().clear();
        self.startup.borrow_mut().clear();
        self.activate.borrow_mut().clear();
        self.timers.borrow_mut().clear();
        self.pending.borrow_mut().clear();
    }
}

pub(crate) struct Timer {
    pub every: Duration,
    pub next: Instant,
    pub run: Function,
    pub strikes: u32,
}

pub(crate) struct Action {
    pub name: String,
    pub kinds: Vec<Kind>,
    pub matcher: Matcher,
    pub run: Function,
}

pub(crate) enum Matcher {
    /// Any text, or any entry of the listed kinds.
    Any,
    Regex(Regex),
    Function(Function),
}

pub(crate) struct Script {
    name: String,
    /// `None` if the script could not be loaded.
    lua: Option<Lua>,
    registry: Rc<Registry>,
    deadline: Rc<Cell<Instant>>,
    running: Running,
    strikes: u32,
    error: Option<String>,
}

impl Script {
    pub fn load(name: String, path: &Path, options: &Options, tx: mpsc::Sender<Job>, running: Running) -> Self {
        let registry = Rc::new(Registry {
            script: name.clone(),
            capabilities: options.capabilities.get(&name).cloned().unwrap_or_default(),
            host: options.host.clone(),
            tx,
            mode: Cell::default(),
            startup: RefCell::default(),
            activate: RefCell::default(),
            timers: RefCell::default(),
            store: RefCell::new(Kv::new(options.data_dir.as_deref(), &name)),
            files: Files::new(options.data_dir.as_deref(), &name),
            pending: RefCell::default(),
            next_id: Cell::new(0),
            notified: Cell::new(None),
            capture: RefCell::default(),
            actions: RefCell::default(),
            clipboard: RefCell::default(),
        });
        let mut s = Self {
            name,
            lua: None,
            registry,
            deadline: Rc::new(Cell::new(Instant::now())),
            running,
            strikes: 0,
            error: None,
        };
        match s.start(path) {
            Ok(lua) => {
                s.lua = Some(lua);
                tracing::info!(script = %s.name, "script loaded");
            }
            Err(e) => {
                tracing::error!(script = %s.name, "script not loaded: {e}");
                s.registry.clear(); // nothing half-registered
                script_error(&s.registry.host, &s.name, &e);
                s.error = Some(e);
            }
        }
        s
    }

    fn start(&self, path: &Path) -> Result<Lua, String> {
        let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        // No io, os, package or debug.
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH | StdLib::COROUTINE;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(|e| short(&e))?;
        lua.set_memory_limit(MEMORY_LIMIT).map_err(|e| short(&e))?;
        let deadline = Rc::clone(&self.deadline);
        let running = Rc::new((Arc::clone(&self.running), Cell::new(0u32)));
        // Often enough that built-ins like string.rep, which count as one
        // instruction each, cannot add up to much between two checks.
        lua.set_global_hook(HookTriggers::new().every_nth_instruction(100), move |_, _| {
            if Instant::now() > deadline.get() {
                let (watch, ignored) = &*running;
                if watch.abandoned.load(Ordering::Relaxed) {
                    // The error normally ends the script and then this thread.
                    // One that keeps catching it is put to sleep for good:
                    // a thread cannot be killed, but it need not use the CPU.
                    ignored.set(ignored.get() + 1);
                    while ignored.get() > 100 {
                        std::thread::park();
                    }
                }
                return Err(mlua::Error::runtime("out of time"));
            }
            Ok(VmState::Continue)
        })
        .map_err(|e| short(&e))?;
        api::install(&lua, &self.registry).map_err(|e| short(&e))?;

        let chunk = lua.load(source).set_name(format!("@{}", self.name)).set_mode(mlua::chunk::ChunkMode::Text);
        self.limited(Mode::Loading, RUN_BUDGET, || chunk.exec()).map_err(|e| short(&e))?;
        Ok(lua)
    }

    /// Run Lua code within `budget`, visible to the engine's watchdog.
    fn limited<T>(&self, mode: Mode, budget: Duration, f: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
        let start = Instant::now();
        self.registry.mode.set(mode);
        self.deadline.set(start + budget);
        *self.running.current.lock().unwrap() = Some((self.name.clone(), start));
        let result = f();
        if let (Err(_), Some(lua)) = (&result, &self.lua) {
            // Free what the failed call left: a script at its memory limit
            // could not run anything again.
            let _ = lua.gc_collect();
        }
        self.registry.mode.set(Mode::Idle);
        if let Err(e) = self.registry.store.borrow_mut().flush() {
            tracing::error!(script = %self.name, "{e}");
        }
        *self.running.current.lock().unwrap() = None;
        result
    }

    /// Run a function that nobody waits for.
    fn background(&self, what: &str, f: &Function, args: impl mlua::IntoLuaMulti) -> Result<(), String> {
        let result = self.limited(Mode::Background, RUN_BUDGET, || f.call::<()>(args)).map_err(|e| short(&e));
        if let Err(e) = &result {
            tracing::warn!(script = %self.name, "{what} failed: {e}");
        }
        result
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// All scripts are loaded.
    pub fn started(&self) {
        let handlers = std::mem::take(&mut *self.registry.startup.borrow_mut());
        for f in &handlers {
            let _ = self.background("startup handler", f, ());
        }
    }

    pub fn activated(&self, e: &Entry) {
        let Some(lua) = &self.lua else { return };
        let handlers = self.registry.activate.borrow().clone();
        for f in &handlers {
            match api::entry(lua, e) {
                Ok(t) => drop(self.background("activate handler", f, t)),
                Err(e) => tracing::warn!(script = %self.name, "{}", short(&e)),
            }
        }
    }

    pub fn next_timer(&self) -> Option<Instant> {
        self.registry.timers.borrow().iter().map(|t| t.next).min()
    }

    /// Run the timers that are due at `now`.
    pub fn run_timers(&mut self, now: Instant) {
        // Taken out while they run; none can be added after loading.
        let mut timers = std::mem::take(&mut *self.registry.timers.borrow_mut());
        timers.retain_mut(|t| {
            if t.next > now {
                return true;
            }
            let result = self.background("timer", &t.run, ());
            t.next = Instant::now() + t.every;
            match result {
                Ok(()) => t.strikes = 0,
                Err(e) => {
                    t.strikes += 1;
                    if t.strikes >= MAX_STRIKES {
                        self.turned_off("a timer was", &e);
                        return false;
                    }
                }
            }
            true
        });
        *self.registry.timers.borrow_mut() = timers;
    }

    /// Something of this script was turned off until scripts are reloaded.
    fn turned_off(&mut self, what: &str, why: &str) {
        let error = format!("{what} turned off after {MAX_STRIKES} failures: {why}");
        tracing::error!(script = %self.name, "{error}");
        script_error(&self.registry.host, &self.name, &error);
        self.error = Some(error);
    }

    /// Call the callback of request `id`: `callback(response, error)`.
    pub fn done(&self, id: u64, result: Result<Response, String>) {
        let (Some(lua), Some(f)) = (&self.lua, self.registry.pending.borrow_mut().remove(&id)) else { return };
        match api::response(lua, result) {
            Ok(args) => drop(self.background("callback", &f, args)),
            Err(e) => tracing::warn!(script = %self.name, "callback not called: {}", short(&e)),
        }
    }

    pub fn info(&self) -> ScriptInfo {
        ScriptInfo {
            name: self.name.clone(),
            error: self.error.clone(),
            capture_hooks: self.registry.capture.borrow().len() as u32,
            actions: self.registry.actions.borrow().iter().map(|a| a.name.clone()).collect(),
            timers: self.registry.timers.borrow().len() as u32,
            capabilities: self.registry.capabilities.iter().map(|c| c.as_str().to_owned()).collect(),
        }
    }

    /// Run the capture hooks in order. A failing hook is skipped for this
    /// entry; too many failures in a row turn this script's hooks off.
    pub fn capture(&mut self, e: &mut Entry) -> bool {
        let Some(lua) = self.lua.clone() else { return true };
        let hooks = self.registry.capture.borrow().clone();
        let mut failed = None;
        for hook in &hooks {
            match self.limited(Mode::Looking, CAPTURE_BUDGET, || call_capture(&lua, hook, e)) {
                Ok(Some((text, tags))) => (e.text, e.tags) = (text, tags),
                Ok(None) => {
                    self.strikes = 0;
                    return false;
                }
                Err(err) => failed = Some(short(&err)),
            }
        }
        match failed {
            None => self.strikes = 0,
            Some(err) => {
                self.strikes += 1;
                tracing::warn!(script = %self.name, strikes = self.strikes, "capture hook failed: {err}");
                if self.strikes >= MAX_STRIKES {
                    self.registry.capture.borrow_mut().clear();
                    self.turned_off("capture hooks", &err);
                }
            }
        }
        true
    }

    fn action_id(&self, a: &Action) -> String {
        format!("lua:{}:{}", self.name, a.name)
    }

    pub fn actions(&self, e: &Entry) -> Vec<ActionInfo> {
        let actions = self.registry.actions.borrow();
        actions
            .iter()
            .filter(|a| self.applies(a, e))
            .map(|a| ActionInfo { id: self.action_id(a), name: a.name.clone() })
            .collect()
    }

    fn applies(&self, a: &Action, e: &Entry) -> bool {
        let Some(lua) = &self.lua else { return false };
        if !a.kinds.is_empty() && !a.kinds.contains(&e.kind) {
            return false;
        }
        match &a.matcher {
            Matcher::Any => e.text.is_some() || !a.kinds.is_empty(),
            Matcher::Regex(r) => e.text.as_deref().is_some_and(|t| r.is_match(t)),
            // Without `kinds`, functions are only asked about text, so
            // `e.text:match(…)` is safe to write.
            Matcher::Function(_) if e.text.is_none() && a.kinds.is_empty() => false,
            Matcher::Function(f) => {
                let result = self.limited(Mode::Looking, MATCH_BUDGET, || f.call::<Value>(api::entry(lua, e)?));
                match result {
                    Ok(v) => !matches!(v, Value::Nil | Value::Boolean(false)),
                    Err(err) => {
                        tracing::warn!(script = %self.name, action = %a.name, "match failed: {}", short(&err));
                        false
                    }
                }
            }
        }
    }

    /// Run action `id`, if it is this script's.
    pub fn run(&self, id: &str, e: &Entry) -> Option<Result<Option<Clip>, String>> {
        let lua = self.lua.as_ref()?;
        let actions = self.registry.actions.borrow();
        let a = actions.iter().find(|a| self.action_id(a) == id)?;
        if !self.applies(a, e) {
            return Some(Err(format!("{:?} does not apply to this entry", a.name)));
        }
        *self.registry.clipboard.borrow_mut() = None;
        let result = self.limited(Mode::Action, RUN_BUDGET, || a.run.call::<()>(api::entry(lua, e)?));
        let copied = self.registry.clipboard.borrow_mut().take();
        Some(result.map(|()| copied).map_err(|e| short(&e)))
    }
}

/// The entry's text and tags after `hook`, or `None` to drop it.
fn call_capture(lua: &Lua, hook: &Function, e: &Entry) -> mlua::Result<Option<(Option<String>, Vec<String>)>> {
    let table = api::entry(lua, e)?;
    let returned: Value = hook.call(&table)?;
    let changed: Table = match returned {
        Value::Nil => table, // changes to `e` count without `return e` too
        Value::Table(t) => t,
        v if api::is_drop(&v) => return Ok(None),
        v => {
            return Err(mlua::Error::runtime(format!(
                "a capture hook must return the entry, yankit.DROP or nothing, not a {}",
                v.type_name()
            )));
        }
    };
    let text = changed.raw_get::<Option<String>>("text")?.or_else(|| e.text.clone());
    if text != e.text && matches!(e.kind, Kind::Image | Kind::Files) {
        return Err(mlua::Error::runtime(format!("the text of {} entries cannot be changed", e.kind.as_str())));
    }
    let tags = match changed.raw_get::<Option<Vec<String>>>("tags")? {
        Some(list) => list.iter().map(|t| api::tag_name(t)).collect::<mlua::Result<_>>()?,
        None => e.tags.clone(),
    };
    Ok(Some((text, tags)))
}

/// A Lua error without its traceback.
fn short(e: &mlua::Error) -> String {
    match e {
        mlua::Error::CallbackError { cause, .. } => short(cause),
        e => {
            let text = e.to_string();
            let text = text.split("\nstack traceback:").next().unwrap_or_default();
            text.strip_prefix("runtime error: ").unwrap_or(text).trim().to_owned()
        }
    }
}

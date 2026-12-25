//! One loaded script: its Lua state, hooks, actions and failures.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use qlip_proto::{ActionInfo, Kind, ScriptInfo};
use regex::Regex;

use crate::{CAPTURE_BUDGET, Entry, MATCH_BUDGET, MAX_STRIKES, MEMORY_LIMIT, RUN_BUDGET, Running, Verdict, api};

/// What the script registered, and what its calls produce.
#[derive(Default)]
pub(crate) struct Registry {
    /// Hooks and actions can only be added while the script loads.
    pub loading: Cell<bool>,
    pub capture: RefCell<Vec<Function>>,
    pub actions: RefCell<Vec<Action>>,
    /// Where `qlip.set_clipboard` writes; `None` outside a running action.
    pub clipboard: RefCell<Option<Option<String>>>,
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
    pub fn load(name: String, path: &Path, running: Running) -> Self {
        let mut s = Self {
            name,
            lua: None,
            registry: Rc::default(),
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
                s.registry = Rc::default(); // nothing half-registered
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
        api::install(&lua, &self.name, &self.registry).map_err(|e| short(&e))?;

        self.registry.loading.set(true);
        let chunk = lua.load(source).set_name(format!("@{}", self.name)).set_mode(mlua::chunk::ChunkMode::Text);
        let result = self.limited(RUN_BUDGET, || chunk.exec());
        self.registry.loading.set(false);
        result.map_err(|e| short(&e))?;
        Ok(lua)
    }

    /// Run Lua code within `budget`, visible to the engine's watchdog.
    fn limited<T>(&self, budget: Duration, f: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
        let start = Instant::now();
        self.deadline.set(start + budget);
        *self.running.current.lock().unwrap() = Some((self.name.clone(), start));
        let result = f();
        if let (Err(_), Some(lua)) = (&result, &self.lua) {
            // Free what the failed call left: a script at its memory limit
            // could not run anything again.
            let _ = lua.gc_collect();
        }
        *self.running.current.lock().unwrap() = None;
        result
    }

    pub fn info(&self) -> ScriptInfo {
        ScriptInfo {
            name: self.name.clone(),
            error: self.error.clone(),
            capture_hooks: self.registry.capture.borrow().len() as u32,
            actions: self.registry.actions.borrow().iter().map(|a| a.name.clone()).collect(),
        }
    }

    /// Run the capture hooks in order. A failing hook is skipped for this
    /// entry; too many failures in a row turn this script's hooks off.
    pub fn capture(&mut self, e: &Entry) -> Verdict {
        let Some(lua) = self.lua.clone() else { return Verdict::Keep };
        let hooks = self.registry.capture.borrow().clone();
        let mut text = e.text.clone();
        let mut failed = None;
        for hook in &hooks {
            let entry = Entry { text: text.clone(), ..e.clone() };
            match self.limited(CAPTURE_BUDGET, || call_capture(&lua, hook, &entry)) {
                Ok(Verdict::Keep) => {}
                Ok(Verdict::Drop) => {
                    self.strikes = 0;
                    return Verdict::Drop;
                }
                Ok(Verdict::Replace(new)) => text = Some(new),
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
                    self.error = Some(format!("capture hooks turned off after {MAX_STRIKES} failures: {err}"));
                    tracing::error!(script = %self.name, "capture hooks turned off until scripts are reloaded");
                }
            }
        }
        match text {
            Some(t) if e.text.as_ref() != Some(&t) => Verdict::Replace(t),
            _ => Verdict::Keep,
        }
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
                let result = self.limited(MATCH_BUDGET, || f.call::<Value>(api::entry(lua, e)?));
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
    pub fn run(&self, id: &str, e: &Entry) -> Option<Result<Option<String>, String>> {
        let lua = self.lua.as_ref()?;
        let actions = self.registry.actions.borrow();
        let a = actions.iter().find(|a| self.action_id(a) == id)?;
        if !self.applies(a, e) {
            return Some(Err(format!("{:?} does not apply to this entry", a.name)));
        }
        *self.registry.clipboard.borrow_mut() = Some(None);
        let result = self.limited(RUN_BUDGET, || a.run.call::<()>(api::entry(lua, e)?));
        let copied = self.registry.clipboard.borrow_mut().take().flatten();
        Some(result.map(|()| copied).map_err(|e| short(&e)))
    }
}

fn call_capture(lua: &Lua, hook: &Function, e: &Entry) -> mlua::Result<Verdict> {
    let table = api::entry(lua, e)?;
    let returned: Value = hook.call(&table)?;
    let changed: Table = match returned {
        Value::Nil => table, // changes to `e` count without `return e` too
        Value::Table(t) => t,
        v if api::is_drop(&v) => return Ok(Verdict::Drop),
        v => {
            return Err(mlua::Error::runtime(format!(
                "a capture hook must return the entry, qlip.DROP or nothing, not a {}",
                v.type_name()
            )));
        }
    };
    let text: Option<String> = changed.raw_get("text")?;
    Ok(match text {
        Some(t) if e.text.as_ref() != Some(&t) => {
            if matches!(e.kind, Kind::Image | Kind::Files) {
                return Err(mlua::Error::runtime(format!("the text of {} entries cannot be changed", e.kind.as_str())));
            }
            Verdict::Replace(t)
        }
        _ => Verdict::Keep,
    })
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

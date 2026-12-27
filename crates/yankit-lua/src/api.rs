//! The `yankit` table and entry objects that scripts use.

use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{BString, Function, LightUserData, Lua, LuaSerdeExt, Table, Value};
use yankit_proto::Kind;

use crate::host::{Clip, Request, Response, TEXT};
use crate::script::{Action, Matcher, Mode, Registry, Timer};
use crate::{Capability, Entry};
use crate::util;

/// `yankit.DROP`: a unique value that cannot be confused with an entry.
static DROP: u8 = 0;

fn drop_value() -> LightUserData {
    LightUserData((&raw const DROP).cast_mut().cast())
}

pub(crate) fn is_drop(v: &Value) -> bool {
    matches!(v, Value::LightUserData(u) if *u == drop_value())
}

fn err<T>(msg: impl Into<String>) -> mlua::Result<T> {
    Err(mlua::Error::runtime(msg.into()))
}

pub(crate) fn install(lua: &Lua, registry: &Rc<Registry>) -> mlua::Result<()> {
    let script = registry.script.as_str();
    let g = lua.globals();
    // Loaders reach outside the script, or accept bytecode.
    for name in ["dofile", "loadfile", "load", "require", "collectgarbage"] {
        g.raw_set(name, Value::Nil)?;
    }
    g.get::<Table>("string")?.raw_set("dump", Value::Nil)?;

    let yankit = lua.create_table()?;
    yankit.set("DROP", drop_value())?;

    let reg = Rc::clone(registry);
    yankit.set(
        "on",
        lua.create_function(move |_, (event, f): (String, Function)| {
            loading(&reg, "yankit.on")?;
            match event.as_str() {
                "capture" => reg.capture.borrow_mut().push(f),
                "activate" => reg.activate.borrow_mut().push(f),
                "startup" => reg.startup.borrow_mut().push(f),
                other => return err(format!("unknown event {other:?} (capture, activate or startup)")),
            }
            Ok(())
        })?,
    )?;

    let reg = Rc::clone(registry);
    yankit.set(
        "every",
        lua.create_function(move |_, (seconds, run): (f64, Function)| {
            loading(&reg, "yankit.every")?;
            if !(1.0..=1e9).contains(&seconds) {
                return err("yankit.every: the interval must be at least 1 second");
            }
            let every = Duration::from_secs_f64(seconds);
            reg.timers.borrow_mut().push(Timer { every, next: Instant::now() + every, run, strikes: 0 });
            Ok(())
        })?,
    )?;

    let reg = Rc::clone(registry);
    yankit.set(
        "notify",
        lua.create_function(move |_, (title, body): (String, Option<String>)| {
            let clip = |s: String| s.chars().take(500).collect::<String>();
            reg.notify(clip(title), clip(body.unwrap_or_default()));
            Ok(())
        })?,
    )?;
    yankit.set("spawn", spawn(lua, registry)?)?;
    let http = lua.create_table()?;
    http.set("get", http_request(lua, registry, false)?)?;
    http.set("post", http_request(lua, registry, true)?)?;
    yankit.set("http", http)?;
    yankit.set("store", store(lua, registry)?)?;
    yankit.set("fs", fs(lua, registry)?)?;

    let reg = Rc::clone(registry);
    yankit.set(
        "action",
        lua.create_function(move |_, spec: Table| {
            loading(&reg, "yankit.action")?;
            let a = action(&spec)?;
            if reg.actions.borrow().iter().any(|x| x.name == a.name) {
                return err(format!("two actions are named {:?}", a.name));
            }
            reg.actions.borrow_mut().push(a);
            Ok(())
        })?,
    )?;

    let reg = Rc::clone(registry);
    yankit.set(
        "set_clipboard",
        lua.create_function(move |_, content: Value| {
            let clip = clip(content)?;
            match reg.mode.get() {
                Mode::Action => *reg.clipboard.borrow_mut() = Some(clip),
                Mode::Background => (reg.host)(Request::Copy(clip)),
                _ => return err("yankit.set_clipboard does not work in capture hooks, match functions or while loading"),
            }
            Ok(())
        })?,
    )?;

    let log = lua.create_table()?;
    for level in ["info", "warn", "error"] {
        log.set(level, logger(lua, script, level)?)?;
    }
    g.set("print", logger(lua, script, "info")?)?;
    yankit.set("log", log)?;
    yankit.set("json", json(lua)?)?;
    yankit.set("url", url(lua)?)?;
    g.set("yankit", yankit)?;

    // Methods of entries: e:looks_like("json").
    let methods = lua.create_table()?;
    methods.set(
        "looks_like",
        lua.create_function(|_, (e, what): (Table, String)| {
            let text: Option<String> = e.raw_get("text")?;
            let text = text.unwrap_or_default();
            let t = text.trim();
            Ok(match what.as_str() {
                "json" => t.starts_with(['{', '[']) && util::json_error(t).is_none(),
                "url" => util::is_url(t),
                "email" => util::is_email(t),
                "path" => util::is_path(t),
                "color" => e.raw_get::<String>("kind")? == Kind::Color.as_str(),
                other => return err(format!("looks_like: unknown type {other:?} (json, url, email, path, color)")),
            })
        })?,
    )?;
    let reg = Rc::clone(registry);
    methods.set(
        "tag",
        lua.create_function(move |_, (e, name): (Table, String)| {
            let name = tag_name(&name)?;
            let tags: Table = e.raw_get("tags")?;
            if tags.sequence_values::<String>().flatten().any(|t| t == name) {
                return Ok(());
            }
            tags.raw_push(name.as_str())?;
            // In capture hooks, `e.tags` is stored with the entry.
            if let (Mode::Action | Mode::Background, Some(id)) = (reg.mode.get(), e.raw_get("id")?) {
                (reg.host)(Request::Tag { id, tag: name });
            }
            Ok(())
        })?,
    )?;
    // Each entry has its own `get` in front of these (see `entry`).
    let meta = lua.create_table()?;
    meta.set("__index", methods)?;
    lua.set_named_registry_value("yankit.entry", meta)
}

pub(crate) fn tag_name(name: &str) -> mlua::Result<String> {
    yankit_proto::normalize_tag(name).ok_or_else(|| mlua::Error::runtime("a tag needs 1 to 40 characters"))
}

fn loading(reg: &Registry, what: &str) -> mlua::Result<()> {
    if reg.mode.get() == Mode::Loading { Ok(()) } else { err(format!("{what} only works while the script loads")) }
}

/// An entry as scripts see it. A copy: changing it affects nothing by itself.
pub(crate) fn entry(lua: &Lua, e: &Entry) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.raw_set("id", e.id)?;
    t.raw_set("kind", e.kind.as_str())?;
    t.raw_set("text", e.text.as_deref())?;
    t.raw_set("mimes", e.mimes.clone())?;
    t.raw_set("source_url", e.source_url.as_deref())?;
    t.raw_set("created_at", e.created_at)?;
    t.raw_set("pinned", e.pinned)?;
    t.raw_set("tags", e.tags.clone())?;
    t.raw_set("note", e.note.as_deref())?;
    // e:get("text/html")
    let own = lua.create_table()?;
    let data = e.data.clone();
    own.raw_set(
        "get",
        lua.create_function(move |_, (_, mime): (Table, String)| {
            data.load(&mime).map(|d| d.map(BString::from)).map_err(mlua::Error::runtime)
        })?,
    )?;
    own.set_metatable(Some(lua.named_registry_value("yankit.entry")?))?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", own)?;
    t.set_metatable(Some(meta))?;
    Ok(t)
}

fn need(reg: &Registry, c: Capability, what: &str) -> mlua::Result<()> {
    if reg.capabilities.contains(&c) {
        return Ok(());
    }
    let (script, c) = (&reg.script, c.as_str());
    err(format!("{what} is not allowed. To allow it, add this to config.toml: [scripts.{script:?}] capabilities = [{c:?}]"))
}

/// What `yankit.set_clipboard` takes: text, or a table of MIME type -> data.
fn clip(content: Value) -> mlua::Result<Clip> {
    let t = match content {
        Value::Table(t) => t,
        Value::String(s) => return Ok(Clip::from(&*s.to_str()?)),
        Value::Integer(_) | Value::Number(_) => return Ok(Clip::from(content.to_string()?.as_str())),
        _ => return err("yankit.set_clipboard: expected text, or a table such as {[\"text/plain\"] = ..., [\"text/html\"] = ...}"),
    };
    let mut reps = Vec::new();
    for pair in t.pairs::<Value, BString>() {
        let (mime, data) = pair?;
        let mime = match &mime {
            Value::String(m) => m.to_str()?.to_owned(),
            _ => String::new(),
        };
        if !mime.contains('/') || mime.len() > 200 || mime.contains(char::is_control) {
            return err(format!("yankit.set_clipboard: {mime:?} is not a MIME type"));
        }
        let mime = if mime == "text/plain" { TEXT.to_owned() } else { mime };
        if mime == TEXT && std::str::from_utf8(&data).is_err() {
            return err("yankit.set_clipboard: the text is not UTF-8");
        }
        reps.push((mime, Vec::from(data)));
    }
    if reps.is_empty() {
        return err("yankit.set_clipboard: the table is empty");
    }
    reps.sort_by(|a, b| (a.0 != TEXT, &a.0).cmp(&(b.0 != TEXT, &b.0)));
    Ok(Clip(reps))
}

fn fs(lua: &Lua, registry: &Rc<Registry>) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    // One Lua function per method: check the capability, then call it.
    macro_rules! method {
        ($name:literal, |$files:ident, $args:ident: $ty:ty| $body:expr) => {
            let reg = Rc::clone(registry);
            t.set(
                $name,
                lua.create_function(move |_, $args: $ty| {
                    need(&reg, Capability::Fs, "yankit.fs")?;
                    let $files = &reg.files;
                    $body.map_err(mlua::Error::runtime)
                })?,
            )?;
        };
    }
    method!("read", |f, name: String| f.read(&name).map(|d| d.map(BString::from)));
    method!("write", |f, a: (String, BString)| f.write(&a.0, &a.1));
    method!("append", |f, a: (String, BString)| f.append(&a.0, &a.1));
    method!("remove", |f, name: String| f.remove(&name));
    method!("list", |f, _a: ()| f.list());
    method!("path", |f, name: String| f.path(&name).map(|p| p.to_string_lossy().into_owned()));
    Ok(t)
}

/// `yankit.spawn({"prog", "arg", input = "stdin"}, function(result, error) end)`.
fn spawn(lua: &Lua, registry: &Rc<Registry>) -> mlua::Result<Function> {
    let reg = Rc::clone(registry);
    lua.create_function(move |_, (spec, callback): (Table, Option<Function>)| {
        need(&reg, Capability::Exec, "yankit.spawn")?;
        let argv = spec.sequence_values::<String>().collect::<mlua::Result<Vec<_>>>()?;
        if argv.first().is_none_or(|p| p.is_empty()) {
            return err("yankit.spawn: expected {\"program\", \"argument\", ...}");
        }
        if argv.iter().any(|a| a.contains('\0')) {
            return err("yankit.spawn: arguments cannot contain NUL");
        }
        let input = spec.get::<Option<BString>>("input")?.map(Vec::from);
        let reply = callback.map(|f| reg.expect(f)).transpose().map_err(mlua::Error::runtime)?;
        (reg.host)(Request::Spawn { argv, input, reply });
        Ok(())
    })
}

/// `yankit.http.get(url, [{headers = {}, body = ""},] function(response, error) end)`.
fn http_request(lua: &Lua, registry: &Rc<Registry>, post: bool) -> mlua::Result<Function> {
    let reg = Rc::clone(registry);
    lua.create_function(move |_, (url, a, b): (String, Value, Value)| {
        need(&reg, Capability::Net, "yankit.http")?;
        let (options, callback) = match (a, b) {
            (Value::Function(f), Value::Nil) => (None, f),
            (Value::Table(t), Value::Function(f)) => (Some(t), f),
            _ => return err("yankit.http: expected (url, callback) or (url, options, callback)"),
        };
        if !util::is_web_url(&url) {
            return err(format!("yankit.http: not an http(s) URL: {url:?}"));
        }
        let (mut headers, mut body) = (Vec::new(), Vec::new());
        if let Some(t) = options {
            if let Some(h) = t.get::<Option<Table>>("headers")? {
                headers = h.pairs::<String, String>().collect::<mlua::Result<_>>()?;
            }
            body = t.get::<Option<BString>>("body")?.unwrap_or_default().into();
            if !post && !body.is_empty() {
                return err("yankit.http.get cannot send a body");
            }
        }
        let reply = reg.expect(callback).map_err(mlua::Error::runtime)?;
        (reg.host)(Request::Http { post, url, headers, body, reply });
        Ok(())
    })
}

/// The arguments of a callback: `(response, nil)` or `(nil, error)`.
pub(crate) fn response(lua: &Lua, result: Result<Response, String>) -> mlua::Result<(Option<Table>, Option<String>)> {
    let t = lua.create_table()?;
    match result {
        Err(e) => return Ok((None, Some(e))),
        Ok(Response::Exit { code, stdout, stderr }) => {
            t.set("ok", code == Some(0))?;
            t.set("code", code)?;
            t.set("stdout", BString::from(stdout))?;
            t.set("stderr", stderr)?;
        }
        Ok(Response::Http { status, body }) => {
            t.set("ok", (200..300).contains(&status))?;
            t.set("status", status)?;
            t.set("body", BString::from(body))?;
        }
    }
    Ok((Some(t), None))
}

fn store(lua: &Lua, registry: &Rc<Registry>) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let reg = Rc::clone(registry);
    t.set(
        "get",
        lua.create_function(move |lua, key: String| {
            match reg.store.borrow_mut().get(&key).map_err(mlua::Error::runtime)? {
                Some(v) => lua.to_value(&v),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    let reg = Rc::clone(registry);
    t.set(
        "set",
        lua.create_function(move |lua, (key, v): (String, Value)| {
            let v = if v.is_nil() { None } else { Some(lua.from_value(v)?) };
            reg.store.borrow_mut().set(&key, v).map_err(mlua::Error::runtime)
        })?,
    )?;
    Ok(t)
}

fn action(spec: &Table) -> mlua::Result<Action> {
    for pair in spec.pairs::<String, Value>() {
        let (key, _) = pair?;
        if !["name", "kinds", "match", "run", "icon"].contains(&key.as_str()) {
            return err(format!("yankit.action: unknown field {key:?}"));
        }
    }
    let name = match spec.get::<Option<String>>("name")? {
        Some(n) if !n.trim().is_empty() => n,
        _ => return err("yankit.action: name is missing"),
    };
    let Some(run) = spec.get::<Option<Function>>("run")? else {
        return err(format!("yankit.action {name:?}: run is missing"));
    };
    let mut kinds = Vec::new();
    for k in spec.get::<Option<Vec<String>>>("kinds")?.unwrap_or_default() {
        match Kind::parse(&k) {
            Some(k) => kinds.push(k),
            None => return err(format!("yankit.action {name:?}: unknown kind {k:?}")),
        }
    }
    let matcher = match spec.get::<Value>("match")? {
        Value::Nil => Matcher::Any,
        Value::Function(f) => Matcher::Function(f),
        Value::String(s) => match regex::Regex::new(&s.to_str()?) {
            Ok(r) => Matcher::Regex(r),
            Err(e) => return err(format!("yankit.action {name:?}: {e}")),
        },
        _ => return err(format!("yankit.action {name:?}: match must be a regex string or a function")),
    };
    Ok(Action { name, kinds, matcher, run })
}

fn logger(lua: &Lua, script: &str, level: &'static str) -> mlua::Result<Function> {
    let script = script.to_owned();
    lua.create_function(move |_, args: mlua::Variadic<Value>| {
        let parts: Vec<String> = args.iter().map(|v| v.to_string()).collect::<mlua::Result<_>>()?;
        let msg: String = parts.join("\t").chars().take(2000).collect();
        match level {
            "error" => tracing::error!(%script, "{msg}"),
            "warn" => tracing::warn!(%script, "{msg}"),
            _ => tracing::info!(%script, "{msg}"),
        }
        Ok(())
    })
}

fn json(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("null", lua.null())?;
    t.set(
        "decode",
        lua.create_function(|lua, text: String| match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => lua.to_value(&v),
            Err(e) => err(format!("invalid JSON: {e}")),
        })?,
    )?;
    t.set(
        "encode",
        lua.create_function(|lua, v: Value| {
            let v: serde_json::Value = lua.from_value(v)?;
            Ok(v.to_string())
        })?,
    )?;
    // Works on the text, so key order and number spelling survive.
    t.set(
        "pretty",
        lua.create_function(|_, text: String| match util::json_error(&text) {
            None => Ok(util::json_pretty(&text)),
            Some(e) => err(format!("invalid JSON: {e}")),
        })?,
    )?;
    Ok(t)
}

fn url(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("strip_tracking", lua.create_function(|_, u: String| Ok(util::strip_tracking(&u)))?)?;
    t.set(
        "parse",
        lua.create_function(|lua, u: String| {
            let Some(p) = util::parse_url(&u) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("scheme", p.scheme.to_ascii_lowercase())?;
            t.set("host", p.host.to_ascii_lowercase())?;
            t.set("port", p.port)?;
            t.set("path", p.path)?;
            t.set("query", p.query)?;
            t.set("fragment", p.fragment)?;
            Ok(Some(t))
        })?,
    )?;
    Ok(t)
}

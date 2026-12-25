//! The `qlip` table and entry objects that scripts use.

use std::rc::Rc;

use mlua::{Function, LightUserData, Lua, LuaSerdeExt, Table, Value};
use qlip_proto::Kind;

use crate::Entry;
use crate::script::{Action, Matcher, Registry};
use crate::util;

/// `qlip.DROP`: a unique value that cannot be confused with an entry.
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

pub(crate) fn install(lua: &Lua, script: &str, registry: &Rc<Registry>) -> mlua::Result<()> {
    let g = lua.globals();
    // Loaders reach outside the script, or accept bytecode.
    for name in ["dofile", "loadfile", "load", "require", "collectgarbage"] {
        g.raw_set(name, Value::Nil)?;
    }
    g.get::<Table>("string")?.raw_set("dump", Value::Nil)?;

    let qlip = lua.create_table()?;
    qlip.set("DROP", drop_value())?;

    let reg = Rc::clone(registry);
    qlip.set(
        "on",
        lua.create_function(move |_, (event, f): (String, Function)| {
            loading(&reg, "qlip.on")?;
            match event.as_str() {
                "capture" => reg.capture.borrow_mut().push(f),
                other => return err(format!("unknown event {other:?} (only \"capture\" exists so far)")),
            }
            Ok(())
        })?,
    )?;

    let reg = Rc::clone(registry);
    qlip.set(
        "action",
        lua.create_function(move |_, spec: Table| {
            loading(&reg, "qlip.action")?;
            let a = action(&spec)?;
            if reg.actions.borrow().iter().any(|x| x.name == a.name) {
                return err(format!("two actions are named {:?}", a.name));
            }
            reg.actions.borrow_mut().push(a);
            Ok(())
        })?,
    )?;

    let reg = Rc::clone(registry);
    qlip.set(
        "set_clipboard",
        lua.create_function(move |_, text: String| match &mut *reg.clipboard.borrow_mut() {
            Some(slot) => {
                *slot = Some(text);
                Ok(())
            }
            None => err("qlip.set_clipboard only works in an action's run function"),
        })?,
    )?;

    let log = lua.create_table()?;
    for level in ["info", "warn", "error"] {
        log.set(level, logger(lua, script, level)?)?;
    }
    g.set("print", logger(lua, script, "info")?)?;
    qlip.set("log", log)?;
    qlip.set("json", json(lua)?)?;
    qlip.set("url", url(lua)?)?;
    g.set("qlip", qlip)?;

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
    let meta = lua.create_table()?;
    meta.set("__index", methods)?;
    lua.set_named_registry_value("qlip.entry", meta)
}

fn loading(reg: &Registry, what: &str) -> mlua::Result<()> {
    if reg.loading.get() { Ok(()) } else { err(format!("{what} only works while the script loads")) }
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
    let meta: Table = lua.named_registry_value("qlip.entry")?;
    t.set_metatable(Some(meta))?;
    Ok(t)
}

fn action(spec: &Table) -> mlua::Result<Action> {
    for pair in spec.pairs::<String, Value>() {
        let (key, _) = pair?;
        if !["name", "kinds", "match", "run", "icon"].contains(&key.as_str()) {
            return err(format!("qlip.action: unknown field {key:?}"));
        }
    }
    let name = match spec.get::<Option<String>>("name")? {
        Some(n) if !n.trim().is_empty() => n,
        _ => return err("qlip.action: name is missing"),
    };
    let Some(run) = spec.get::<Option<Function>>("run")? else {
        return err(format!("qlip.action {name:?}: run is missing"));
    };
    let mut kinds = Vec::new();
    for k in spec.get::<Option<Vec<String>>>("kinds")?.unwrap_or_default() {
        match Kind::parse(&k) {
            Some(k) => kinds.push(k),
            None => return err(format!("qlip.action {name:?}: unknown kind {k:?}")),
        }
    }
    let matcher = match spec.get::<Value>("match")? {
        Value::Nil => Matcher::Any,
        Value::Function(f) => Matcher::Function(f),
        Value::String(s) => match regex::Regex::new(&s.to_str()?) {
            Ok(r) => Matcher::Regex(r),
            Err(e) => return err(format!("qlip.action {name:?}: {e}")),
        },
        _ => return err(format!("qlip.action {name:?}: match must be a regex string or a function")),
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

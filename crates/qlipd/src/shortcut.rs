//! The key that opens the popup, kept by KDE's shortcut service
//! (`org.kde.kglobalaccel`), which runs `qlip toggle` itself. A key taken from
//! another program is remembered, and given back when qlip stops using it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use qlip_proto::{RpcError, ShortcutResult, ShortcutSetParams, keys};
use serde::{Deserialize, Serialize};
use zbus::proxy::CacheProperties;

const SERVICE: &str = "org.kde.kglobalaccel";
const DESKTOP_FILE: &str = "io.github.gowtham2003.qlip.desktop";
const DESKTOP_ENTRY: &str = include_str!("../../../data/io.github.gowtham2003.qlip.desktop");

/// Component, action, and their names for people.
type ActionId = [String; 4];
type Keys = Vec<(Vec<i32>,)>;
type Owner = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);

#[zbus::proxy(interface = "org.kde.KGlobalAccel", default_service = "org.kde.kglobalaccel", default_path = "/kglobalaccel", gen_blocking = false)]
trait KGlobalAccel {
    #[zbus(name = "shortcutKeys")]
    fn shortcut_keys(&self, action: &[&str]) -> zbus::Result<Keys>;
    #[zbus(name = "setForeignShortcutKeys")]
    fn set_foreign_shortcut_keys(&self, action: &[&str], keys: &Keys) -> zbus::Result<()>;
    #[zbus(name = "doRegister")]
    fn do_register(&self, action: &[&str]) -> zbus::Result<()>;
    #[zbus(name = "unregister")]
    fn unregister(&self, component: &str, action: &str) -> zbus::Result<bool>;
    #[zbus(name = "globalShortcutsByKey")]
    fn global_shortcuts_by_key(&self, key: &(Vec<i32>,), match_type: &(i32,)) -> zbus::Result<Vec<Owner>>;
}

/// A key taken from others.
#[derive(Serialize, Deserialize)]
struct Taken {
    key: i32,
    from: Vec<ActionId>,
}

fn failed(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(RpcError::INTERNAL, format!("KDE's shortcut service: {e}"))
}

fn sequence(key: i32) -> (Vec<i32>,) {
    (vec![key, 0, 0, 0],)
}

fn is(seq: &(Vec<i32>,), key: i32) -> bool {
    seq.0.first() == Some(&key) && seq.0[1..].iter().all(|k| *k == 0)
}

struct Kde<'a>(KGlobalAccelProxy<'a>);

impl Kde<'_> {
    /// `None` where KDE's service is not running. Asking must not start it.
    async fn connect() -> Option<Self> {
        let conn = zbus::Connection::session().await.ok()?;
        let dbus = zbus::fdo::DBusProxy::new(&conn).await.ok()?;
        if !dbus.name_has_owner(SERVICE.try_into().ok()?).await.ok()? {
            return None;
        }
        KGlobalAccelProxy::builder(&conn).cache_properties(CacheProperties::No).build().await.ok().map(Kde)
    }

    async fn keys(&self, id: &[&str]) -> Result<Keys, RpcError> {
        self.0.shortcut_keys(id).await.map_err(failed)
    }

    async fn owners(&self, key: i32) -> Result<Vec<ActionId>, RpcError> {
        let all = self.0.global_shortcuts_by_key(&sequence(key), &(0,)).await.map_err(failed)?;
        Ok(all
            .into_iter()
            .map(|(action, action_name, component, component_name, ..)| [component, action, component_name, action_name])
            .filter(|id| id[0] != DESKTOP_FILE)
            .collect())
    }

    /// Add `key` to, or remove it from, another program's action.
    async fn change(&self, id: &ActionId, key: i32, add: bool) -> Result<(), RpcError> {
        let id = id.each_ref().map(String::as_str);
        let mut keys = self.keys(&id).await?;
        keys.retain(|k| !is(k, key));
        if add {
            keys.push(sequence(key));
        }
        self.0.set_foreign_shortcut_keys(&id, &keys).await.map_err(failed)
    }

    /// Return a key, unless someone else uses it by now.
    async fn give_back(&self, taken: &Taken) {
        match self.owners(taken.key).await {
            Ok(o) if o.is_empty() => {}
            _ => return,
        }
        for id in &taken.from {
            match self.change(id, taken.key, true).await {
                Ok(()) => tracing::info!(key = keys::format(taken.key), to = id[3], "gave the shortcut back"),
                Err(e) => tracing::warn!("cannot give {} back to {:?}: {e}", keys::format(taken.key), id[3]),
            }
        }
    }
}

const OURS: [&str; 4] = [DESKTOP_FILE, "_launch", "qlip", "qlip"];

pub async fn get() -> Result<ShortcutResult, RpcError> {
    let Some(kde) = Kde::connect().await else {
        return Ok(ShortcutResult { supported: false, keys: Vec::new() });
    };
    let keys = kde.keys(&OURS).await?;
    let text = |k: &(Vec<i32>,)| Some(keys::format(*k.0.first()?)).filter(|t| !t.is_empty());
    Ok(ShortcutResult { supported: true, keys: keys.iter().filter_map(text).collect() })
}

/// Set or (empty) remove the key. `record` remembers a key taken from others.
pub async fn set(p: ShortcutSetParams, record: Option<PathBuf>) -> Result<ShortcutResult, RpcError> {
    let key = match p.key.trim() {
        "" => None,
        k => Some(keys::parse(k).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e))?),
    };
    let kde = Kde::connect().await.ok_or_else(|| {
        let m = "KDE's shortcut service is not running; bind a key to `qlip toggle` in your desktop's settings";
        RpcError::new(RpcError::NO_SHORTCUTS, m)
    })?;
    let before: Option<Taken> =
        record.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok());

    let Some(key) = key else {
        kde.0.unregister(DESKTOP_FILE, "_launch").await.map_err(failed)?;
        if let Some(t) = before {
            kde.give_back(&t).await;
        }
        forget(record.as_deref());
        return get().await;
    };

    let owners = kde.owners(key).await?;
    if !owners.is_empty() && !p.replace {
        let by: Vec<_> = owners.iter().map(|id| format!("“{}” ({})", id[3], id[2])).collect();
        let m = format!("{} is already used by {}", keys::format(key), by.join(" and "));
        return Err(RpcError::new(RpcError::SHORTCUT_TAKEN, m));
    }
    install_desktop_file().await?;

    let taken = Taken { key, from: owners };
    if !taken.from.is_empty()
        && let Some(path) = &record
    {
        // Before touching anything: without it the key could not be given back.
        let data = serde_json::to_vec(&taken).map_err(failed)?;
        std::fs::write(path, data).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    }
    let done = async {
        for id in &taken.from {
            kde.change(id, key, false).await?;
        }
        kde.0.do_register(&OURS).await.map_err(failed)?;
        kde.0.set_foreign_shortcut_keys(&OURS, &vec![sequence(key)]).await.map_err(failed)?;
        // KDE ignores a key it cannot give, without an error.
        if !kde.keys(&OURS).await?.iter().any(|k| is(k, key)) {
            return Err(failed(format!("{} was not accepted", keys::format(key))));
        }
        Ok(())
    };
    if let Err(e) = done.await {
        kde.give_back(&taken).await;
        match (&record, &before) {
            (Some(path), Some(b)) => drop(std::fs::write(path, serde_json::to_vec(b).unwrap_or_default())),
            _ => forget(record.as_deref()),
        }
        return Err(e);
    }
    if let Some(old) = before.filter(|t| t.key != key) {
        kde.give_back(&old).await;
        if taken.from.is_empty() {
            forget(record.as_deref());
        }
    }
    tracing::info!(key = keys::format(key), "shortcut set");
    get().await
}

fn forget(record: Option<&Path>) {
    if let Some(p) = record {
        let _ = std::fs::remove_file(p);
    }
}

/// KDE finds out what to run from the installed desktop file. Add one for
/// this user if there is none.
async fn install_desktop_file() -> Result<(), RpcError> {
    let home = dirs::data_dir().ok_or_else(|| failed("no home directory"))?.join("applications");
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs = std::iter::once(home.clone()).chain(system.split(':').map(|d| Path::new(d).join("applications")));
    if dirs.any(|d| d.join(DESKTOP_FILE).exists()) {
        return Ok(());
    }
    // The full path: ~/.local/bin may not be in KDE's PATH.
    let qlip = std::env::current_exe().ok().map(|p| p.with_file_name("qlip")).filter(|p| p.exists());
    let exec = qlip.map_or("qlip".into(), |p| format!("\"{}\"", p.display()));
    let text = DESKTOP_ENTRY.replace("Exec=qlip ", &format!("Exec={exec} "));
    let path = home.join(DESKTOP_FILE);
    std::fs::create_dir_all(&home).and_then(|()| std::fs::write(&path, text)).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    tracing::info!(path = %path.display(), "installed the desktop file");
    // Make KDE notice it now.
    let refresh = tokio::process::Command::new("kbuildsycoca6").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    let _ = tokio::time::timeout(Duration::from_secs(20), refresh).await;
    Ok(())
}

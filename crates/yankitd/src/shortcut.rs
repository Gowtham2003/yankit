//! The key that opens the popup, and those that paste an entry, kept by KDE's shortcut service
//! (`org.kde.kglobalaccel`), which runs `yankit` itself. A key taken from
//! another program is remembered, and given back when yankit stops using it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use yankit_proto::{RpcError, ShortcutResult, ShortcutSetParams, keys};
use serde::{Deserialize, Serialize};
use zbus::proxy::CacheProperties;

const SERVICE: &str = "org.kde.kglobalaccel";
const DESKTOP_FILE: &str = "com.gowthamg.yankit.desktop";
const DESKTOP_ENTRY: &str = include_str!("../../../data/com.gowthamg.yankit.desktop");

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
    #[zbus(name = "setShortcutKeys")]
    fn set_shortcut_keys(&self, action: &[&str], keys: &Keys, flags: u32) -> zbus::Result<Keys>;
    #[zbus(name = "doRegister")]
    fn do_register(&self, action: &[&str]) -> zbus::Result<()>;
    #[zbus(name = "unregister")]
    fn unregister(&self, component: &str, action: &str) -> zbus::Result<bool>;
    #[zbus(name = "globalShortcutsByKey")]
    fn global_shortcuts_by_key(&self, key: &(Vec<i32>,), match_type: &(i32,)) -> zbus::Result<Vec<Owner>>;
}

/// A key taken from others.
#[derive(Clone, Serialize, Deserialize)]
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

/// Flags of `setShortcutKeys`: listen for the key; set it, do not load the old one.
const SET_PRESENT: u32 = 2;
const NO_AUTOLOADING: u32 = 4;
const LAUNCH: &str = "_launch";
const OURS: [&str; 4] = [DESKTOP_FILE, LAUNCH, "yankit", "yankit"];
/// Each entry with a key has a program of its own for KDE, named by a random
/// slot, as KDE's own settings do it for commands.
const ENTRY_PREFIX: &str = "com.gowthamg.yankit.key-";

const ENTRY_NAME: &str = "yankit: paste an entry";

fn entry_file(slot: &str) -> String {
    format!("{ENTRY_PREFIX}{slot}.desktop")
}

fn slot_of(component: &str) -> Option<&str> {
    component.strip_prefix(ENTRY_PREFIX)?.strip_suffix(".desktop")
}

pub async fn supported() -> bool {
    Kde::connect().await.is_some()
}

pub async fn get() -> Result<ShortcutResult, RpcError> {
    let Some(kde) = Kde::connect().await else {
        return Ok(ShortcutResult { supported: false, keys: Vec::new() });
    };
    let keys = kde.keys(&OURS).await?;
    let text = |k: &(Vec<i32>,)| Some(keys::format(*k.0.first()?)).filter(|t| !t.is_empty());
    Ok(ShortcutResult { supported: true, keys: keys.iter().filter_map(text).collect() })
}

fn parse(key: &str) -> Result<Option<i32>, RpcError> {
    match key.trim() {
        "" => Ok(None),
        k => keys::parse(k).map(Some).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e)),
    }
}

async fn connect() -> Result<Kde<'static>, RpcError> {
    Kde::connect().await.ok_or_else(|| {
        let m = "KDE's shortcut service is not running; bind a key to `yankit toggle` in your desktop's settings";
        RpcError::new(RpcError::NO_SHORTCUTS, m)
    })
}

/// Entries that have a key: what to call them, by their slot.
pub type Entries = BTreeMap<String, String>;

/// Set or (empty) remove the key of the popup. `record` remembers a key taken
/// from others. Returns the entries that lost theirs, too.
pub async fn set(p: &ShortcutSetParams, record: Option<PathBuf>, keys: &EntryKeys, entries: &Entries) -> Result<(ShortcutResult, Vec<String>), RpcError> {
    let key = parse(&p.key)?;
    let kde = connect().await?;
    let before: Option<Taken> =
        record.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok());
    let Some(key) = key else {
        kde.0.unregister(DESKTOP_FILE, LAUNCH).await.map_err(failed)?;
        if let Some(t) = before {
            kde.give_back(&t).await;
        }
        forget(record.as_deref());
        return Ok((get().await?, Vec::new()));
    };
    let save = |t: Option<&Taken>| match (&record, t) {
        (Some(path), Some(t)) => write(path, t),
        (path, _) => {
            forget(path.as_deref());
            Ok(())
        }
    };
    let lost = kde.assign(&OURS, key, p.replace, entries, &keys.load()?, before, install_desktop_file(), &save).await?;
    Ok((get().await?, lost))
}

/// The keys of entries: which slots KDE knows, and whom their keys were taken from.
pub struct EntryKeys {
    path: PathBuf,
}

impl EntryKeys {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn load(&self) -> Result<BTreeMap<String, Option<Taken>>, RpcError> {
        match std::fs::read(&self.path) {
            Ok(d) => serde_json::from_slice(&d).map_err(|e| failed(format!("{}: {e}", self.path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(failed(format!("{}: {e}", self.path.display()))),
        }
    }

    /// Give `slot` this key. Returns it as text, and the entries that lost it.
    pub async fn set(&self, slot: &str, key: &str, replace: bool, entries: &Entries) -> Result<(String, Vec<String>), RpcError> {
        let key = parse(key)?.ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "no key"))?;
        let kde = connect().await?;
        let mut all = self.load()?;
        let known = all.contains_key(slot);
        let before = all.remove(slot).flatten();
        let others = all.clone();
        let all = std::sync::Mutex::new(all);
        let save = |t: Option<&Taken>| {
            let mut all = all.lock().unwrap();
            all.insert(slot.to_owned(), t.cloned());
            write(&self.path, &*all)
        };
        let file = entry_file(slot);
        let install = async {
            save(before.as_ref())?; // so that what follows is cleaned up in any case
            install_entry_file(slot).await
        };
        let ours = [&file, LAUNCH, ENTRY_NAME, ENTRY_NAME];
        match kde.assign(&ours, key, replace, entries, &others, before.clone(), install, &save).await {
            Ok(lost) => Ok((keys::format(key), lost)),
            Err(e) => {
                if !known {
                    all.lock().unwrap().remove(slot);
                    let _ = kde.0.unregister(&file, LAUNCH).await;
                    let _ = std::fs::remove_file(applications()?.join(&file));
                    write(&self.path, &*all.lock().unwrap())?;
                }
                Err(e)
            }
        }
    }

    /// Free the keys of all slots except `used`.
    pub async fn clean(&self, used: &[String]) -> Result<(), RpcError> {
        let mut all = self.load()?;
        let unused: Vec<String> = all.keys().filter(|s| !used.contains(s)).cloned().collect();
        if unused.is_empty() {
            return Ok(());
        }
        let kde = connect().await?;
        for slot in unused {
            let file = entry_file(&slot);
            kde.0.unregister(&file, LAUNCH).await.map_err(failed)?;
            if let Some(Some(t)) = all.remove(&slot) {
                kde.give_back(&t).await;
            }
            match std::fs::remove_file(applications()?.join(&file)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(format!("{file}: {e}"))),
                _ => {}
            }
            write(&self.path, &all)?;
        }
        refresh_kde().await;
        Ok(())
    }
}

impl Kde<'_> {
    /// Let KDE run one of yankit's actions with these keys.
    async fn listen(&self, ours: &[&str; 4], keys: &Keys) -> Result<(), RpcError> {
        // KDE ignores a key it cannot give, without an error, and so it
        // does until it has noticed a new desktop file.
        for _ in 0..20 {
            self.0.do_register(ours).await.map_err(failed)?;
            self.0.set_foreign_shortcut_keys(ours, keys).await.map_err(failed)?;
            // Without this, KDE only listens for it from the next login on.
            self.0.set_shortcut_keys(ours, keys, SET_PRESENT | NO_AUTOLOADING).await.map_err(failed)?;
            let set = self.keys(ours).await?;
            if keys.iter().all(|k| set.contains(k)) {
                return Ok(());
            }
            self.0.unregister(ours[0], ours[1]).await.map_err(failed)?;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let names: Vec<_> = keys.iter().filter_map(|k| Some(keys::format(*k.0.first()?))).collect();
        Err(failed(format!("{} was not accepted", names.join(", "))))
    }

    /// Give `key` to one of yankit's actions. `save` remembers whom it was
    /// taken from. Returns the slots of entries that had it.
    #[allow(clippy::too_many_arguments)]
    async fn assign(
        &self,
        ours: &[&str; 4],
        key: i32,
        replace: bool,
        entries: &Entries,
        others: &BTreeMap<String, Option<Taken>>,
        before: Option<Taken>,
        install: impl Future<Output = Result<(), RpcError>> + Send,
        save: &(dyn Fn(Option<&Taken>) -> Result<(), RpcError> + Sync),
    ) -> Result<Vec<String>, RpcError> {
        let mut owners = self.owners(key).await?;
        owners.retain(|id| id[0] != ours[0]);
        // The key of a deleted entry is free.
        let mut slots: Vec<String> = Vec::new();
        owners.retain(|id| slot_of(&id[0]).is_none_or(|s| {
            slots.push(s.to_owned());
            false
        }));
        let names = slots.iter().filter_map(|s| Some(format!("the entry “{}”", entries.get(s)?)));
        let by: Vec<_> = names.chain(owners.iter().map(|id| format!("“{}” ({})", id[3], id[2]))).collect();
        if !by.is_empty() && !replace {
            let m = format!("{} is already used by {}", keys::format(key), by.join(" and "));
            return Err(RpcError::new(RpcError::SHORTCUT_TAKEN, m));
        }
        install.await?;

        // What it was taken from before stays known when it is set again.
        let again = before.as_ref().filter(|t| t.key == key && owners.is_empty()).cloned();
        // An entry that loses it may have taken it itself.
        let earlier = slots.iter().filter_map(|s| others.get(s)?.as_ref()).filter(|t| t.key == key).flat_map(|t| t.from.clone());
        let taken = again.unwrap_or_else(|| Taken { key, from: owners.iter().cloned().chain(earlier).collect() });
        if !taken.from.is_empty() {
            // Before touching anything: without it the key could not be given back.
            save(Some(&taken))?;
        }
        let done = async {
            for slot in &slots {
                self.0.unregister(&entry_file(slot), LAUNCH).await.map_err(failed)?;
            }
            for id in &owners {
                self.change(id, key, false).await?;
            }
            self.listen(ours, &vec![sequence(key)]).await
        };
        if let Err(e) = done.await {
            self.give_back(&Taken { key, from: owners }).await;
            save(before.as_ref())?;
            return Err(e);
        }
        if let Some(old) = before.filter(|t| t.key != key) {
            self.give_back(&old).await;
        }
        if taken.from.is_empty() {
            save(None)?;
        }
        tracing::info!(key = keys::format(key), "shortcut set");
        Ok(slots)
    }
}

fn write(path: &Path, value: &impl Serialize) -> Result<(), RpcError> {
    let tmp = path.with_extension("tmp");
    let data = serde_json::to_vec(value).map_err(failed)?;
    std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| failed(format!("{}: {e}", path.display())))
}

fn forget(record: Option<&Path>) {
    if let Some(p) = record {
        let _ = std::fs::remove_file(p);
    }
}

fn applications() -> Result<PathBuf, RpcError> {
    Ok(dirs::data_dir().ok_or_else(|| failed("no home directory"))?.join("applications"))
}

/// The command as a desktop file needs it. The full path: ~/.local/bin may
/// not be in KDE's PATH.
fn exec() -> String {
    let yankit = std::env::current_exe().ok().map(|p| p.with_file_name("yankit")).filter(|p| p.exists());
    yankit.map_or("yankit".into(), |p| format!("\"{}\"", p.display()))
}

async fn install_file(name: &str, text: String) -> Result<(), RpcError> {
    let dir = applications()?;
    let path = dir.join(name);
    std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    tracing::info!(path = %path.display(), "installed a desktop file");
    refresh_kde().await;
    Ok(())
}

async fn install_entry_file(slot: &str) -> Result<(), RpcError> {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={ENTRY_NAME}\nExec={} shortcut --press {slot}\nIcon=edit-paste\n\
         NoDisplay=true\nStartupNotify=false\nX-KDE-GlobalAccel-CommandShortcut=true\n",
        exec()
    );
    install_file(&entry_file(slot), text).await
}

/// Make KDE notice new desktop files now.
async fn refresh_kde() {
    let refresh = tokio::process::Command::new("kbuildsycoca6").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    let _ = tokio::time::timeout(Duration::from_secs(20), refresh).await;
}

/// The desktop file with the present path, if its program is gone.
fn repaired(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.starts_with("Exec="))?;
    let command = &line["Exec=".len()..];
    let (program, args) = match command.strip_prefix('"') {
        Some(c) => c.split_once('"')?,
        None => command.split_at(command.find(' ').unwrap_or(command.len())),
    };
    let gone = Path::new(program).is_absolute() && !Path::new(program).exists();
    gone.then(|| text.replacen(line, &format!("Exec={}{args}", exec()), 1))
}

/// Correct this user's desktop files if `yankit` has moved, as when a package
/// replaces what `install.sh` installed. Returns their names.
fn repair_files() -> Vec<String> {
    let files = applications().ok().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let ours = files.filter(|f| f.file_name().to_str().is_some_and(|n| n == DESKTOP_FILE || slot_of(n).is_some()));
    ours.filter_map(|f| {
        let text = repaired(&std::fs::read_to_string(f.path()).ok()?)?;
        std::fs::write(f.path(), text).inspect_err(|e| tracing::warn!("{}: {e}", f.path().display())).ok()?;
        f.file_name().into_string().ok()
    })
    .collect()
}

/// Keep the keys working after `yankit` has moved. KDE remembers what to run,
/// so correcting the files is not enough.
pub async fn repair() {
    let files = repair_files();
    if files.is_empty() {
        return;
    }
    refresh_kde().await;
    let Some(kde) = Kde::connect().await else { return };
    for file in files {
        let ours = if file == DESKTOP_FILE { OURS } else { [&file, LAUNCH, ENTRY_NAME, ENTRY_NAME] };
        let renew = async {
            let keys = kde.keys(&ours).await?;
            if !keys.is_empty() {
                kde.0.unregister(ours[0], ours[1]).await.map_err(failed)?;
                // At once, KDE would still run the old one, without an error.
                tokio::time::sleep(Duration::from_secs(2)).await;
                kde.listen(&ours, &keys).await?;
            }
            Ok::<_, RpcError>(())
        };
        match renew.await {
            Ok(()) => tracing::info!(file, "yankit has moved; its shortcut now runs the new one"),
            Err(e) => tracing::warn!("yankit has moved, and its shortcut must be set again ({file}): {e}"),
        }
    }
}

/// KDE finds out what to run from the installed desktop file. Add one for
/// this user if there is none.
async fn install_desktop_file() -> Result<(), RpcError> {
    if !repair_files().is_empty() {
        refresh_kde().await;
    }
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs = std::iter::once(applications()?).chain(system.split(':').map(|d| Path::new(d).join("applications")));
    if dirs.any(|d| d.join(DESKTOP_FILE).exists()) {
        return Ok(());
    }
    install_file(DESKTOP_FILE, DESKTOP_ENTRY.replace("Exec=yankit ", &format!("Exec={} ", exec()))).await
}

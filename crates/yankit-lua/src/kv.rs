//! `yankit.store`: a small JSON object per script, kept across restarts.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// Largest JSON file of one script.
const LIMIT: usize = 1 << 20;

#[derive(Default)]
pub(crate) struct Kv {
    path: Option<PathBuf>,
    /// Loaded on first use.
    data: Option<Map<String, Value>>,
    dirty: bool,
}

impl Kv {
    pub fn new(dir: Option<&Path>, script: &str) -> Self {
        Self { path: dir.map(|d| d.join(format!("{script}.json"))), data: None, dirty: false }
    }

    fn data(&mut self) -> Result<&mut Map<String, Value>, String> {
        if self.data.is_none() {
            let path = self.path.as_ref().ok_or("yankit.store: there is no data directory")?;
            self.data = Some(match std::fs::read_to_string(path) {
                // Never start over silently: the next write would erase the data.
                Ok(t) => serde_json::from_str(&t).map_err(|e| format!("yankit.store: {}: {e}", path.display()))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
                Err(e) => return Err(format!("yankit.store: {}: {e}", path.display())),
            });
        }
        Ok(self.data.as_mut().expect("just loaded"))
    }

    pub fn get(&mut self, key: &str) -> Result<Option<Value>, String> {
        Ok(self.data()?.get(key).cloned())
    }

    /// Set `key`, or remove it with `None`. Written by the next [`Kv::flush`].
    pub fn set(&mut self, key: &str, value: Option<Value>) -> Result<(), String> {
        let data = self.data()?;
        let old = match value {
            Some(v) => data.insert(key.to_owned(), v),
            None => data.remove(key),
        };
        if serde_json::to_string(data).map_or(0, |s| s.len()) > LIMIT {
            match old {
                Some(v) => data.insert(key.to_owned(), v),
                None => data.remove(key),
            };
            return Err(format!("yankit.store: more than {} KiB", LIMIT >> 10));
        }
        self.dirty = true;
        Ok(())
    }

    /// Write changes to disk, atomically.
    pub fn flush(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        let (Some(path), Some(data)) = (&self.path, &self.data) else { return Ok(()) };
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(data)?)?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| format!("yankit.store: {}: {e}", path.display()))
    }
}

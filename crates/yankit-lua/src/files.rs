//! `yankit.fs` (capability `fs`): a private folder per script, without
//! subfolders, so names can never lead anywhere else.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Largest folder of one script.
const MAX_BYTES: u64 = 64 << 20;
const MAX_FILES: usize = 1000;

type Result<T> = std::result::Result<T, String>;

pub(crate) struct Files {
    dir: Option<PathBuf>,
}

impl Files {
    pub fn new(data_dir: Option<&Path>, script: &str) -> Self {
        Self { dir: data_dir.map(|d| d.join(format!("{script}.files"))) }
    }

    fn dir(&self) -> Result<&Path> {
        self.dir.as_deref().ok_or_else(|| "yankit.fs: there is no data directory".into())
    }

    /// Where file `name` is (or would be), creating the folder.
    pub fn path(&self, name: &str) -> Result<PathBuf> {
        if name.is_empty() || name.len() > 100 || name.starts_with('.') || name.contains(['/', '\0']) {
            return Err(format!("yankit.fs: {name:?} is not a plain file name"));
        }
        let dir = self.dir()?;
        std::fs::create_dir_all(dir).map_err(|e| format!("yankit.fs: {e}"))?;
        Ok(dir.join(name))
    }

    /// The size of `name`, or `None` if it does not exist. Links and special
    /// files are refused: they lead out of the folder, or block.
    fn size(path: &Path) -> Result<Option<u64>> {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => Ok(Some(m.len())),
            Ok(_) => Err(format!("yankit.fs: {} is not a regular file", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("yankit.fs: {e}")),
        }
    }

    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(name)?;
        match Self::size(&path)? {
            None => Ok(None),
            Some(n) if n > MAX_BYTES => Err(format!("yankit.fs: {name:?} is too large")),
            Some(_) => std::fs::read(&path).map(Some).map_err(|e| format!("yankit.fs: {name}: {e}")),
        }
    }

    pub fn list(&self) -> Result<Vec<String>> {
        let mut names: Vec<String> = match std::fs::read_dir(self.dir()?) {
            Ok(d) => d.flatten().filter_map(|f| f.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect(),
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("yankit.fs: {e}")),
        };
        names.sort();
        Ok(names)
    }

    /// Whether `more` bytes for `name` fit, `replacing` what it has now.
    fn check_space(&self, path: &Path, more: usize, replacing: bool) -> Result<()> {
        let old = Self::size(path)?;
        let entries = std::fs::read_dir(self.dir()?).map_err(|e| format!("yankit.fs: {e}"))?;
        let sizes: Vec<u64> = entries.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).collect();
        let used = sizes.iter().sum::<u64>() - if replacing { old.unwrap_or(0) } else { 0 };
        if used + more as u64 > MAX_BYTES {
            return Err(format!("yankit.fs: more than {} MiB", MAX_BYTES >> 20));
        }
        if old.is_none() && sizes.len() >= MAX_FILES {
            return Err(format!("yankit.fs: more than {MAX_FILES} files"));
        }
        Ok(())
    }

    /// Create or replace a file, atomically.
    pub fn write(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.path(name)?;
        self.check_space(&path, data.len(), true)?;
        let tmp = self.dir()?.join(".writing");
        std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, &path)).map_err(|e| format!("yankit.fs: {name}: {e}"))
    }

    pub fn append(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.path(name)?;
        self.check_space(&path, data.len(), false)?;
        let file = std::fs::OpenOptions::new().append(true).create(true).open(&path);
        file.and_then(|mut f| f.write_all(data)).map_err(|e| format!("yankit.fs: {name}: {e}"))
    }

    /// Returns whether the file existed.
    pub fn remove(&self, name: &str) -> Result<bool> {
        let path = self.path(name)?;
        if Self::size(&path)?.is_none() {
            return Ok(false);
        }
        std::fs::remove_file(&path).map(|()| true).map_err(|e| format!("yankit.fs: {name}: {e}"))
    }
}

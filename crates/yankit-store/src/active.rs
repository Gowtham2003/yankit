//! Which history is in use, and changing between a plain and an encrypted one.
//!
//! The first history is `yankit.db` and `blobs/` in the data directory itself.
//! Converting writes a complete new one to `history-<id>/`, compares it with
//! the old one, and then replaces `active.json`, which names the one in use.
//! A crash before that leaves the old one in use. The old one is never
//! changed or deleted here.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::{Error, Key, Result, Store, crypt, set_private};

const FILE: &str = "active.json";
const PREFIX: &str = "history-";
const PARTIAL: &str = ".partial";

/// The contents of `active.json`. Without the file: the first history.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Active {
    /// Directory in the data directory; `None` is the data directory itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// [`Key::check`] of its key; `None` if it is not encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_check: Option<String>,
}

impl Active {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Falling back to the first history would record new copies
                // there, unencrypted and without anyone noticing.
                if let Some(dir) = histories(data_dir)?.into_iter().find(|d| !d.ends_with(PARTIAL)) {
                    return Err(Error::Damaged(format!(
                        "{} is missing, but there is a history in {}",
                        path.display(),
                        data_dir.join(dir).display()
                    )));
                }
                return Ok(Self::default());
            }
            Err(e) => return Err(e.into()),
        };
        let active: Self = serde_json::from_str(&text).map_err(|e| Error::Damaged(format!("{}: {e}", path.display())))?;
        if let Some(dir) = &active.dir {
            if !dir.starts_with(PREFIX) || dir.contains('/') {
                return Err(Error::Damaged(format!("{}: unexpected directory {dir:?}", path.display())));
            }
            // The switch happened, but not yet the renaming after it.
            let (partial, full) = (data_dir.join(format!("{dir}{PARTIAL}")), data_dir.join(dir));
            if !full.exists() && partial.exists() {
                std::fs::rename(&partial, &full)?;
                sync(data_dir)?;
            }
            if !full.join("yankit.db").exists() {
                return Err(Error::Damaged(format!("the history {} is missing", full.display())));
            }
        }
        Ok(active)
    }

    pub fn encrypted(&self) -> bool {
        self.key_check.is_some()
    }

    fn path(&self, data_dir: &Path) -> PathBuf {
        self.dir.as_ref().map_or_else(|| data_dir.to_path_buf(), |d| data_dir.join(d))
    }

    fn save(&self, data_dir: &Path) -> Result<()> {
        let tmp = data_dir.join(format!("{FILE}.tmp"));
        let mut f = File::create(&tmp)?;
        f.write_all(serde_json::to_string_pretty(self).expect("plain data").as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, data_dir.join(FILE))?;
        sync(data_dir)
    }
}

/// Names of all `history-*` directories.
fn histories(data_dir: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(data_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r?,
    };
    let names = entries.flatten().filter_map(|e| e.file_name().into_string().ok());
    Ok(names.filter(|n| n.starts_with(PREFIX)).collect())
}

/// Make sure a file, or the names in a directory, are on the disk.
pub(crate) fn sync(path: &Path) -> Result<()> {
    Ok(File::open(path)?.sync_all()?)
}

impl Store {
    /// Open the history in use. An encrypted one needs its key, and is never
    /// replaced by a new one if it cannot be opened.
    pub fn open_active(data_dir: &Path, key: Option<&Key>) -> Result<Self> {
        let active = Active::load(data_dir)?;
        let dir = active.path(data_dir);
        let key = match (&active.key_check, key) {
            (None, _) => None,
            (Some(_), None) => return Err(Error::Locked),
            (Some(check), Some(k)) if *check != k.check() => return Err(Error::WrongKey),
            (Some(_), k) => k,
        };
        Self::open_with(&dir, key)
    }

    /// Write this history again, encrypted with `key` or plain, compare the
    /// two, and make the new one the history in use. Returns it.
    ///
    /// The caller must have stored `key` safely before. This store must be the
    /// one in use, and must not be written to anymore afterwards.
    pub fn convert(&self, data_dir: &Path, key: Option<&Key>) -> Result<Store> {
        self.convert_steps(data_dir, key, &mut |_| {})
    }

    /// `step` is called between the steps, so tests can look at what a crash
    /// would leave behind.
    pub(crate) fn convert_steps(&self, data_dir: &Path, key: Option<&Key>, step: &mut dyn FnMut(&str)) -> Result<Store> {
        // Left by a crash: never in use, as active.json does not name them.
        let active = Active::load(data_dir)?;
        for name in histories(data_dir)?.iter().filter(|n| n.ends_with(PARTIAL)) {
            std::fs::remove_dir_all(data_dir.join(name))?;
        }
        let name = format!("{PREFIX}{}", crypt::random_id()?);
        let partial = data_dir.join(format!("{name}{PARTIAL}"));
        let new = Active { dir: Some(name.clone()), key_check: key.map(Key::check) };
        let written = self.write_copy(&partial, key, step).and_then(|()| {
            step("compared");
            new.save(data_dir)
        });
        if let Err(e) = written {
            // Unless the switch happened after all, the copy is of no use.
            if Active::load(data_dir).is_ok_and(|a| a == active) {
                let _ = std::fs::remove_dir_all(&partial);
            }
            return Err(e);
        }
        step("switched");
        Self::open_active(data_dir, key) // renames the directory
    }

    fn write_copy(&self, dir: &Path, key: Option<&Key>, step: &mut dyn FnMut(&str)) -> Result<()> {
        std::fs::create_dir(dir)?;
        set_private(dir);
        step("started");
        let db = dir.join("yankit.db");
        let sql_key = key.map(Key::sql);
        let to = db.to_str().ok_or_else(|| Error::Damaged(format!("{}: not UTF-8", db.display())))?;
        self.conn.execute("ATTACH DATABASE ?1 AS copy KEY ?2", [to, sql_key.as_ref().map_or("", |k| k.as_str())])?;
        let exported = self.conn.query_row("SELECT sqlcipher_export('copy')", [], |_| Ok(())).and_then(|()| {
            let version: i64 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            self.conn.execute_batch(&format!("PRAGMA copy.user_version = {version}"))
        });
        let detached = self.conn.execute_batch("DETACH DATABASE copy");
        exported?;
        detached?;
        step("exported");

        {
            let copy = Store::open_with(dir, key)?;
            // Large contents get new names. No name can be both an old and a
            // new one of another content, as they are hashes.
            for old in self.blob_names()? {
                let new = copy.write_blob(&self.read_blob(&old)?)?;
                copy.conn.execute("UPDATE representations SET blob_hash = ?2 WHERE blob_hash = ?1", [&old, &new])?;
                sync(&copy.blob_path(&new))?;
                sync(copy.blob_path(&new).parent().expect("blob path has a parent"))?;
                step("blob");
            }
        } // closing it empties the write-ahead log into the database

        let copy = Store::open_with(dir, key)?;
        self.compare(&copy)?;
        drop(copy);
        sync(&db)?;
        sync(&dir.join("blobs"))?;
        sync(dir)
    }

    pub(crate) fn blob_names(&self) -> Result<Vec<String>> {
        let mut q = self.conn.prepare("SELECT DISTINCT blob_hash FROM representations WHERE blob_hash IS NOT NULL")?;
        Ok(q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Fail unless both histories hold the same, down to every content.
    fn compare(&self, other: &Store) -> Result<()> {
        let differs = |what: &str| Error::Damaged(format!("the copy of the history differs from it ({what})"));
        let sound: String = other.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if sound != "ok" {
            return Err(differs(&sound));
        }
        for table in ["entries", "entry_tags", "entry_notes", "entry_image_text", "entry_codes", "entry_keys", "entries_fts_content", "entry_locks", "vault", "hidden_groups", "hidden_entries"] {
            if digest(&self.conn, table)? != digest(&other.conn, table)? {
                return Err(differs(table));
            }
        }
        let reps = |s: &Store| -> Result<Vec<(i64, String)>> {
            let mut q = s.conn.prepare("SELECT entry_id, mime FROM representations ORDER BY 1, 2")?;
            Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
        };
        let all = reps(self)?;
        if all != reps(other)? {
            return Err(differs("formats"));
        }
        for (id, mime) in all {
            if self.load(id, &mime)? != other.load(id, &mime)? {
                return Err(differs(&format!("{mime} of entry {id}")));
            }
        }
        Ok(())
    }
}

/// A hash of all rows of a table, with the types and lengths of its values.
fn digest(conn: &Connection, table: &str) -> Result<blake3::Hash> {
    use rusqlite::types::ValueRef;
    let order = if table == "entry_locks" { "1" } else { "1, 2" };
    let mut q = conn.prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))?;
    let columns = q.column_count();
    let mut h = blake3::Hasher::new();
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        for i in 0..columns {
            let (kind, bytes): (u8, &[u8]) = match row.get_ref(i)? {
                ValueRef::Null => (0, &[]),
                ValueRef::Integer(n) => (1, &n.to_le_bytes()),
                ValueRef::Real(n) => (2, &n.to_le_bytes()),
                ValueRef::Text(t) => (3, t),
                ValueRef::Blob(b) => (4, b),
            };
            h.update(&[kind]).update(&(bytes.len() as u64).to_le_bytes()).update(bytes);
        }
    }
    Ok(h.finalize())
}

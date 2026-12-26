//! Entries that were just deleted, for undo.
//!
//! They leave the database at once. Until [`Store::expire`] their rows are
//! only in memory, and their large contents in `blobs/trash/`, which is also
//! emptied when a history is opened.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{OptionalExtension, params, params_from_iter, types::Value};

use crate::{Result, Store};

/// More than this is not kept in memory; such a deletion is final.
const LIMIT: usize = 64 << 20;

/// Everything stored about an entry, by its id in the first column.
const TABLES: [(&str, &str, &str); 9] = [
    ("entries", "*", "id"),
    ("representations", "*", "entry_id"),
    ("entry_tags", "*", "entry_id"),
    ("entry_notes", "*", "entry_id"),
    ("entry_image_text", "*", "entry_id"),
    ("entry_codes", "*", "entry_id"),
    ("entry_keys", "*", "entry_id"),
    ("entries_fts", "rowid, content", "rowid"),
    ("entry_locks", "*", "entry_id"),
];

/// Of `entry_keys` in [`TABLES`].
const KEYS: usize = 6;

pub(crate) struct Trash {
    at: Instant,
    /// For each entry and each of [`TABLES`], its rows.
    entries: Vec<[Vec<Vec<Value>>; TABLES.len()]>,
    blobs: Vec<String>,
}

pub(crate) fn dir(blob_dir: &Path) -> PathBuf {
    blob_dir.join("trash")
}

impl Store {
    /// Delete entries so that [`Self::undelete`] can bring them back. Returns
    /// those that existed, and whether that is possible.
    pub fn trash(&mut self, ids: &[i64]) -> Result<(Vec<i64>, bool)> {
        self.trash_up_to(ids, LIMIT)
    }

    pub(crate) fn trash_up_to(&mut self, ids: &[i64], limit: usize) -> Result<(Vec<i64>, bool)> {
        let mut entries = Vec::new();
        let mut size = 0;
        for id in ids {
            let mut rows: [Vec<Vec<Value>>; TABLES.len()] = Default::default();
            for ((table, columns, key), rows) in TABLES.iter().zip(&mut rows) {
                let mut q = self.conn.prepare_cached(&format!("SELECT {columns} FROM {table} WHERE {key} = ?1"))?;
                let n = q.column_count();
                let mut found = q.query([id])?;
                while let Some(r) = found.next()? {
                    let row = (0..n).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Value>>>()?;
                    size += row
                        .iter()
                        .map(|v| match v {
                            Value::Text(t) => t.len(),
                            Value::Blob(b) => b.len(),
                            _ => 8,
                        })
                        .sum::<usize>();
                    rows.push(row);
                }
            }
            if size > limit {
                return Ok((self.delete(ids)?, false));
            }
            if !rows[0].is_empty() {
                entries.push(rows);
            }
        }
        if entries.is_empty() {
            return Ok((Vec::new(), false));
        }

        // A second name for each file: another entry may use it, too.
        let dir = dir(&self.blob_dir);
        let mut blobs = Vec::new();
        for row in entries.iter().flat_map(|e| &e[1]) {
            let Value::Text(hash) = &row[3] else { continue }; // blob_hash
            blobs.push(hash.clone());
            let linked = std::fs::create_dir_all(&dir).and_then(|()| std::fs::hard_link(self.blob_path(hash), dir.join(hash)));
            if linked.is_err_and(|e| e.kind() != std::io::ErrorKind::AlreadyExists) {
                // Deleting matters more than undoing it.
                self.drop_files(&blobs);
                return Ok((self.delete(ids)?, false));
            }
        }
        let trash = Trash { at: Instant::now(), entries, blobs };
        match self.delete(ids) {
            Ok(deleted) => {
                self.trash.push(trash);
                Ok((deleted, true))
            }
            Err(e) => {
                self.drop_files(&trash.blobs);
                Err(e)
            }
        }
    }

    /// Like [`Self::clear`], but it can be undone.
    pub fn trash_all(&mut self, keep_pinned: bool) -> Result<(Vec<i64>, bool)> {
        let ids = self.clearable(keep_pinned)?;
        self.trash(&ids)
    }

    /// Bring back what was deleted last. An entry that was copied again
    /// meanwhile only gets its tags, note and pin back. Returns the ids, which
    /// may be new ones; `None` if there is nothing to undo.
    pub fn undelete(&mut self) -> Result<Option<Vec<i64>>> {
        let Some(trash) = self.trash.pop() else { return Ok(None) };
        match self.put_back(&trash) {
            Ok(ids) => {
                self.found.get_mut().take(); // results of a search without them
                self.drop_files(&trash.blobs);
                Ok(Some(ids))
            }
            Err(e) => {
                self.trash.push(trash);
                Err(e)
            }
        }
    }

    fn put_back(&self, trash: &Trash) -> Result<Vec<i64>> {
        for hash in &trash.blobs {
            let (from, to) = (dir(&self.blob_dir).join(hash), self.blob_path(hash));
            std::fs::create_dir_all(to.parent().expect("blob path has a parent"))?;
            if !to.exists() {
                std::fs::hard_link(from, to)?;
            }
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut ids = Vec::new();
        for tables in &trash.entries {
            let entry = &tables[0][0];
            let same: Option<i64> = tx.query_row("SELECT id FROM entries WHERE hash = ?1", [&entry[1]], |r| r.get(0)).optional()?;
            let id = match same {
                Some(id) => {
                    tx.execute(
                        "UPDATE entries SET (pinned, pin_pos) = (SELECT ?2, ?3) WHERE id = ?1 AND pinned = 0",
                        params![id, entry[10], entry[11]],
                    )?;
                    id
                }
                None => {
                    // SQLite may have given its id to a new entry.
                    let taken: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM entries WHERE id = ?1)", [&entry[0]], |r| r.get(0))?;
                    let mut row = entry.clone();
                    if taken {
                        row[0] = Value::Null;
                    }
                    insert(&tx, "INSERT INTO entries", &row)?;
                    tx.last_insert_rowid()
                }
            };
            for ((table, columns, _), rows) in TABLES.iter().zip(tables).skip(1) {
                if same.is_some() && !matches!(*table, "entry_tags" | "entry_notes" | "entry_keys") {
                    continue;
                }
                let into = match *columns {
                    "*" => format!("INSERT OR IGNORE INTO {table}"),
                    c => format!("INSERT INTO {table} ({c})"),
                };
                for row in rows {
                    let mut row = row.clone();
                    row[0] = Value::Integer(id);
                    insert(&tx, &into, &row)?;
                }
            }
            ids.push(id);
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Forget what was deleted at least `age` ago. Returns when to come back
    /// for the rest.
    pub fn expire(&mut self, age: Duration) -> Option<Duration> {
        let mut gone = Vec::new();
        self.trash.retain_mut(|t| {
            let keep = t.at.elapsed() < age;
            if !keep {
                gone.append(&mut t.blobs);
            }
            keep
        });
        self.drop_files(&gone);
        self.trash.first().map(|t| age.saturating_sub(t.at.elapsed()))
    }

    pub(crate) fn trashed_slots(&self) -> impl Iterator<Item = String> {
        let keys = self.trash.iter().flat_map(|t| &t.entries).flat_map(|e| &e[KEYS]);
        keys.filter_map(|row| if let Value::Text(slot) = &row[1] { Some(slot.clone()) } else { None })
    }

    /// Remove files from the trash that nothing in it needs.
    fn drop_files(&self, blobs: &[String]) {
        for hash in blobs {
            if !self.trash.iter().any(|t| t.blobs.contains(hash)) {
                let _ = std::fs::remove_file(dir(&self.blob_dir).join(hash));
            }
        }
    }
}

fn insert(conn: &rusqlite::Connection, into: &str, row: &[Value]) -> Result<()> {
    let marks = vec!["?"; row.len()].join(", ");
    conn.prepare_cached(&format!("{into} VALUES ({marks})"))?.execute(params_from_iter(row))?;
    Ok(())
}

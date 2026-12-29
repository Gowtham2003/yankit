//! History store: SQLite in WAL mode with an FTS5 trigram index
//! for substring search, plus a content-addressed directory for large blobs.
//!
//! The store is synchronous and single-connection; the daemon serializes access.
//! Timestamps are Unix milliseconds supplied by the caller (testable, monotonic
//! enough for ordering).

mod active;
mod crypt;
mod hidden;
pub mod near;
mod pattern;
mod trash;
mod vault;

pub use active::Active;
pub use crypt::{Key, random_id};
pub use hidden::is_hidden_id;
pub use vault::{Cost, SEALED, Vault};

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use yankit_proto::{Entry, EntrySummary, Kind, ListParams, ListResult, Origin, TagInfo};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};

/// Representations larger than this are stored as files under `blobs/`.
pub const INLINE_LIMIT: usize = 64 * 1024;
/// At most this much text is indexed for search per entry.
pub const SEARCH_TEXT_LIMIT: usize = 64 * 1024;

/// 1: yankit 0.1. 2: hidden groups.
const SCHEMA_VERSION: i64 = 2;

/// Entries that limits and `clear` may delete: not pinned or locked, and without a key, a note
/// or tags from the user. Tags from capture hooks (`auto`) do not protect an entry, or
/// a hook that tags every link would let the history grow without limit.
const UNPROTECTED: &str =
    "pinned = 0 AND NOT EXISTS (SELECT 1 FROM entry_tags t WHERE t.entry_id = entries.id AND t.auto = 0)
     AND NOT EXISTS (SELECT 1 FROM entry_notes n WHERE n.entry_id = entries.id)
     AND NOT EXISTS (SELECT 1 FROM entry_keys k WHERE k.entry_id = entries.id)
     AND id NOT IN (SELECT entry_id FROM entry_locks)";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("the database has version {0}, but this yankit needs version {SCHEMA_VERSION}; it was not changed")]
    OtherSchema(i64),
    #[error("{0}")]
    Pattern(String),
    #[error("the history is encrypted and needs its key")]
    Locked,
    #[error("this is not the key of the history")]
    WrongKey,
    #[error("this is not a complete recovery key; check it for typing mistakes")]
    BadRecoveryKey,
    #[error("{0}")]
    Damaged(String),
    #[error("the password is not right")]
    WrongPassword,
    /// About locked entries.
    #[error("{0}")]
    Vault(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A fully prepared entry, ready to store.
#[derive(Debug, Clone)]
pub struct NewEntry {
    pub kind: Kind,
    /// Single-line preview for list rows.
    pub preview: String,
    /// Text indexed for search (truncated to [`SEARCH_TEXT_LIMIT`]).
    pub search_text: String,
    /// Identity for deduplication (see `yankitd::ingest`).
    pub hash: [u8; 32],
    pub reps: Vec<(String, Vec<u8>)>,
    pub source_url: Option<String>,
    pub origin: Origin,
    /// Normalized tags added by capture hooks.
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InsertOutcome {
    Inserted(EntrySummary),
    /// The same content already existed; its recency and use count were bumped.
    Bumped(EntrySummary),
}

impl InsertOutcome {
    pub fn summary(&self) -> &EntrySummary {
        match self {
            InsertOutcome::Inserted(s) | InsertOutcome::Bumped(s) => s,
        }
    }
}

/// An entry with everything an export keeps.
pub struct Exported {
    pub summary: EntrySummary,
    /// Place among the pins.
    pub pin: Option<i64>,
    /// The user's tags, without those of scripts.
    pub tags: Vec<String>,
    pub auto_tags: Vec<String>,
    pub reps: Vec<(String, Vec<u8>)>,
}

/// What an imported entry had besides its content.
#[derive(Debug, Clone, Default)]
pub struct Restore {
    pub created: i64,
    pub last_used: i64,
    pub use_count: i64,
    pub pinned: bool,
    /// The user's tags. Those of scripts are in [`NewEntry::tags`].
    pub tags: Vec<String>,
    pub note: Option<String>,
}

impl Restore {
    /// Limits do not remove the entry (see `UNPROTECTED`).
    pub fn protects(&self) -> bool {
        self.pinned || !self.tags.is_empty() || self.note.is_some()
    }
}

/// Raw data of one stored representation.
#[derive(Debug, Clone, PartialEq)]
pub enum RepData {
    Inline(Vec<u8>),
    File(PathBuf),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Retention {
    pub max_entries: Option<u64>,
    pub max_total_bytes: Option<u64>,
    pub max_age_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoreStats {
    pub entries: u64,
    pub pinned: u64,
    pub total_bytes: u64,
    pub db_bytes: u64,
    pub blob_bytes: u64,
}

/// Type, data if small, and otherwise the name of its file.
type PlacedRep = (String, Option<Vec<u8>>, Option<String>);

pub struct Store {
    conn: Connection,
    blob_dir: PathBuf,
    /// Encrypts the blobs; `None` if this history is not encrypted.
    key: Option<Key>,
    /// The last regex search, so that its later pages neither repeat nor skip
    /// entries: its parameters (without the page), its hits, if incomplete.
    found: RefCell<Option<(ListParams, Vec<i64>, bool)>>,
    /// Deletions that can be undone, the last one last.
    trash: Vec<trash::Trash>,
}

const SUMMARY_COLUMNS: &str =
    "e.id, e.kind, e.preview, e.source_url, e.created_at, e.last_used_at, e.use_count, e.pinned, e.size_bytes, e.origin,
     (SELECT group_concat(t.tag, ' ') FROM entry_tags t WHERE t.entry_id = e.id),
     (SELECT note FROM entry_notes n WHERE n.entry_id = e.id),
     (SELECT key FROM entry_keys k WHERE k.entry_id = e.id),
     e.id IN (SELECT entry_id FROM entry_locks)";

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<EntrySummary> {
    let kind: String = row.get(1)?;
    let tags: Option<String> = row.get(10)?;
    let mut tags: Vec<String> = tags.iter().flat_map(|t| t.split_whitespace()).map(str::to_owned).collect();
    tags.sort_unstable();
    Ok(EntrySummary {
        id: row.get(0)?,
        kind: Kind::parse(&kind).unwrap_or(Kind::Other),
        preview: row.get(2)?,
        source_url: row.get(3)?,
        created_at: row.get(4)?,
        last_used_at: row.get(5)?,
        use_count: row.get(6)?,
        pinned: row.get(7)?,
        size_bytes: row.get(8)?,
        origin: origin_from(row.get(9)?),
        tags,
        note: row.get(11)?,
        key: row.get(12)?,
        snippet: None,
        similar: false,
        locked: row.get(13)?,
        hidden: false,
    })
}

fn origin_code(o: Origin) -> i64 {
    match o {
        Origin::Clipboard => 0,
        Origin::Primary => 1,
    }
}

fn origin_from(code: i64) -> Origin {
    if code == 1 { Origin::Primary } else { Origin::Clipboard }
}

/// Preferred text representations, best first.
const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

impl Store {
    /// Open (creating if needed) `dir/yankit.db` and `dir/blobs/`.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_with(dir, None)
    }

    fn open_with(dir: &Path, key: Option<&Key>) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        set_private(dir);
        let path = dir.join("yankit.db");
        let conn = Connection::open(&path)?;
        if let Some(key) = key {
            // It would write to the standard error output by itself.
            conn.pragma_update(None, "cipher_log_level", "NONE")?;
            conn.pragma_update(None, "key", key.sql().as_str())?;
        }
        // The first access is what notices a wrong key or a damaged file.
        match conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())) {
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) => {
                return Err(Error::Damaged(format!("{} is damaged or encrypted with another key", path.display())));
            }
            r => r?,
        }
        Self::init(conn, dir.join("blobs"), key.cloned())
    }

    pub fn encrypted(&self) -> bool {
        self.key.is_some()
    }

    /// In-memory database with blobs in `blob_dir` (tests, benchmarks).
    pub fn open_in_memory(blob_dir: &Path) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, blob_dir.to_path_buf(), None)
    }

    fn init(conn: Connection, blob_dir: PathBuf, key: Option<Key>) -> Result<Self> {
        std::fs::create_dir_all(&blob_dir)?;
        // Deleted before the last end; undo does not reach that far back.
        match std::fs::remove_dir_all(trash::dir(&blob_dir)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?; // no readable text in temporary files
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let store = Self { conn, blob_dir, key, found: RefCell::new(None), trash: Vec::new() };
        store.create_tables()?;
        Ok(store)
    }

    fn create_tables(&self) -> Result<()> {
        match self.conn.pragma_query_value(None, "user_version", |r| r.get(0))? {
            0 => Ok(self.conn.execute_batch(include_str!("schema.sql"))?),
            SCHEMA_VERSION => Ok(()),
            1 => {
                self.backup(1)?; // yankit 0.1 cannot open the new one
                Ok(self.conn.execute_batch(include_str!("upgrade-2.sql"))?)
            }
            other => Err(Error::OtherSchema(other)),
        }
    }

    /// Copy the database to `yankit.db.v<version>-backup` next to it, once.
    fn backup(&self, version: i64) -> Result<()> {
        let Some(db) = self.conn.path().filter(|p| !p.is_empty()) else { return Ok(()) };
        let target = PathBuf::from(format!("{db}.v{version}-backup"));
        if target.exists() {
            return Ok(());
        }
        let tmp = PathBuf::from(format!("{db}.v{version}-backup.tmp"));
        match std::fs::remove_file(&tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        // Only for the user from the start; SQLite fills an empty file.
        std::os::unix::fs::OpenOptionsExt::mode(std::fs::OpenOptions::new().write(true).create_new(true), 0o600).open(&tmp)?;
        self.conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
        active::sync(&tmp)?;
        std::fs::rename(&tmp, &target)?;
        Ok(())
    }

    // ------------------------------------------------------------ writes

    /// Insert `entry`, or bump the existing entry with the same hash.
    ///
    /// Copying content that was first seen as a mouse selection promotes the
    /// entry to `Origin::Clipboard`.
    pub fn insert(&mut self, entry: NewEntry, now: i64) -> Result<InsertOutcome> {
        if let Some(id) = self.find_by_hash(&entry.hash)? {
            self.conn.execute(
                "UPDATE entries SET last_used_at = ?2, use_count = use_count + 1, origin = min(origin, ?3)
                 WHERE id = ?1",
                params![id, now, origin_code(entry.origin)],
            )?;
            add_auto_tags(&self.conn, id, &entry.tags)?;
            return Ok(InsertOutcome::Bumped(self.summary(id)?.expect("row exists")));
        }

        // Write blobs first; an aborted insert only leaves orphans for GC.
        let size: i64 = entry.reps.iter().map(|(_, d)| d.len() as i64).sum();
        let rows = self.place(entry.reps)?;

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO entries (hash, kind, preview, source_url, origin, size_bytes, created_at, last_used_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                &entry.hash[..],
                entry.kind.as_str(),
                entry.preview,
                entry.source_url,
                origin_code(entry.origin),
                size,
                now
            ],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt =
                tx.prepare("INSERT INTO representations (entry_id, mime, data, blob_hash) VALUES (?1, ?2, ?3, ?4)")?;
            for (mime, data, blob) in &rows {
                stmt.execute(params![id, mime, data, blob])?;
            }
        }
        let search = truncate_bytes(&entry.search_text, SEARCH_TEXT_LIMIT);
        tx.execute("INSERT INTO entries_fts (rowid, content) VALUES (?1, ?2)", params![id, search])?;
        add_auto_tags(&tx, id, &entry.tags)?;
        tx.commit()?;
        Ok(InsertOutcome::Inserted(self.summary(id)?.expect("row exists")))
    }

    /// Insert an entry with its original timestamps (history import). An
    /// existing entry with the same content keeps the later `last_used_at`,
    /// the earlier `created_at`, and becomes pinned if `pinned`.
    pub fn import(&mut self, entry: NewEntry, created: i64, last_used: i64, pinned: bool) -> Result<InsertOutcome> {
        if let Some(id) = self.find_by_hash(&entry.hash)? {
            self.conn.execute(
                "UPDATE entries SET created_at = min(created_at, ?2), last_used_at = max(last_used_at, ?3)
                 WHERE id = ?1",
                params![id, created, last_used],
            )?;
            if pinned {
                self.set_pinned(id, true)?;
            }
            return Ok(InsertOutcome::Bumped(self.summary(id)?.expect("row exists")));
        }
        let id = match self.insert(entry, last_used)? {
            InsertOutcome::Inserted(s) => s.id,
            InsertOutcome::Bumped(s) => s.id,
        };
        self.conn.execute("UPDATE entries SET created_at = ?2 WHERE id = ?1", params![id, created])?;
        if pinned {
            self.set_pinned(id, true)?;
        }
        Ok(InsertOutcome::Inserted(self.summary(id)?.expect("row exists")))
    }

    /// Insert an exported entry, or add what it had to the same entry here.
    /// Also returns whether it is pinned now and was not before.
    pub fn restore(&mut self, entry: NewEntry, r: &Restore) -> Result<(InsertOutcome, bool)> {
        let was_pinned = match self.find_by_hash(&entry.hash)? {
            Some(id) => self.summary(id)?.is_some_and(|s| s.pinned),
            None => false,
        };
        let auto_tags = entry.tags.clone();
        let outcome = self.import(entry, r.created, r.last_used, r.pinned)?;
        let id = outcome.summary().id;
        self.conn.execute("UPDATE entries SET use_count = max(use_count, ?2) WHERE id = ?1", params![id, r.use_count])?;
        add_auto_tags(&self.conn, id, &auto_tags)?;
        for tag in &r.tags {
            self.set_tag(&[id], tag, true)?;
        }
        if let Some(note) = &r.note {
            self.conn.execute(
                "INSERT INTO entry_notes (entry_id, note, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET note = note || char(10) || excluded.note WHERE instr(note, excluded.note) = 0",
                params![id, note, r.last_used],
            )?;
        }
        let now = self.summary(id)?.expect("row exists");
        Ok(match outcome {
            InsertOutcome::Inserted(_) => (InsertOutcome::Inserted(now), r.pinned),
            InsertOutcome::Bumped(_) => (InsertOutcome::Bumped(now), r.pinned && !was_pinned),
        })
    }

    /// Put these pins in this order, in the places they have among all pins.
    pub fn order_pins(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let mut places = Vec::new();
        for id in ids {
            let place: Option<Option<i64>> =
                tx.query_row("SELECT pin_pos FROM entries WHERE id = ?1", [id], |r| r.get(0)).optional()?;
            if let Some(place) = place.flatten() {
                places.push((*id, place));
            }
        }
        let mut order: Vec<i64> = places.iter().map(|(_, p)| *p).collect();
        order.sort_unstable();
        for ((id, _), place) in places.iter().zip(order) {
            tx.execute("UPDATE entries SET pin_pos = ?2 WHERE id = ?1", params![id, place])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Mark an entry as just used (copied from history).
    pub fn touch(&mut self, id: i64, now: i64) -> Result<Option<EntrySummary>> {
        self.conn.execute(
            "UPDATE entries SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1",
            params![id, now],
        )?;
        self.summary(id)
    }

    /// A newly pinned entry goes after the other pins.
    pub fn set_pinned(&mut self, id: i64, pinned: bool) -> Result<Option<EntrySummary>> {
        self.conn.execute(
            "UPDATE entries SET pinned = ?2, pin_pos = CASE WHEN ?2 THEN
               coalesce(pin_pos, (SELECT coalesce(max(pin_pos), 0) + 1 FROM entries WHERE pinned = 1)) END
             WHERE id = ?1",
            params![id, pinned],
        )?;
        self.summary(id)
    }

    /// Pin `to` in the place of the pinned entry `from`, which it replaces.
    pub fn move_pin(&mut self, from: i64, to: i64) -> Result<Option<EntrySummary>> {
        self.conn.execute(
            "UPDATE entries SET pinned = 1, pin_pos = (SELECT pin_pos FROM entries WHERE id = ?1) WHERE id = ?2",
            params![from, to],
        )?;
        self.summary(to)
    }

    /// Move the pin `id` to the place of the pin `to`, shifting those between.
    /// Returns all pins in their new order; `None` if one of the two is not pinned.
    pub fn place_pin(&mut self, id: i64, to: i64) -> Result<Option<Vec<i64>>> {
        let mut order = self.ids("SELECT id FROM entries WHERE pinned = 1 ORDER BY pin_pos, last_used_at DESC, id DESC", [])?;
        let place = |x| order.iter().position(|i| *i == x);
        let (Some(from), Some(at)) = (place(id), place(to)) else { return Ok(None) };
        order.remove(from);
        order.insert(at, id);
        let tx = self.conn.transaction()?;
        for (id, pos) in order.iter().zip(1i64..) {
            tx.execute("UPDATE entries SET pin_pos = ?2 WHERE id = ?1 AND pin_pos IS NOT ?2", params![id, pos])?;
        }
        tx.commit()?;
        Ok(Some(order))
    }

    /// Add or remove a (normalized) tag; returns the entries that exist.
    pub fn set_tag(&mut self, ids: &[i64], tag: &str, on: bool) -> Result<Vec<EntrySummary>> {
        let tx = self.conn.transaction()?;
        for id in ids {
            if on {
                tx.execute(
                    "INSERT INTO entry_tags (entry_id, tag) SELECT id, ?2 FROM entries WHERE id = ?1
                     ON CONFLICT DO UPDATE SET auto = 0",
                    params![id, tag],
                )?;
            } else {
                tx.execute("DELETE FROM entry_tags WHERE entry_id = ?1 AND tag = ?2", params![id, tag])?;
            }
        }
        tx.commit()?;
        ids.iter().filter_map(|&id| self.summary(id).transpose()).collect()
    }

    /// Give entry `to` the tags of `from` as well.
    pub fn copy_tags(&mut self, from: i64, to: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO entry_tags (entry_id, tag, auto) SELECT ?2, tag, auto FROM entry_tags WHERE entry_id = ?1
             ON CONFLICT DO UPDATE SET auto = min(auto, excluded.auto)",
            params![from, to],
        )?;
        Ok(())
    }

    /// Set the note of an entry; empty removes it.
    pub fn set_note(&mut self, id: i64, note: &str, now: i64) -> Result<Option<EntrySummary>> {
        if note.is_empty() {
            self.conn.execute("DELETE FROM entry_notes WHERE entry_id = ?1", [id])?;
        } else {
            self.conn.execute(
                "INSERT INTO entry_notes (entry_id, note, updated_at) SELECT id, ?2, ?3 FROM entries WHERE id = ?1
                 ON CONFLICT DO UPDATE SET note = excluded.note, updated_at = excluded.updated_at",
                params![id, note, now],
            )?;
        }
        self.summary(id)
    }

    /// Give `to` the note of `from`, after its own if it has a different one.
    pub fn copy_note(&mut self, from: i64, to: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO entry_notes (entry_id, note, updated_at) SELECT ?2, note, updated_at FROM entry_notes WHERE entry_id = ?1
             ON CONFLICT DO UPDATE SET note = note || char(10) || excluded.note WHERE instr(note, excluded.note) = 0",
            params![from, to],
        )?;
        Ok(())
    }

    /// The slot of an entry's key, if it has one.
    pub fn key_slot(&self, id: i64) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT slot FROM entry_keys WHERE entry_id = ?1", [id], |r| r.get(0)).optional()?)
    }

    pub fn entry_of_slot(&self, slot: &str) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT entry_id FROM entry_keys WHERE slot = ?1", [slot], |r| r.get(0)).optional()?)
    }

    /// All entries with a key, by their slots.
    pub fn keyed(&self) -> Result<Vec<(String, EntrySummary)>> {
        let sql = format!("SELECT {SUMMARY_COLUMNS}, k.slot FROM entry_keys k JOIN entries e ON e.id = k.entry_id ORDER BY k.key");
        let mut q = self.conn.prepare(&sql)?;
        Ok(q.query_map([], |r| Ok((r.get(14)?, summary_from_row(r)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Slots in use, and those that `undelete` may bring back.
    pub fn slots(&self) -> Result<Vec<String>> {
        let mut slots: Vec<String> = self.keyed()?.into_iter().map(|(s, _)| s).collect();
        slots.extend(self.trashed_slots());
        Ok(slots)
    }

    pub fn set_key(&mut self, id: i64, slot: &str, key: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO entry_keys (entry_id, slot, key) VALUES (?1, ?2, ?3)", params![id, slot, key])?;
        Ok(())
    }

    /// Returns the entry that had it.
    pub fn remove_key(&mut self, slot: &str) -> Result<Option<EntrySummary>> {
        let Some(id) = self.entry_of_slot(slot)? else { return Ok(None) };
        self.conn.execute("DELETE FROM entry_keys WHERE slot = ?1", [slot])?;
        self.summary(id)
    }

    /// Give the key of one entry to another, unless that has one.
    pub fn move_key(&mut self, from: i64, to: i64) -> Result<()> {
        self.conn.execute("UPDATE OR IGNORE entry_keys SET entry_id = ?2 WHERE entry_id = ?1", params![from, to])?;
        Ok(())
    }

    /// The most recently used image that `engine` has not read.
    pub fn next_unread_image(&self, engine: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT e.id FROM entries e LEFT JOIN entry_image_text t ON t.entry_id = e.id
                 WHERE e.kind = 'image' AND t.engine IS NOT ?1 ORDER BY e.last_used_at DESC, e.id DESC LIMIT 1",
                [engine],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Remember the text in an image, or (`None`) that it could not be read.
    /// It is searched like the text of an entry. `None` if there is no such entry.
    pub fn set_image_text(&mut self, id: i64, engine: &str, text: Option<&str>, now: i64) -> Result<Option<EntrySummary>> {
        if self.is_locked(id)? {
            return Ok(None); // while it was being read
        }
        let old = self.read_text(id)?;
        let text = text.map(|t| truncate_bytes(t, SEARCH_TEXT_LIMIT));
        let new = join_read(&self.codes(id)?, text.unwrap_or_default());
        let tx = self.conn.transaction()?;
        if !replace_read(&tx, id, &old, &new)? {
            return Ok(None);
        }
        tx.execute(
            "INSERT OR REPLACE INTO entry_image_text (entry_id, text, engine, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, text, engine, now],
        )?;
        tx.commit()?;
        self.summary(id)
    }

    /// Text read in an image, if there was any.
    pub fn image_text(&self, id: i64) -> Result<Option<String>> {
        let text: Option<Option<String>> = self
            .conn
            .query_row("SELECT text FROM entry_image_text WHERE entry_id = ?1", [id], |r| r.get(0))
            .optional()?;
        Ok(text.flatten().filter(|t| !t.is_empty()))
    }

    /// The most recently used image not yet searched for QR codes.
    pub fn next_unscanned_image(&self, version: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT e.id FROM entries e LEFT JOIN entry_codes c ON c.entry_id = e.id
                 WHERE e.kind = 'image' AND c.version IS NOT ?1 ORDER BY e.last_used_at DESC, e.id DESC LIMIT 1",
                [version],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Remember what the QR codes in an image say. `None` if there is no such entry.
    pub fn set_codes(&mut self, id: i64, codes: &[String], version: i64, now: i64) -> Result<Option<EntrySummary>> {
        if self.is_locked(id)? {
            return Ok(None);
        }
        let old = self.read_text(id)?;
        let new = join_read(codes, &self.image_text(id)?.unwrap_or_default());
        let tx = self.conn.transaction()?;
        if !replace_read(&tx, id, &old, &new)? {
            return Ok(None);
        }
        tx.execute(
            "INSERT OR REPLACE INTO entry_codes (entry_id, codes, version, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, serde_json::to_string(codes).expect("plain data"), version, now],
        )?;
        tx.commit()?;
        self.summary(id)
    }

    /// What the QR codes in an image say.
    pub fn codes(&self, id: i64) -> Result<Vec<String>> {
        let codes: Option<String> =
            self.conn.query_row("SELECT codes FROM entry_codes WHERE entry_id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(codes.and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default())
    }

    /// All that was read in an image, as it is searched.
    fn read_text(&self, id: i64) -> Result<String> {
        Ok(join_read(&self.codes(id)?, &self.image_text(id)?.unwrap_or_default()))
    }

    /// Images that `engine` has read, could not read, and has not tried.
    pub fn image_text_counts(&self, engine: &str) -> Result<(u64, u64, u64)> {
        Ok(self.conn.query_row(
            "SELECT count(*) FILTER (WHERE t.engine IS ?1 AND t.text IS NOT NULL),
                    count(*) FILTER (WHERE t.engine IS ?1 AND t.text IS NULL),
                    count(*) FILTER (WHERE t.engine IS NOT ?1)
             FROM entries e LEFT JOIN entry_image_text t ON t.entry_id = e.id WHERE e.kind = 'image'",
            [engine],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)),
        )?)
    }

    /// Lowercase notes by entry, for searching. Few entries have one.
    fn notes(&self) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare_cached("SELECT entry_id, note FROM entry_notes")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?.to_lowercase())))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// All tags in use, most used first.
    pub fn tags(&self) -> Result<Vec<TagInfo>> {
        let mut stmt =
            self.conn.prepare_cached("SELECT tag, count(*) FROM entry_tags GROUP BY tag ORDER BY count(*) DESC, tag")?;
        let tags = stmt
            .query_map([], |r| Ok(TagInfo { name: r.get(0)?, count: r.get::<_, i64>(1)? as u64 }))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tags)
    }

    /// Delete entries; returns the ids that existed.
    pub fn delete(&mut self, ids: &[i64]) -> Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction()?;
        let mut deleted = Vec::new();
        let mut blobs = HashSet::new();
        {
            let mut exists = tx.prepare("SELECT 1 FROM entries WHERE id = ?1")?;
            let mut blob_q =
                tx.prepare("SELECT blob_hash FROM representations WHERE entry_id = ?1 AND blob_hash IS NOT NULL")?;
            let mut del_fts = tx.prepare("DELETE FROM entries_fts WHERE rowid = ?1")?;
            let mut del = tx.prepare("DELETE FROM entries WHERE id = ?1")?;
            for &id in ids {
                if !exists.exists(params![id])? {
                    continue;
                }
                for hash in blob_q.query_map(params![id], |r| r.get::<_, String>(0))? {
                    blobs.insert(hash?);
                }
                del_fts.execute(params![id])?;
                del.execute(params![id])?;
                deleted.push(id);
            }
        }
        tx.commit()?;
        if let Some(found) = self.found.get_mut() {
            let gone: HashSet<i64> = deleted.iter().copied().collect();
            found.1.retain(|id| !gone.contains(id));
        }
        self.drop_unused(blobs)?;
        Ok(deleted)
    }

    /// The rows of an entry's formats, with large ones written to files.
    fn place(&self, reps: Vec<(String, Vec<u8>)>) -> Result<Vec<PlacedRep>> {
        let place = |(mime, data): (String, Vec<u8>)| {
            Ok(if data.len() > INLINE_LIMIT { (mime, None, Some(self.write_blob(&data)?)) } else { (mime, Some(data), None) })
        };
        reps.into_iter().map(place).collect()
    }

    /// Remove files that no entry needs anymore.
    fn drop_unused(&self, blobs: impl IntoIterator<Item = String>) -> Result<()> {
        for hash in blobs {
            let still_used: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM representations WHERE blob_hash = ?1)",
                params![hash],
                |r| r.get(0),
            )?;
            if !still_used {
                let _ = std::fs::remove_file(self.blob_path(&hash));
            }
        }
        Ok(())
    }

    /// Delete everything but locked entries (optionally also keeping those that
    /// are pinned or were tagged by the user).
    pub fn clear(&mut self, keep_pinned: bool) -> Result<Vec<i64>> {
        let ids = self.clearable(keep_pinned)?;
        self.delete(&ids)
    }

    fn clearable(&self, keep_pinned: bool) -> Result<Vec<i64>> {
        let cond = if keep_pinned { UNPROTECTED } else { "id NOT IN (SELECT entry_id FROM entry_locks)" };
        self.ids(&format!("SELECT id FROM entries WHERE {cond}"), [])
    }

    /// Apply the retention policy; entries that are pinned or were tagged by
    /// the user are never removed.
    pub fn enforce_retention(&mut self, r: &Retention, now: i64) -> Result<Vec<i64>> {
        let mut doomed: Vec<i64> = Vec::new();
        if let Some(age) = r.max_age_ms {
            doomed.extend(self.ids(
                &format!("SELECT id FROM entries WHERE {UNPROTECTED} AND last_used_at < ?1"),
                params![now - age],
            )?);
        }
        if let Some(max) = r.max_entries {
            let count: i64 = self.conn.query_row("SELECT count(*) FROM entries", [], |r| r.get(0))?;
            let excess = count - max as i64;
            if excess > 0 {
                doomed.extend(self.ids(
                    &format!("SELECT id FROM entries WHERE {UNPROTECTED} ORDER BY last_used_at ASC, id ASC LIMIT ?1"),
                    params![excess],
                )?);
            }
        }
        if let Some(max) = r.max_total_bytes {
            let total: i64 =
                self.conn.query_row("SELECT coalesce(sum(size_bytes), 0) FROM entries", [], |r| r.get(0))?;
            let mut over = total - max as i64;
            if over > 0 {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT id, size_bytes FROM entries WHERE {UNPROTECTED} ORDER BY last_used_at ASC, id ASC"
                ))?;
                let mut rows = stmt.query([])?;
                while over > 0 {
                    let Some(row) = rows.next()? else { break };
                    doomed.push(row.get(0)?);
                    over -= row.get::<_, i64>(1)?;
                }
            }
        }
        doomed.sort_unstable();
        doomed.dedup();
        self.delete(&doomed)
    }

    // ------------------------------------------------------------ reads

    pub fn find_by_hash(&self, hash: &[u8; 32]) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT id FROM entries WHERE hash = ?1", params![&hash[..]], |r| r.get(0))
            .optional()?)
    }

    pub fn summary(&self, id: i64) -> Result<Option<EntrySummary>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {SUMMARY_COLUMNS} FROM entries e WHERE e.id = ?1"),
                params![id],
                summary_from_row,
            )
            .optional()?)
    }

    /// How many entries there are, and the size of their contents.
    pub fn usage(&self) -> Result<(u64, u64)> {
        Ok(self.conn.query_row("SELECT count(*), coalesce(sum(size_bytes), 0) FROM entries", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })?)
    }

    /// Entries to export, least recently used first.
    pub fn export_ids(&self, tag: Option<&str>, pinned: bool) -> Result<Vec<i64>> {
        self.ids(
            "SELECT id FROM entries e WHERE (?1 IS NULL OR EXISTS (SELECT 1 FROM entry_tags t WHERE t.entry_id = e.id AND t.tag = ?1))
             AND (NOT ?2 OR pinned = 1) AND id NOT IN (SELECT entry_id FROM entry_locks) ORDER BY last_used_at, id",
            params![tag, pinned],
        )
    }

    pub fn export(&self, id: i64) -> Result<Option<Exported>> {
        let Some(summary) = self.summary(id)? else { return Ok(None) };
        let pin = self.conn.query_row("SELECT pin_pos FROM entries WHERE id = ?1", [id], |r| r.get(0))?;
        let (mut tags, mut auto_tags) = (Vec::new(), Vec::new());
        let mut stmt = self.conn.prepare_cached("SELECT tag, auto FROM entry_tags WHERE entry_id = ?1 ORDER BY tag")?;
        let mut rows = stmt.query([id])?;
        while let Some(r) = rows.next()? {
            if r.get(1)? { &mut auto_tags } else { &mut tags }.push(r.get(0)?);
        }
        Ok(Some(Exported { summary, pin, tags, auto_tags, reps: self.load_all(id)? }))
    }

    /// The most recently used entry that is not locked, if any.
    pub fn newest(&self) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT id FROM entries WHERE id NOT IN (SELECT entry_id FROM entry_locks) ORDER BY last_used_at DESC, id DESC LIMIT 1", [], |r| r.get(0))
            .optional()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<Entry>> {
        let Some(summary) = self.summary(id)? else {
            return Ok(None);
        };
        let mimes = self.mimes(id)?;
        let text = match TEXT_MIMES.iter().find(|m| mimes.iter().any(|x| x == *m)) {
            Some(m) => self
                .load(id, m)?
                .map(|d| String::from_utf8_lossy(&d).into_owned()),
            None => None,
        };
        let (image_text, codes) = (self.image_text(id)?, self.codes(id)?);
        Ok(Some(Entry { summary, text, mimes, image_text, codes }))
    }

    pub fn mimes(&self, id: i64) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT mime FROM representations WHERE entry_id = ?1 ORDER BY rowid")?;
        let mimes = stmt
            .query_map(params![id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(mimes)
    }

    /// Where one representation's bytes live, without loading blobs.
    pub fn rep(&self, id: i64, mime: &str) -> Result<Option<RepData>> {
        let row: Option<(Option<Vec<u8>>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT data, blob_hash FROM representations WHERE entry_id = ?1 AND mime = ?2",
                params![id, mime],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(data, blob)| match (data, blob) {
            (_, Some(hash)) if self.key.is_some() => self.read_blob(&hash).map(RepData::Inline),
            (_, Some(hash)) => Ok(RepData::File(self.blob_path(&hash))),
            (Some(data), None) => Ok(RepData::Inline(data)),
            (None, None) => Ok(RepData::Inline(Vec::new())),
        })
        .transpose()
    }

    /// One representation's bytes.
    pub fn load(&self, id: i64, mime: &str) -> Result<Option<Vec<u8>>> {
        match self.rep(id, mime)? {
            None => Ok(None),
            Some(RepData::Inline(d)) => Ok(Some(d)),
            Some(RepData::File(p)) => Ok(Some(std::fs::read(p)?)),
        }
    }

    /// Every representation's bytes, in stored order.
    pub fn load_all(&self, id: i64) -> Result<Vec<(String, Vec<u8>)>> {
        let mut out = Vec::new();
        for mime in self.mimes(id)? {
            if let Some(d) = self.load(id, &mime)? {
                out.push((mime, d));
            }
        }
        Ok(out)
    }

    /// A page of history, most recently used first.
    pub fn list(&self, p: &ListParams) -> Result<ListResult> {
        let mut conds: Vec<String> = Vec::new();
        let mut args: Vec<Value> = Vec::new();
        // Of the words; apart, as near matches do without them.
        let (mut word_conds, mut word_args): (Vec<String>, Vec<Value>) = Default::default();
        let mut near = None;

        if let Some(q) = p.query.as_deref().filter(|_| !p.regex) {
            let is_tag = |t: &&str| t.len() > 1 && t.starts_with('#');
            let (tags, words): (Vec<&str>, Vec<&str>) = q.split_whitespace().partition(is_tag);
            let (long, short): (Vec<&str>, Vec<&str>) = words.into_iter().partition(|t| t.chars().count() >= 3);
            if p.similar && p.offset == 0 {
                let words: Vec<&str> = long.iter().chain(&short).copied().collect();
                near = near::Near::new(&words)?;
            }
            // Each word may be in the content or in the note.
            let notes = self.notes()?;
            let or_noted = |cond: &str, word: &str| {
                let word = word.to_lowercase();
                let ids: Vec<String> = notes.iter().filter(|(_, n)| n.contains(&word)).map(|(id, _)| id.to_string()).collect();
                if ids.is_empty() { cond.to_owned() } else { format!("({cond} OR e.id IN ({}))", ids.join(",")) }
            };
            for t in tags {
                // A tag, or text such as "#include" or a color.
                conds.push(or_noted(
                    "(e.id IN (SELECT entry_id FROM entry_tags WHERE tag LIKE ? ESCAPE '\\')
                      OR e.id IN (SELECT rowid FROM entries_fts WHERE content LIKE ? ESCAPE '\\'))",
                    t,
                ));
                args.push(Value::Text(format!("{}%", like_escape(&t[1..].to_lowercase()))));
                args.push(Value::Text(format!("%{}%", like_escape(t))));
            }
            // Trigram MATCH: each term as a quoted phrase, implicitly ANDed.
            // Terms that are in a note need a condition of their own.
            const MATCH: &str = "e.id IN (SELECT rowid FROM entries_fts WHERE entries_fts MATCH ?)";
            let phrase = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
            let mut unnoted = Vec::new();
            for t in long {
                let cond = or_noted(MATCH, t);
                if cond == MATCH {
                    unnoted.push(phrase(t));
                } else {
                    word_conds.push(cond);
                    word_args.push(Value::Text(phrase(t)));
                }
            }
            if !unnoted.is_empty() {
                word_conds.push(MATCH.into());
                word_args.push(Value::Text(unnoted.join(" ")));
            }
            for t in short {
                // Too short for the trigram index: LIKE scan over the FTS content.
                word_conds.push(or_noted("e.id IN (SELECT rowid FROM entries_fts WHERE content LIKE ? ESCAPE '\\')", t));
                word_args.push(Value::Text(format!("%{}%", like_escape(t))));
            }
        }
        if !p.kinds.is_empty() {
            let marks = vec!["?"; p.kinds.len()].join(",");
            conds.push(format!("e.kind IN ({marks})"));
            args.extend(p.kinds.iter().map(|k| Value::Text(k.as_str().into())));
        }
        if let Some(origin) = p.origin {
            conds.push("e.origin = ?".into());
            args.push(Value::Integer(origin_code(origin)));
        }
        if let Some(id) = p.id {
            conds.push("e.id = ?".into());
            args.push(Value::Integer(id));
        }
        if p.from.is_some() || p.until.is_some() {
            let (from, until) = (p.from.unwrap_or(i64::MIN), p.until.unwrap_or(i64::MAX));
            conds.push("(e.created_at >= ? AND e.created_at < ? OR e.last_used_at >= ? AND e.last_used_at < ?)".into());
            args.extend([from, until, from, until].map(Value::Integer));
        }
        if let Some(tag) = &p.tag {
            conds.push("e.id IN (SELECT entry_id FROM entry_tags WHERE tag = ?)".into());
            args.push(Value::Text(tag.clone()));
        }
        if let Some(pinned) = p.pinned {
            conds.push("e.pinned = ?".into());
            args.push(Value::Integer(pinned as i64));
        }

        let others = near.is_some().then(|| (conds.clone(), args.clone()));
        conds.extend(word_conds);
        args.extend(word_args);
        let where_sql = if conds.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conds.join(" AND "))
        };

        if p.regex && let Some(pattern) = p.query.as_deref() {
            return self.list_regex(p, pattern, &where_sql, args);
        }

        let total: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM entries e {where_sql}"),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;

        let mut page_args = args;
        page_args.push(Value::Integer(p.limit.min(1000) as i64));
        page_args.push(Value::Integer(p.offset as i64));
        let pins = if p.pins_first { "e.pinned DESC, e.pin_pos, " } else { "" };
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {SUMMARY_COLUMNS} FROM entries e {where_sql}
             ORDER BY {pins}e.last_used_at DESC, e.id DESC LIMIT ? OFFSET ?"
        ))?;
        let mut items = stmt
            .query_map(params_from_iter(page_args.iter()), summary_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // An image found by its text: say where, as its preview does not.
        let words: Vec<String> =
            p.query.iter().flat_map(|q| q.split_whitespace()).filter(|w| !w.starts_with('#')).map(regex::escape).collect();
        if !words.is_empty() && items.iter().any(|e| e.kind == Kind::Image)
            && let Ok(re) = pattern::compile(&words.join("|"))
        {
            for e in items.iter_mut().filter(|e| e.kind == Kind::Image) {
                e.snippet = pattern::image_snippet(&re, &self.read_text(e.id)?);
            }
        }
        let mut total = total as u64;
        if let (Some(near), Some((conds, args))) = (near, others)
            && near.wanted(total as usize)
        {
            let room = (p.limit as usize).saturating_sub(items.len()).min(near::MAX);
            let similar = self.list_near(&near, conds, args, &items, room)?;
            total += similar.len() as u64;
            items.extend(similar);
        }
        Ok(ListResult { total, items, incomplete: false })
    }

    /// Entries that nearly match and are not in `exact`: those with the fewest
    /// typos first, then the most recent.
    fn list_near(&self, near: &near::Near, mut conds: Vec<String>, mut args: Vec<Value>, exact: &[EntrySummary], max: usize) -> Result<Vec<EntrySummary>> {
        let deadline = pattern::Deadline::new(near::TIME_LIMIT);
        if let Some(q) = near.candidates() {
            conds.push("(e.id IN (SELECT rowid FROM entries_fts WHERE entries_fts MATCH ?) OR n.note IS NOT NULL)".into());
            args.push(Value::Text(q));
        }
        let where_sql = if conds.is_empty() { String::new() } else { format!("WHERE {}", conds.join(" AND ")) };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.id, c.c0, n.note FROM entries e CROSS JOIN entries_fts_content c ON c.id = e.id
             LEFT JOIN entry_notes n ON n.entry_id = e.id
             {where_sql} ORDER BY e.last_used_at DESC, e.id DESC"
        ))?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut found: Vec<(near::Match, i64)> = Vec::new();
        let mut best = 0; // matches that no later one can beat
        while let Some(r) = rows.next()? {
            if best >= max || deadline.is_over() {
                break;
            }
            let id: i64 = r.get(0)?;
            if exact.iter().any(|e| e.id == id) {
                continue;
            }
            let content = r.get_ref(1)?.as_str().unwrap_or_default();
            let m = match r.get_ref(2)?.as_str() {
                Ok(note) => near.check(&format!("{note}\n{content}")),
                Err(_) => near.check(content),
            };
            best += m.as_ref().is_some_and(|m| m.errors <= 1) as usize;
            found.extend(m.map(|m| (m, id)));
        }
        found.sort_by_key(|(m, _)| m.errors); // keeps the order within
        let mut items = Vec::new();
        for (m, id) in found.into_iter().take(max) {
            let Some(mut e) = self.summary(id)? else { continue };
            e.snippet = self.search_text(id, |t| m.snippet(t, e.kind == Kind::Image))?.flatten();
            e.similar = true;
            items.push(e);
        }
        Ok(items)
    }

    fn list_regex(&self, p: &ListParams, pattern: &str, where_sql: &str, args: Vec<Value>) -> Result<ListResult> {
        let re = pattern::compile(pattern)?;
        let search = ListParams { offset: 0, limit: 0, ..p.clone() };
        let mut found = self.found.borrow_mut();
        if p.offset == 0 || found.as_ref().is_none_or(|f| f.0 != search) {
            let (ids, incomplete) = self.scan(&re, where_sql, args, pattern::TIME_LIMIT)?;
            *found = Some((search, ids, incomplete));
        }
        let (_, ids, incomplete) = found.as_ref().expect("just set");
        let mut items = Vec::new();
        for id in ids.iter().skip(p.offset as usize).take(p.limit.min(1000) as usize) {
            let Some(mut e) = self.summary(*id)? else { continue };
            let snippet = if e.kind == Kind::Image { pattern::image_snippet } else { pattern::snippet };
            e.snippet = self.search_text(*id, |t| snippet(&re, t))?.flatten();
            items.push(e);
        }
        Ok(ListResult { total: ids.len() as u64, items, incomplete: *incomplete })
    }

    /// Entries whose text or note matches, and whether time ran out first.
    fn scan(&self, re: &Regex, where_sql: &str, args: Vec<Value>, limit: Duration) -> Result<(Vec<i64>, bool)> {
        let deadline = pattern::Deadline::new(limit);
        let noted: HashSet<i64> = {
            let mut stmt = self.conn.prepare_cached("SELECT entry_id, note FROM entry_notes")?;
            let mut rows = stmt.query([])?;
            let mut ids = HashSet::new();
            while let Some(r) = rows.next()? {
                if re.is_match(&r.get::<_, String>(1)?) {
                    ids.insert(r.get(0)?);
                }
            }
            ids
        };
        // One query in the order of an index: rows come as they are read, so
        // stopping early is cheap. The text is in the table FTS5 keeps it in.
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.id, c.c0 FROM entries e CROSS JOIN entries_fts_content c ON c.id = e.id
             {where_sql} ORDER BY e.last_used_at DESC, e.id DESC"
        ))?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut ids = Vec::new();
        while let Some(r) = rows.next()? {
            if deadline.is_over() {
                return Ok((ids, true));
            }
            let id = r.get(0)?;
            if noted.contains(&id) || r.get_ref(1)?.as_str().is_ok_and(|t| re.is_match(t)) {
                ids.push(id);
            }
        }
        Ok((ids, false))
    }

    /// Look at an entry's search text without copying it.
    fn search_text<T>(&self, id: i64, f: impl FnOnce(&str) -> T) -> Result<Option<T>> {
        let mut stmt = self.conn.prepare_cached("SELECT content FROM entries_fts WHERE rowid = ?1")?;
        let mut rows = stmt.query([id])?;
        Ok(match rows.next()? {
            Some(r) => r.get_ref(0)?.as_str().ok().map(f),
            None => None,
        })
    }

    pub fn stats(&self) -> Result<StoreStats> {
        let (entries, pinned, total): (i64, i64, i64) = self.conn.query_row(
            "SELECT count(*), coalesce(sum(pinned), 0), coalesce(sum(size_bytes), 0) FROM entries",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let page_count: i64 = self.conn.pragma_query_value(None, "page_count", |r| r.get(0))?;
        let page_size: Value = self.conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
        let page_size = match page_size {
            Value::Integer(n) => n,
            Value::Text(t) => t.parse().unwrap_or(4096), // SQLCipher answers this way
            _ => 4096,
        };
        Ok(StoreStats {
            entries: entries as u64,
            pinned: pinned as u64,
            total_bytes: total as u64,
            db_bytes: (page_count * page_size) as u64,
            blob_bytes: dir_size(&self.blob_dir),
        })
    }

    // ------------------------------------------------------------ helpers

    fn ids(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(sql)?;
        let ids = stmt.query_map(p, |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        Ok(ids)
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.blob_dir.join(&hash[..2]).join(hash)
    }

    fn read_blob(&self, hash: &str) -> Result<Vec<u8>> {
        let file = std::fs::read(self.blob_path(hash))?;
        match &self.key {
            Some(key) => key.open(hash, &file),
            None => Ok(file),
        }
    }

    fn write_blob(&self, data: &[u8]) -> Result<String> {
        let hash = match &self.key {
            Some(key) => key.blob_name(data),
            None => blake3::hash(data).to_hex().to_string(),
        };
        let path = self.blob_path(&hash);
        if !path.exists() {
            let dir = path.parent().expect("blob path has a parent");
            std::fs::create_dir_all(dir)?;
            let tmp = dir.join(format!(".{hash}.tmp"));
            match &self.key {
                Some(key) => std::fs::write(&tmp, key.seal(&hash, data)?)?,
                None => std::fs::write(&tmp, data)?,
            }
            std::fs::rename(&tmp, &path)?;
        }
        Ok(hash)
    }
}

fn join_read(codes: &[String], text: &str) -> String {
    let all = codes.iter().map(String::as_str).chain([text]).filter(|t| !t.is_empty());
    all.collect::<Vec<_>>().join("\n")
}

/// Replace what was read in an image at the end of its search text. False if
/// there is no such entry.
fn replace_read(conn: &Connection, id: i64, old: &str, new: &str) -> Result<bool> {
    let content: Option<String> =
        conn.query_row("SELECT content FROM entries_fts WHERE rowid = ?1", [id], |r| r.get(0)).optional()?;
    let Some(content) = content else { return Ok(false) };
    if old != new {
        let own = if old.is_empty() { &content } else { content.strip_suffix(old).unwrap_or(&content) };
        let own = own.trim_end_matches('\n');
        let content = if new.is_empty() { own.to_owned() } else { format!("{own}\n{new}") };
        conn.execute("UPDATE entries_fts SET content = ?2 WHERE rowid = ?1", params![id, content])?;
    }
    Ok(true)
}

fn add_auto_tags(conn: &Connection, id: i64, tags: &[String]) -> Result<()> {
    for tag in tags {
        conn.execute("INSERT OR IGNORE INTO entry_tags (entry_id, tag, auto) VALUES (?1, ?2, 1)", params![id, tag])?;
    }
    Ok(())
}

/// Make LIKE's wildcards in `s` literal (with `ESCAPE '\\'`).
fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn set_private(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

#[cfg(test)]
mod crypt_tests;
#[cfg(test)]
mod tests;

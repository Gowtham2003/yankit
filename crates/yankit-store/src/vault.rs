//! Locked entries: their content is encrypted with a key that only a password
//! opens.
//!
//! One random *vault key* encrypts all locked entries. The database holds it
//! encrypted with a key made from the password, so a new password leaves the
//! entries as they are. The recovery key is the vault key, written down.
//!
//! A locked entry has a single representation, of type [`SEALED`]: everything
//! it was, in one encrypted package. Whatever reads entries without knowing
//! about locks finds no text and no format it could use.

use argon2::{Algorithm, Argon2, Params, Version};
use yankit_proto::EntrySummary;
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, INLINE_LIMIT, Key, Result, Store, crypt};

/// The type of a locked entry's content.
pub const SEALED: &str = "application/x-yankit-locked";
/// Packages are filled up to a multiple of this: the length of a password
/// would help to guess it.
const PAD: usize = 512;

/// How much work a guess of the password is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost {
    pub memory_kib: u32,
    pub passes: u32,
}

impl Default for Cost {
    fn default() -> Self {
        Self { memory_kib: 64 * 1024, passes: 3 }
    }
}

/// What is stored of the password and the vault key.
#[derive(Debug, Clone, PartialEq)]
pub struct Vault {
    salt: Vec<u8>,
    cost: Cost,
    key: Vec<u8>,
    pub(crate) key_check: String,
}

const KEY_NAME: &str = "vault key";

fn from_password(password: &str, salt: &[u8], cost: Cost) -> Result<Key> {
    let failed = |e: argon2::Error| Error::Vault(format!("the password cannot be used: {e}"));
    let params = Params::new(cost.memory_kib, cost.passes, 1, Some(32)).map_err(failed)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut *out)
        .map_err(failed)?;
    Ok(Key::from_bytes(&*out).expect("32 bytes"))
}

// These take a moment, on purpose: do not hold the store meanwhile.
impl Vault {
    /// A new vault and its key.
    pub fn create(password: &str, cost: Cost) -> Result<(Self, Key)> {
        let key = Key::generate()?;
        Ok((Self::with_key(&key, password, cost)?, key))
    }

    /// The same vault with another password.
    pub fn with_key(key: &Key, password: &str, cost: Cost) -> Result<Self> {
        if password.is_empty() {
            return Err(Error::Vault("the password is empty".into()));
        }
        let salt = crypt::random::<16>()?.to_vec();
        let sealed = from_password(password, &salt, cost)?.seal(KEY_NAME, key.as_bytes())?;
        Ok(Self { salt, cost, key: sealed, key_check: key.check() })
    }

    pub fn open(&self, password: &str) -> Result<Key> {
        let opened = from_password(password, &self.salt, self.cost)?.open(KEY_NAME, &self.key).map(Zeroizing::new);
        let key = opened.ok().and_then(|k| Key::from_bytes(&k)).ok_or(Error::WrongPassword)?;
        if key.check() == self.key_check { Ok(key) } else { Err(Error::WrongPassword) }
    }

    pub fn recover(&self, recovery_key: &str) -> Result<Key> {
        let key = Key::from_recovery(recovery_key)?;
        if key.check() == self.key_check { Ok(key) } else { Err(Error::Vault("this is the recovery key of something else".into())) }
    }
}

/// What a locked entry was. The data of its formats follows, in this order.
#[derive(Serialize, Deserialize)]
struct Package {
    kind: String,
    preview: String,
    source_url: Option<String>,
    search_text: String,
    hash: Vec<u8>,
    note: Option<String>,
    /// Text read in an image, and what read it.
    image_text: Option<(Option<String>, String)>,
    codes: Option<(String, i64)>,
    formats: Vec<(String, usize)>,
}

pub(crate) type Reps = Vec<(String, Vec<u8>)>;

/// A package of `p` and the data, filled up to a multiple of [`PAD`].
pub(crate) fn pack<T: Serialize>(p: &T, reps: &[(String, Vec<u8>)]) -> Zeroizing<Vec<u8>> {
    let head = Zeroizing::new(serde_json::to_vec(p).expect("plain data"));
    let len = 4 + head.len() + reps.iter().map(|r| r.1.len()).sum::<usize>();
    // Exactly as large as needed: growing would leave copies in memory.
    let mut out = Zeroizing::new(Vec::with_capacity(len.next_multiple_of(PAD)));
    out.extend((head.len() as u32).to_le_bytes());
    out.extend_from_slice(&head);
    reps.iter().for_each(|r| out.extend_from_slice(&r.1));
    out.resize(len.next_multiple_of(PAD), 0);
    out
}

/// `lens` tells the formats and their lengths.
pub(crate) fn unpack<T: DeserializeOwned>(data: &[u8], lens: impl Fn(&T) -> Vec<(String, usize)>) -> Option<(T, Reps)> {
    let (len, rest) = data.split_first_chunk::<4>()?;
    let (head, mut rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    let p: T = serde_json::from_slice(head).ok()?;
    let mut reps = Vec::new();
    for (mime, len) in lens(&p) {
        let (data, more) = rest.split_at_checked(len)?;
        reps.push((mime, data.to_vec()));
        rest = more;
    }
    Some((p, reps))
}

fn open_package(key: &Key, hash: &[u8], sealed: &[u8]) -> Option<(Package, Reps)> {
    let plain = Zeroizing::new(key.open(&seal_name(hash), sealed).ok()?);
    unpack(&plain, |p: &Package| p.formats.clone())
}

/// The formats in the package of a locked entry with this hash.
pub(crate) fn open_sealed(key: &Key, hash: &[u8], sealed: &[u8]) -> Result<Reps> {
    Ok(open_package(key, hash, sealed).ok_or_else(|| Error::Damaged("a locked entry is damaged".into()))?.1)
}

/// The package belongs to this entry and no other.
fn seal_name(hash: &[u8]) -> String {
    format!("locked entry {}", hash.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

impl Store {
    pub fn vault(&self) -> Result<Option<Vault>> {
        let row = |r: &rusqlite::Row| {
            Ok(Vault { salt: r.get(0)?, cost: Cost { memory_kib: r.get(1)?, passes: r.get(2)? }, key: r.get(3)?, key_check: r.get(4)? })
        };
        Ok(self.conn.query_row("SELECT salt, memory_kib, passes, key, key_check FROM vault", [], row).optional()?)
    }

    /// Store a new vault, or the same one with another password. A vault that
    /// entries need is never replaced by another.
    pub fn set_vault(&mut self, v: &Vault) -> Result<()> {
        if self.vault()?.is_some_and(|old| old.key_check != v.key_check) {
            self.expire(std::time::Duration::ZERO); // undo would bring back entries of the old one
            if self.locked_count()? > 0 {
                return Err(Error::Vault("there are locked entries, which need the present password".into()));
            }
            if self.has_hidden()? {
                return Err(Error::Vault("the present password is still needed; change it instead".into()));
            }
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO vault (id, salt, memory_kib, passes, key, key_check) VALUES (1, ?1, ?2, ?3, ?4, ?5)",
            params![v.salt, v.cost.memory_kib, v.cost.passes, v.key, v.key_check],
        )?;
        // The old password must not open the vault with what is left of it.
        self.scrub(false)
    }

    pub fn locked_count(&self) -> Result<u64> {
        Ok(self.conn.query_row("SELECT count(*) FROM entry_locks", [], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn is_locked(&self, id: i64) -> Result<bool> {
        Ok(self.conn.query_row("SELECT EXISTS(SELECT 1 FROM entry_locks WHERE entry_id = ?1)", [id], |r| r.get(0))?)
    }

    /// Encrypt an entry; the list then shows `name` instead. A locked entry
    /// only gets the new name. `None` if there is no such entry.
    pub fn lock_entry(&mut self, id: i64, name: &str, key: &Key) -> Result<Option<EntrySummary>> {
        let Some(old) = self.summary(id)? else { return Ok(None) };
        if self.vault()?.is_none_or(|v| v.key_check != key.check()) {
            return Err(Error::Vault("this key does not belong to the locked entries".into()));
        }
        if old.locked {
            let tx = self.conn.transaction()?;
            tx.execute("UPDATE entries SET preview = ?2 WHERE id = ?1", params![id, name])?;
            tx.execute("UPDATE entries_fts SET content = ?2 WHERE rowid = ?1", params![id, name])?;
            tx.commit()?;
            return self.summary(id);
        }
        let reps = self.load_all(id)?;
        let p = Package {
            kind: old.kind.as_str().into(),
            preview: old.preview,
            source_url: old.source_url,
            search_text: self.search_text(id, str::to_owned)?.unwrap_or_default(),
            hash: self.conn.query_row("SELECT hash FROM entries WHERE id = ?1", [id], |r| r.get(0))?,
            note: old.note,
            image_text: self
                .conn
                .query_row("SELECT text, engine FROM entry_image_text WHERE entry_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?,
            codes: self
                .conn
                .query_row("SELECT codes, version FROM entry_codes WHERE entry_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?,
            formats: reps.iter().map(|(m, d)| (m.clone(), d.len())).collect(),
        };
        // The content could be guessed from the old hash.
        let hash = crypt::random::<32>()?;
        let plain = pack(&p, &reps);
        let sealed = key.seal(&seal_name(&hash), &plain)?;
        if Zeroizing::new(key.open(&seal_name(&hash), &sealed)?) != plain || unpack(&plain, |p: &Package| p.formats.clone()).is_none_or(|(_, r)| r != reps) {
            return Err(Error::Vault("the entry could not be encrypted; it was not changed".into()));
        }
        let old_blobs = self.blobs_of(id)?;
        let size = sealed.len() as i64;
        let (data, blob) = if sealed.len() > INLINE_LIMIT {
            let blob = self.write_blob(&sealed)?;
            // Before the readable content goes.
            crate::active::sync(&self.blob_path(&blob))?;
            (None, Some(blob))
        } else {
            (Some(sealed), None)
        };
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE entries SET hash = ?2, kind = 'other', preview = ?3, source_url = NULL, size_bytes = ?4 WHERE id = ?1",
            params![id, &hash[..], name, size],
        )?;
        for table in ["representations", "entry_notes", "entry_image_text", "entry_codes"] {
            tx.execute(&format!("DELETE FROM {table} WHERE entry_id = ?1"), [id])?;
        }
        tx.execute(
            "INSERT INTO representations (entry_id, mime, data, blob_hash) VALUES (?1, ?2, ?3, ?4)",
            params![id, SEALED, data, blob],
        )?;
        tx.execute("UPDATE entries_fts SET content = ?2 WHERE rowid = ?1", params![id, name])?;
        tx.execute("INSERT INTO entry_locks (entry_id) VALUES (?1)", [id])?;
        tx.commit()?;
        self.found.get_mut().take(); // results of a search in its text
        self.drop_unused(old_blobs)?;
        self.scrub(true)?;
        self.summary(id)
    }

    fn open_package(&self, id: i64, key: &Key) -> Result<Option<(Package, Reps)>> {
        if !self.is_locked(id)? {
            return Ok(None);
        }
        let hash: Vec<u8> = self.conn.query_row("SELECT hash FROM entries WHERE id = ?1", [id], |r| r.get(0))?;
        let damaged = || Error::Damaged(format!("the locked entry {id} is damaged"));
        let sealed = self.load(id, SEALED)?.ok_or_else(damaged)?;
        open_package(key, &hash, &sealed).ok_or_else(damaged).map(Some)
    }

    /// The formats of a locked entry. `None` if there is none with this id.
    pub fn open_locked(&self, id: i64, key: &Key) -> Result<Option<Reps>> {
        Ok(self.open_package(id, key)?.map(|(_, reps)| reps))
    }

    /// Make a locked entry a normal one again.
    pub fn unlock_entry(&mut self, id: i64, key: &Key) -> Result<Option<EntrySummary>> {
        let Some((p, reps)) = self.open_package(id, key)? else { return Ok(None) };
        let same: Option<i64> = self.conn.query_row("SELECT id FROM entries WHERE hash = ?1", [&p.hash], |r| r.get(0)).optional()?;
        if let Some(same) = same {
            return Err(Error::Vault(format!("entry {same} has the same content; delete it first")));
        }
        let old_blobs = self.blobs_of(id)?;
        let size: usize = reps.iter().map(|r| r.1.len()).sum();
        let rows = self.place(reps)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE entries SET hash = ?2, kind = ?3, preview = ?4, source_url = ?5, size_bytes = ?6 WHERE id = ?1",
            params![id, p.hash, p.kind, p.preview, p.source_url, size as i64],
        )?;
        tx.execute("DELETE FROM representations WHERE entry_id = ?1", [id])?;
        for (mime, data, blob) in rows {
            tx.execute("INSERT INTO representations (entry_id, mime, data, blob_hash) VALUES (?1, ?2, ?3, ?4)", params![id, mime, data, blob])?;
        }
        tx.execute("UPDATE entries_fts SET content = ?2 WHERE rowid = ?1", params![id, p.search_text])?;
        if let Some(note) = p.note {
            // After one written while it was locked.
            tx.execute(
                "INSERT INTO entry_notes (entry_id, note, updated_at) SELECT id, ?2, last_used_at FROM entries WHERE id = ?1
                 ON CONFLICT DO UPDATE SET note = note || char(10) || excluded.note",
                params![id, note],
            )?;
        }
        if let Some((text, engine)) = p.image_text {
            tx.execute(
                "INSERT INTO entry_image_text (entry_id, text, engine, updated_at) SELECT id, ?2, ?3, last_used_at FROM entries WHERE id = ?1",
                params![id, text, engine],
            )?;
        }
        if let Some((codes, version)) = p.codes {
            tx.execute(
                "INSERT INTO entry_codes (entry_id, codes, version, updated_at) SELECT id, ?2, ?3, last_used_at FROM entries WHERE id = ?1",
                params![id, codes, version],
            )?;
        }
        tx.execute("DELETE FROM entry_locks WHERE entry_id = ?1", [id])?;
        tx.commit()?;
        self.drop_unused(old_blobs)?;
        self.summary(id)
    }

    pub(crate) fn blobs_of(&self, id: i64) -> Result<Vec<String>> {
        let mut q = self.conn.prepare("SELECT blob_hash FROM representations WHERE entry_id = ?1 AND blob_hash IS NOT NULL")?;
        Ok(q.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Deleted rows stay readable in free parts of the database, in the write-
    /// ahead log and (`index`) in the search index, which holds whole texts in
    /// pieces. Write all of it anew.
    pub(crate) fn scrub(&self, index: bool) -> Result<()> {
        if index {
            self.conn.execute_batch("INSERT INTO entries_fts (entries_fts) VALUES ('optimize')")?;
        }
        self.conn.execute_batch("VACUUM")?;
        self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "vault_tests.rs"]
pub(crate) mod tests;

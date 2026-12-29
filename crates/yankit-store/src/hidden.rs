//! Hidden groups: named sets of entries that nobody sees without the password.
//!
//! A hidden entry is not in `entries` or any table that belongs to it. All of
//! it, down to its group, is in one row of `hidden_entries`, encrypted with the
//! vault key (see vault.rs). So whatever lists, searches, counts or exports the
//! history cannot give it away: it finds nothing, not even an id.
//!
//! Outside, the ids of hidden entries begin at [`FIRST_ID`], which no normal
//! entry reaches.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use yankit_proto::{Entry, EntrySummary, GroupInfo, Kind, ListParams, ListResult};
use zeroize::Zeroizing;

use crate::vault::{self, Reps, SEALED};
use crate::{Error, Key, RepData, Result, Store, TEXT_MIMES, crypt, origin_code, origin_from, pattern};

/// The id of the first hidden entry.
pub const FIRST_ID: i64 = 1_000_000_000;
/// Longest name of a group, in characters.
const MAX_NAME: usize = 40;

/// Whether this can only be the id of a hidden entry.
pub fn is_hidden_id(id: i64) -> bool {
    id >= FIRST_ID
}

type Uid = [u8; 16];

/// All of an entry but the data of its formats.
#[derive(Clone, Serialize, Deserialize)]
struct Head {
    group: Uid,
    kind: String,
    preview: String,
    source_url: Option<String>,
    origin: i64,
    size: i64,
    created: i64,
    last_used: i64,
    use_count: i64,
    pinned: bool,
    hash: Vec<u8>,
    /// With whether a script added it.
    tags: Vec<(String, bool)>,
    note: Option<String>,
    search_text: String,
    /// Text read in an image, and what read it.
    image_text: Option<(Option<String>, String)>,
    codes: Option<(String, i64)>,
    /// It is a locked entry, and stays one.
    locked: bool,
    mimes: Vec<String>,
}

fn hex(uid: &[u8]) -> String {
    uid.iter().map(|b| format!("{b:02x}")).collect()
}

// Each part belongs to its row and no other.
fn group_name(uid: &[u8]) -> String {
    format!("hidden group {}", hex(uid))
}
fn head_name(uid: &[u8]) -> String {
    format!("hidden entry {}", hex(uid))
}
fn data_name(uid: &[u8]) -> String {
    format!("hidden data {}", hex(uid))
}

fn seal<T: Serialize>(key: &Key, name: &str, value: &T, reps: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    key.seal(name, &vault::pack(value, reps))
}

fn unseal<T: DeserializeOwned>(key: &Key, name: &str, sealed: &[u8], lens: impl Fn(&T) -> Vec<(String, usize)>) -> Result<(T, Reps)> {
    let damaged = || Error::Damaged(format!("the {name} is damaged"));
    let plain = Zeroizing::new(key.open(name, sealed).map_err(|_| damaged())?);
    vault::unpack(&plain, lens).ok_or_else(damaged)
}

fn open_head(key: &Key, uid: &[u8], sealed: &[u8]) -> Result<Head> {
    Ok(unseal(key, &head_name(uid), sealed, |_: &Head| vec![])?.0)
}

fn seal_data(key: &Key, uid: &[u8], reps: &Reps) -> Result<Vec<u8>> {
    let formats: Vec<(String, usize)> = reps.iter().map(|(m, d)| (m.clone(), d.len())).collect();
    seal(key, &data_name(uid), &formats, reps)
}

fn open_data(key: &Key, uid: &[u8], sealed: &[u8]) -> Result<Reps> {
    Ok(unseal(key, &data_name(uid), sealed, |f: &Vec<(String, usize)>| f.clone())?.1)
}

fn summary(id: i64, h: &Head) -> EntrySummary {
    let mut tags: Vec<String> = h.tags.iter().map(|t| t.0.clone()).collect();
    tags.sort_unstable();
    EntrySummary {
        id: FIRST_ID + id,
        kind: Kind::parse(&h.kind).unwrap_or(Kind::Other),
        preview: h.preview.clone(),
        origin: origin_from(h.origin),
        source_url: h.source_url.clone(),
        created_at: h.created,
        last_used_at: h.last_used,
        use_count: h.use_count,
        pinned: h.pinned,
        size_bytes: h.size,
        tags,
        note: h.note.clone(),
        key: None,
        snippet: None,
        similar: false,
        locked: h.locked,
        hidden: true,
    }
}

/// A search in a hidden group. It has no index, so it looks at everything.
enum Search {
    Words(Vec<String>),
    Regex(regex::Regex),
}

impl Search {
    fn new(p: &ListParams) -> Result<Self> {
        let q = p.query.as_deref().unwrap_or_default();
        Ok(if p.regex && !q.is_empty() {
            Self::Regex(pattern::compile(q)?)
        } else {
            Self::Words(q.to_lowercase().split_whitespace().map(str::to_owned).collect())
        })
    }

    fn finds(&self, h: &Head) -> bool {
        let note = h.note.as_deref().unwrap_or_default();
        match self {
            Self::Regex(re) => re.is_match(&h.search_text) || re.is_match(&h.preview) || re.is_match(note),
            Self::Words(words) if words.is_empty() => true,
            Self::Words(words) => {
                let text = format!("{}\n{}\n{note}", h.search_text, h.preview).to_lowercase();
                words.iter().all(|w| {
                    let tag = w.strip_prefix('#').filter(|t| !t.is_empty());
                    text.contains(w.as_str()) || tag.is_some_and(|t| h.tags.iter().any(|(n, _)| n.starts_with(t)))
                })
            }
        }
    }
}

type Row = (i64, Uid, Vec<u8>);

impl Store {
    fn own_key(&self, key: &Key) -> Result<()> {
        if self.vault()?.is_none_or(|v| v.key_check != key.check()) {
            return Err(Error::Vault("this key does not belong to the hidden groups".into()));
        }
        Ok(())
    }

    /// Whether something needs the vault's key that nobody is told about.
    pub(crate) fn has_hidden(&self) -> Result<bool> {
        Ok(self.conn.query_row("SELECT EXISTS(SELECT 1 FROM hidden_groups) OR EXISTS(SELECT 1 FROM hidden_entries)", [], |r| r.get(0))?)
    }

    fn groups(&self, key: &Key) -> Result<Vec<(i64, Uid, String)>> {
        let mut q = self.conn.prepare_cached("SELECT id, uid, name FROM hidden_groups ORDER BY id")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<Row>>>()?;
        rows.into_iter().map(|(id, uid, name)| Ok((id, uid, unseal(key, &group_name(&uid), &name, |_: &String| vec![])?.0))).collect()
    }

    fn group(&self, id: i64) -> Result<Option<Uid>> {
        Ok(self.conn.query_row("SELECT uid FROM hidden_groups WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    fn need_group(&self, id: i64) -> Result<Uid> {
        self.group(id)?.ok_or_else(|| Error::Vault("there is no such group".into()))
    }

    fn heads(&self, key: &Key) -> Result<Vec<(i64, Uid, Head)>> {
        let mut q = self.conn.prepare_cached("SELECT id, uid, head FROM hidden_entries")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<Row>>>()?;
        rows.into_iter().map(|(id, uid, head)| Ok((id, uid, open_head(key, &uid, &head)?))).collect()
    }

    fn head(&self, id: i64, key: &Key) -> Result<Option<(Uid, Head)>> {
        let row: Option<(Uid, Vec<u8>)> = self
            .conn
            .query_row("SELECT uid, head FROM hidden_entries WHERE id = ?1", [id - FIRST_ID], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        row.map(|(uid, head)| Ok((uid, open_head(key, &uid, &head)?))).transpose()
    }

    /// The ids of the groups that these entries are in.
    pub(crate) fn groups_of(&self, ids: &[i64], key: &Key) -> Result<Vec<i64>> {
        let mut used = HashSet::new();
        for &id in ids {
            used.extend(self.head(id, key)?.map(|(_, h)| h.group));
        }
        Ok(self.groups(key)?.into_iter().filter(|g| used.contains(&g.1)).map(|g| g.0).collect())
    }

    fn put_head(&self, id: i64, uid: &Uid, head: &Head, key: &Key) -> Result<()> {
        let sealed = seal(key, &head_name(uid), head, &[])?;
        self.conn.execute("UPDATE hidden_entries SET head = ?2 WHERE id = ?1", params![id - FIRST_ID, sealed])?;
        Ok(())
    }

    /// All groups by name, with how many entries they have.
    pub fn hidden_groups(&self, key: &Key) -> Result<Vec<GroupInfo>> {
        let heads = self.heads(key)?;
        let count = |uid: &Uid| heads.iter().filter(|h| h.2.group == *uid).count() as u64;
        let mut all: Vec<GroupInfo> = self.groups(key)?.into_iter().map(|(id, uid, name)| GroupInfo { id, count: count(&uid), name }).collect();
        all.sort_by_key(|g| g.name.to_lowercase());
        Ok(all)
    }

    /// A name for a group, unless another one than `but` has it.
    fn free_name(&self, name: &str, but: Option<i64>, key: &Key) -> Result<String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > MAX_NAME || name.contains(char::is_control) {
            return Err(Error::Vault(format!("the name of a group needs 1 to {MAX_NAME} characters")));
        }
        if self.groups(key)?.iter().any(|g| Some(g.0) != but && g.2.to_lowercase() == name.to_lowercase()) {
            return Err(Error::Vault("there is a group with this name already".into()));
        }
        Ok(name)
    }

    pub fn add_group(&mut self, name: &str, key: &Key) -> Result<GroupInfo> {
        self.own_key(key)?;
        let name = self.free_name(name, None, key)?;
        let uid = crypt::random::<16>()?;
        self.conn.execute("INSERT INTO hidden_groups (uid, name) VALUES (?1, ?2)", params![uid, seal(key, &group_name(&uid), &name, &[])?])?;
        Ok(GroupInfo { id: self.conn.last_insert_rowid(), name, count: 0 })
    }

    pub fn rename_group(&mut self, id: i64, name: &str, key: &Key) -> Result<()> {
        self.own_key(key)?;
        let (uid, name) = (self.need_group(id)?, self.free_name(name, Some(id), key)?);
        self.conn.execute("UPDATE hidden_groups SET name = ?2 WHERE id = ?1", params![id, seal(key, &group_name(&uid), &name, &[])?])?;
        Ok(())
    }

    /// Remove a group. Its entries go back to the history, or are deleted,
    /// which can be undone. Returns how many there were, and whether it can.
    pub fn remove_group(&mut self, id: i64, delete: bool, key: &Key) -> Result<(u64, bool)> {
        self.own_key(key)?;
        let uid = self.need_group(id)?;
        let ids: Vec<i64> = self.heads(key)?.iter().filter(|h| h.2.group == uid).map(|h| FIRST_ID + h.0).collect();
        let undo = if delete {
            self.trash_hidden(&ids, key)?.1
        } else {
            self.reveal(&ids, key)?;
            false
        };
        self.conn.execute("DELETE FROM hidden_groups WHERE id = ?1", [id])?;
        Ok((ids.len() as u64, undo))
    }

    /// Move entries of the history into a group: all of them or none. Returns
    /// those that existed.
    pub fn hide(&mut self, ids: &[i64], group: i64, key: &Key) -> Result<Vec<i64>> {
        self.own_key(key)?;
        let group = self.need_group(group)?;
        let (mut rows, mut gone, mut blobs, mut seen) = (Vec::new(), Vec::new(), HashSet::new(), HashSet::new());
        for &id in ids {
            let Some(e) = self.export(id)?.filter(|_| seen.insert(id)) else { continue };
            if e.summary.key.is_some() {
                return Err(Error::Vault("an entry with a shortcut cannot be hidden, as the system settings show it; remove the shortcut first".into()));
            }
            let s = e.summary;
            let head = Head {
                group,
                kind: s.kind.as_str().into(),
                preview: s.preview,
                source_url: s.source_url,
                origin: origin_code(s.origin),
                size: s.size_bytes,
                created: s.created_at,
                last_used: s.last_used_at,
                use_count: s.use_count,
                pinned: s.pinned,
                hash: self.conn.query_row("SELECT hash FROM entries WHERE id = ?1", [id], |r| r.get(0))?,
                tags: e.tags.into_iter().map(|t| (t, false)).chain(e.auto_tags.into_iter().map(|t| (t, true))).collect(),
                note: s.note,
                search_text: self.search_text(id, str::to_owned)?.unwrap_or_default(),
                image_text: self
                    .conn
                    .query_row("SELECT text, engine FROM entry_image_text WHERE entry_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?,
                codes: self
                    .conn
                    .query_row("SELECT codes, version FROM entry_codes WHERE entry_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?,
                locked: s.locked,
                mimes: e.reps.iter().map(|r| r.0.clone()).collect(),
            };
            let uid = crypt::random::<16>()?;
            let (sealed, data) = (seal(key, &head_name(&uid), &head, &[])?, seal_data(key, &uid, &e.reps)?);
            // Before the readable content goes.
            if open_data(key, &uid, &data)? != e.reps || open_head(key, &uid, &sealed)?.hash != head.hash {
                return Err(Error::Vault("an entry could not be encrypted; nothing was changed".into()));
            }
            blobs.extend(self.blobs_of(id)?);
            rows.push((uid, sealed, data));
            gone.push(id);
        }
        if gone.is_empty() {
            return Ok(gone);
        }
        let tx = self.conn.transaction()?;
        for (uid, head, data) in &rows {
            tx.execute("INSERT INTO hidden_entries (uid, head, data) VALUES (?1, ?2, ?3)", params![uid, head, data])?;
        }
        for id in &gone {
            tx.execute("DELETE FROM entries_fts WHERE rowid = ?1", [id])?;
            tx.execute("DELETE FROM entries WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        self.found.get_mut().take();
        self.drop_unused(blobs)?;
        self.scrub(true)?;
        Ok(gone)
    }

    /// Move hidden entries to another group.
    pub fn regroup(&mut self, ids: &[i64], group: i64, key: &Key) -> Result<u64> {
        self.own_key(key)?;
        let group = self.need_group(group)?;
        let mut n = 0;
        for &id in ids {
            let Some((uid, mut head)) = self.head(id, key)? else { continue };
            head.group = group;
            self.put_head(id, &uid, &head, key)?;
            n += 1;
        }
        Ok(n)
    }

    /// Move hidden entries back to the history: all of them or none. One whose
    /// content is there already only adds its tags, note and pin.
    pub fn reveal(&mut self, ids: &[i64], key: &Key) -> Result<Vec<i64>> {
        self.own_key(key)?;
        let mut entries = Vec::new();
        for &id in ids {
            let (Some((_, head)), Some(reps)) = (self.head(id, key)?, self.sealed_reps(id, key)?) else { continue };
            entries.push((id, head, self.place(reps)?));
        }
        let tx = self.conn.transaction()?;
        let mut out = Vec::new();
        for (hidden, h, rows) in entries {
            let same: Option<i64> = tx.query_row("SELECT id FROM entries WHERE hash = ?1", [&h.hash], |r| r.get(0)).optional()?;
            let id = match same {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO entries (hash, kind, preview, source_url, origin, size_bytes, created_at, last_used_at, use_count)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![h.hash, h.kind, h.preview, h.source_url, h.origin, h.size, h.created, h.last_used, h.use_count],
                    )?;
                    let id = tx.last_insert_rowid();
                    for (mime, data, blob) in rows {
                        tx.execute("INSERT INTO representations (entry_id, mime, data, blob_hash) VALUES (?1, ?2, ?3, ?4)", params![id, mime, data, blob])?;
                    }
                    tx.execute("INSERT INTO entries_fts (rowid, content) VALUES (?1, ?2)", params![id, h.search_text])?;
                    if let Some((text, engine)) = h.image_text {
                        tx.execute(
                            "INSERT INTO entry_image_text (entry_id, text, engine, updated_at) VALUES (?1, ?2, ?3, ?4)",
                            params![id, text, engine, h.last_used],
                        )?;
                    }
                    if let Some((codes, version)) = h.codes {
                        tx.execute(
                            "INSERT INTO entry_codes (entry_id, codes, version, updated_at) VALUES (?1, ?2, ?3, ?4)",
                            params![id, codes, version, h.last_used],
                        )?;
                    }
                    if h.locked {
                        tx.execute("INSERT INTO entry_locks (entry_id) VALUES (?1)", [id])?;
                    }
                    id
                }
            };
            for (tag, auto) in h.tags {
                tx.execute(
                    "INSERT INTO entry_tags (entry_id, tag, auto) VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET auto = min(auto, excluded.auto)",
                    params![id, tag, auto],
                )?;
            }
            if let Some(note) = h.note {
                tx.execute(
                    "INSERT INTO entry_notes (entry_id, note, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT DO UPDATE SET note = note || char(10) || excluded.note WHERE instr(note, excluded.note) = 0",
                    params![id, note, h.last_used],
                )?;
            }
            if h.pinned {
                tx.execute(
                    "UPDATE entries SET pinned = 1, pin_pos = coalesce(pin_pos, (SELECT coalesce(max(pin_pos), 0) + 1 FROM entries WHERE pinned = 1))
                     WHERE id = ?1",
                    [id],
                )?;
            }
            tx.execute("DELETE FROM hidden_entries WHERE id = ?1", [hidden - FIRST_ID])?;
            out.push(id);
        }
        tx.commit()?;
        self.found.get_mut().take();
        Ok(out)
    }

    /// A page of a group, most recently used first.
    pub fn list_hidden(&self, group: i64, p: &ListParams, key: &Key) -> Result<ListResult> {
        let (uid, search) = (self.need_group(group)?, Search::new(p)?);
        let within = |t: i64| p.from.is_none_or(|f| t >= f) && p.until.is_none_or(|u| t < u);
        let mut found: Vec<EntrySummary> = self
            .heads(key)?
            .iter()
            .filter(|(_, _, h)| h.group == uid && search.finds(h) && (within(h.created) || within(h.last_used)))
            .map(|(id, _, h)| summary(*id, h))
            .filter(|e| {
                (p.kinds.is_empty() || p.kinds.contains(&e.kind))
                    && p.pinned.is_none_or(|x| x == e.pinned)
                    && p.origin.is_none_or(|x| x == e.origin)
                    && p.tag.as_ref().is_none_or(|t| e.tags.contains(t))
                    && p.id.is_none_or(|x| x == e.id)
            })
            .collect();
        found.sort_by_key(|e| std::cmp::Reverse((p.pins_first && e.pinned, e.last_used_at, e.id)));
        let total = found.len() as u64;
        let items = found.into_iter().skip(p.offset as usize).take(p.limit.min(1000) as usize).collect();
        Ok(ListResult { total, items, incomplete: false })
    }

    pub fn hidden_summary(&self, id: i64, key: &Key) -> Result<Option<EntrySummary>> {
        Ok(self.head(id, key)?.map(|(_, h)| summary(id - FIRST_ID, &h)))
    }

    /// Like [`Self::get`]: a locked entry in the group has no text here.
    pub fn get_hidden(&self, id: i64, key: &Key) -> Result<Option<Entry>> {
        let Some((_, h)) = self.head(id, key)? else { return Ok(None) };
        let reps = self.sealed_reps(id, key)?.unwrap_or_default();
        let text = TEXT_MIMES.iter().find_map(|m| reps.iter().find(|r| r.0 == *m)).map(|r| String::from_utf8_lossy(&r.1).into_owned());
        Ok(Some(Entry {
            summary: summary(id - FIRST_ID, &h),
            text,
            mimes: h.mimes,
            image_text: h.image_text.and_then(|t| t.0).filter(|t| !t.is_empty()),
            codes: h.codes.and_then(|c| serde_json::from_str(&c.0).ok()).unwrap_or_default(),
        }))
    }

    /// The formats as they were stored; of a locked entry, its package.
    fn sealed_reps(&self, id: i64, key: &Key) -> Result<Option<Reps>> {
        let row: Option<(Uid, Vec<u8>)> = self
            .conn
            .query_row("SELECT uid, data FROM hidden_entries WHERE id = ?1", [id - FIRST_ID], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        row.map(|(uid, data)| open_data(key, &uid, &data)).transpose()
    }

    /// Like [`Self::rep`].
    pub fn hidden_rep(&self, id: i64, mime: &str, key: &Key) -> Result<Option<RepData>> {
        let reps = self.sealed_reps(id, key)?.unwrap_or_default();
        Ok(reps.into_iter().find(|r| r.0 == mime).map(|r| RepData::Inline(r.1)))
    }

    /// The formats of a hidden entry, also of a locked one.
    pub fn open_hidden(&self, id: i64, key: &Key) -> Result<Option<Reps>> {
        let (Some((_, h)), Some(reps)) = (self.head(id, key)?, self.sealed_reps(id, key)?) else { return Ok(None) };
        if !h.locked {
            return Ok(Some(reps));
        }
        let package = reps.iter().find(|r| r.0 == SEALED).ok_or_else(|| Error::Damaged("a locked entry in a hidden group is damaged".into()))?;
        vault::open_sealed(key, &h.hash, &package.1).map(Some)
    }

    /// Mark a hidden entry as just used.
    pub fn touch_hidden(&mut self, id: i64, now: i64, key: &Key) -> Result<Option<EntrySummary>> {
        let Some((uid, mut h)) = self.head(id, key)? else { return Ok(None) };
        (h.last_used, h.use_count) = (now, h.use_count + 1);
        self.put_head(id, &uid, &h, key)?;
        Ok(Some(summary(id - FIRST_ID, &h)))
    }
}

#[cfg(test)]
#[path = "hidden_tests.rs"]
mod tests;

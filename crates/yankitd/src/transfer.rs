//! Export the history to a file and import it again.
//!
//! The file is a normal tar archive:
//!
//! ```text
//! manifest.json        {"format": "yankit-history", "version": 1, …}
//! data/<blake3>        contents that are large or not text …
//! entries/000001.jsonl … used by the entries that follow them, one per line
//! …
//! end.json             {"entries": 123}; missing if the file was cut off
//! ```
//!
//! A part holds a few hundred entries, so neither side needs the whole history
//! in memory. Nothing in a file is trusted: names are only compared, never used
//! as paths, contents are checked against their hash, and kinds and previews
//! are made again from the contents.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Mutex;

use yankit_proto::{ExportParams, ImportResult, Origin, RpcError};
use yankit_store::{InsertOutcome, Restore, Retention, Store};
use serde::{Deserialize, Serialize};

use crate::config::History;
use crate::daemon::{synthetic_capture, with_store};
use crate::encryption::Slot;
use crate::ingest;
use crate::rules::Rules;

const FORMAT: &str = "yankit-history";
const VERSION: u32 = 1;
/// A part ends after this many entries or bytes.
const PART_ENTRIES: usize = 200;
const PART_BYTES: usize = 32 << 20;
/// Text up to this size is in the list of entries itself.
const INLINE_TEXT: usize = 64 << 10;
/// Larger lists are not ours: at most `PART_ENTRIES` texts, with escapes.
const MAX_LIST: u64 = 256 << 20;

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    #[serde(default)]
    created_at: i64,
}

#[derive(Serialize, Deserialize)]
struct End {
    entries: u64,
}

#[derive(Serialize, Deserialize)]
struct Item {
    created_at: i64,
    last_used_at: i64,
    #[serde(default)]
    use_count: i64,
    #[serde(default)]
    origin: Origin,
    /// Place among the pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pin: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    /// Tags added by scripts, which do not protect an entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    auto_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    formats: Vec<Format>,
}

#[derive(Serialize, Deserialize)]
struct Format {
    mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// The hash of a content in `data/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data: Option<String>,
}

fn failed(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(RpcError::TRANSFER_FAILED, e.to_string())
}

// ---------------------------------------------------------------- export

/// Write the history to `p.path`; returns the number of entries.
pub(crate) fn export(store: &Mutex<Slot>, p: &ExportParams, now: i64) -> Result<u64, RpcError> {
    use std::os::unix::fs::FileTypeExt;
    let path = absolute(&p.path)?;
    let at = |e: io::Error| failed(format!("{}: {e}", path.display()));
    // A pipe from `yankit export -`.
    if std::fs::metadata(path).is_ok_and(|m| m.file_type().is_fifo()) {
        let pipe = std::fs::OpenOptions::new().write(true).open(path).map_err(at)?;
        return write(store, p, now, pipe, &at);
    }
    let exists = || RpcError::new(RpcError::FILE_EXISTS, format!("{} exists already", path.display()));
    if !p.overwrite && path.symlink_metadata().is_ok() {
        return Err(exists());
    }
    // Only readable by its owner, and complete before it gets its name.
    let dir = path.parent().ok_or_else(|| failed("give the name of a file"))?;
    let tmp = tempfile::Builder::new().prefix(".yankit-export-").tempfile_in(dir);
    // Without the name of the temporary file.
    let mut tmp = tmp.map_err(|e| at(e.kind().into()))?;
    let entries = write(store, p, now, tmp.as_file_mut(), &at)?;
    tmp.as_file().sync_all().map_err(at)?;
    if p.overwrite {
        tmp.persist(path).map_err(|e| at(e.error))?;
    } else {
        tmp.persist_noclobber(path).map_err(|e| if e.error.kind() == io::ErrorKind::AlreadyExists { exists() } else { at(e.error) })?;
    }
    Ok(entries)
}

fn absolute(path: &str) -> Result<&Path, RpcError> {
    Some(Path::new(path)).filter(|p| p.is_absolute()).ok_or_else(|| failed(format!("{path}: not an absolute path")))
}

struct Tar<W: Write>(tar::Builder<BufWriter<W>>, u64);

impl<W: Write> Tar<W> {
    fn add(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        h.set_mtime(self.1);
        self.0.append_data(&mut h, name, data)
    }
}

fn write(
    store: &Mutex<Slot>,
    p: &ExportParams,
    now: i64,
    out: impl Write,
    at: &dyn Fn(io::Error) -> RpcError,
) -> Result<u64, RpcError> {
    let tag = p.tag.as_deref().map(|t| yankit_proto::normalize_tag(t).ok_or_else(|| failed("this is not a tag"))).transpose()?;
    let pinned = p.pinned;
    // Oldest first: importing them in this order keeps the order of equal times.
    let ids = with_store(store, move |s| s.export_ids(tag.as_deref(), pinned))?;
    let mut tar = Tar(tar::Builder::new(BufWriter::new(out)), (now / 1000).max(0) as u64);
    let manifest = Manifest { format: FORMAT.into(), version: VERSION, created_at: now };
    tar.add("manifest.json", &serde_json::to_vec_pretty(&manifest).map_err(failed)?).map_err(at)?;

    let (mut entries, mut part) = (0u64, 0);
    let (mut list, mut in_list, mut bytes) = (Vec::new(), 0, 0);
    let mut written: HashSet<String> = HashSet::new();
    let mut ids = ids.into_iter().peekable();
    while let Some(id) = ids.next() {
        // The store is free between entries, so recording goes on.
        if let Some(e) = with_store(store, |s| s.export(id))? {
            let mut formats = Vec::new();
            for (mime, data) in e.reps {
                bytes += data.len();
                let data = match String::from_utf8(data) {
                    Ok(t) if t.len() <= INLINE_TEXT => {
                        formats.push(Format { mime, text: Some(t), data: None });
                        continue;
                    }
                    Ok(t) => t.into_bytes(),
                    Err(e) => e.into_bytes(),
                };
                let hash = blake3::hash(&data).to_hex().to_string();
                if written.insert(hash.clone()) {
                    tar.add(&format!("data/{hash}"), &data).map_err(at)?;
                }
                formats.push(Format { mime, text: None, data: Some(hash) });
            }
            let s = e.summary;
            let item = Item {
                created_at: s.created_at,
                last_used_at: s.last_used_at,
                use_count: s.use_count,
                origin: s.origin,
                pin: e.pin,
                tags: e.tags,
                auto_tags: e.auto_tags,
                note: s.note,
                source_url: s.source_url,
                formats,
            };
            serde_json::to_writer(&mut list, &item).map_err(failed)?;
            list.push(b'\n');
            in_list += 1;
            entries += 1;
        }
        if in_list > 0 && (in_list >= PART_ENTRIES || bytes >= PART_BYTES || ids.peek().is_none()) {
            part += 1;
            tar.add(&format!("entries/{part:06}.jsonl"), &list).map_err(at)?;
            (in_list, bytes) = (0, 0);
            list.clear();
            written.clear();
        }
    }
    if in_list > 0 {
        // The last entries were deleted while exporting.
        tar.add(&format!("entries/{:06}.jsonl", part + 1), &list).map_err(at)?;
    }
    tar.add("end.json", &serde_json::to_vec(&End { entries }).map_err(failed)?).map_err(at)?;
    tar.0.into_inner().and_then(|mut w| w.flush()).map_err(at)?;
    Ok(entries)
}

// ---------------------------------------------------------------- import

type Reps = Vec<(String, Vec<u8>)>;

/// Read an export part by part. An error may come after some parts.
fn read(file: impl Read, max: u64, each: &mut dyn FnMut(Vec<(Item, Reps)>) -> Result<(), RpcError>) -> Result<(), RpcError> {
    let foreign = || failed("this is not a file made by `yankit export`");
    let damaged = |why: String| failed(format!("the file is damaged or incomplete: {why}"));
    let mut tar = tar::Archive::new(BufReader::new(file));
    // Contents waiting for the entries that use them; `None` if too large to be stored.
    let mut waiting: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    let (mut waiting_bytes, mut entries, mut started) = (0u64, 0u64, false);
    // Raw: no extension headers, which could ask for a lot of memory.
    for file in tar.entries().map_err(|_| foreign())?.raw(true) {
        let mut file = file.map_err(|e| if started { damaged(e.to_string()) } else { foreign() })?;
        if !file.header().entry_type().is_file() {
            continue;
        }
        let name = String::from_utf8_lossy(&file.path_bytes()).trim_start_matches("./").to_owned();
        let size = file.size();
        let mut content = |limit: u64| -> Result<Vec<u8>, RpcError> {
            if size > limit {
                return Err(damaged(format!("{name} is too large")));
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(|e| damaged(e.to_string()))?;
            if data.len() as u64 != size {
                return Err(damaged(format!("{name} is cut off")));
            }
            Ok(data)
        };
        if !started {
            if name != "manifest.json" {
                return Err(foreign());
            }
            let m: Manifest = serde_json::from_slice(&content(1 << 20)?).map_err(|_| foreign())?;
            if m.format != FORMAT {
                return Err(foreign());
            }
            if m.version > VERSION {
                return Err(failed("the file was made by a newer version of yankit"));
            }
            started = true;
        } else if let Some(hash) = name.strip_prefix("data/") {
            if size > max {
                waiting.insert(hash.to_owned(), None);
                continue;
            }
            waiting_bytes += size;
            if waiting_bytes > 2 * PART_BYTES as u64 + 8 * max {
                return Err(damaged("too much data without entries".into()));
            }
            let data = content(max)?;
            if blake3::hash(&data).to_hex().as_str() != hash {
                return Err(damaged(format!("{name} has changed")));
            }
            waiting.insert(hash.to_owned(), Some(data));
        } else if name.starts_with("entries/") {
            let list = content(MAX_LIST)?;
            let mut items = Vec::new();
            for line in list.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                let mut item: Item = serde_json::from_slice(line).map_err(|e| damaged(format!("{name}: {e}")))?;
                let mut reps = Vec::new();
                for f in std::mem::take(&mut item.formats) {
                    let data = match (f.text, f.data) {
                        (Some(t), None) => Some(t.into_bytes()),
                        (None, Some(h)) => waiting.get(&h).ok_or_else(|| damaged(format!("data/{h} is missing")))?.clone(),
                        _ => return Err(damaged(format!("{name}: a format needs text or data"))),
                    };
                    let usable = !f.mime.is_empty() && f.mime.len() <= 200 && !f.mime.contains(char::is_control);
                    if let Some(data) = data.filter(|_| usable) {
                        reps.push((f.mime, data));
                    }
                }
                items.push((item, reps));
            }
            entries += items.len() as u64;
            waiting.clear();
            waiting_bytes = 0;
            each(items)?;
        } else if name == "end.json" {
            let end: End = serde_json::from_slice(&content(1 << 20)?).map_err(|e| damaged(e.to_string()))?;
            if end.entries != entries {
                return Err(damaged(format!("it has {entries} of {} entries", end.entries)));
            }
            return Ok(());
        }
    }
    Err(if started { damaged("its end is missing".into()) } else { foreign() })
}

/// Imported entries that may have to go again, because the history is full.
/// Entries that were there before are never removed for them.
#[derive(Default)]
pub(crate) struct Added(Vec<New>);

pub(crate) struct New {
    pub id: i64,
    /// Pinned, tagged or noted.
    pub protected: bool,
    pub last_used: i64,
    pub size: i64,
}

impl Added {
    pub fn push(&mut self, new: New) {
        self.0.push(new);
    }

    /// Take out what does not fit: too old, or the oldest while a history of
    /// `count` entries and `bytes` is over its limits. Protected ones go last.
    fn overflow(&mut self, r: &Retention, now: i64, mut count: u64, mut bytes: u64) -> Vec<i64> {
        self.0.sort_by_key(|n| std::cmp::Reverse((n.protected, n.last_used, n.id)));
        let mut out = Vec::new();
        while let Some(n) = self.0.last() {
            let old = !n.protected && r.max_age_ms.is_some_and(|age| n.last_used < now - age);
            if !old && r.max_entries.is_none_or(|m| count <= m) && r.max_total_bytes.is_none_or(|m| bytes <= m) {
                break;
            }
            (count, bytes) = (count.saturating_sub(1), bytes.saturating_sub(n.size as u64));
            out.push(n.id);
            self.0.pop();
        }
        out
    }

    /// Delete what does not fit; returns what was deleted.
    pub fn fit(&mut self, s: &mut Store, r: &Retention, now: i64) -> yankit_store::Result<Vec<i64>> {
        let mut removed = Vec::new();
        loop {
            let (count, bytes) = s.usage()?;
            let ids = self.overflow(r, now, count, bytes);
            if ids.is_empty() {
                return Ok(removed);
            }
            // Again: the user may have deleted some of them already.
            removed.extend(s.delete(&ids)?);
        }
    }
}

pub(crate) struct Import<'a> {
    pub path: &'a str,
    pub dry_run: bool,
    pub hist: &'a History,
    pub retention: &'a Retention,
    pub rules: &'a Rules,
    pub now: i64,
}

impl Import<'_> {
    pub fn run(&self, store: &Mutex<Slot>) -> Result<ImportResult, RpcError> {
        let path = absolute(self.path)?;
        let at = |e: io::Error| failed(format!("{}: {e}", path.display()));
        // Checked before opening, as opening a pipe would block.
        if !std::fs::metadata(path).map_err(at)?.is_file() {
            return Err(failed(format!("{}: not a regular file", path.display())));
        }
        let max = self.hist.max_text_size.max(self.hist.max_image_size);
        let open = || std::fs::File::open(path).map_err(at);
        if self.dry_run {
            return self.dry_run(store, open()?, max);
        }
        // First the whole file: a damaged one changes nothing.
        read(open()?, max, &mut |_| Ok(()))?;

        let mut result = ImportResult::default();
        let mut added = Added::default();
        let mut new_pins = Vec::new();
        read(open()?, max, &mut |items| {
            with_store(store, |s| {
                for (item, reps) in items {
                    let Some(entry) = self.prepare(&item, reps) else {
                        result.skipped += 1;
                        continue;
                    };
                    let r = self.restore(&item);
                    let (outcome, pinned) = s.restore(entry, &r)?;
                    let e = outcome.summary();
                    if pinned {
                        new_pins.push((item.pin, e.id));
                    }
                    match outcome {
                        InsertOutcome::Inserted(e) => {
                            result.imported += 1;
                            added.push(New { id: e.id, protected: r.protects(), last_used: e.last_used_at, size: e.size_bytes });
                        }
                        InsertOutcome::Bumped(_) => result.merged += 1,
                    }
                }
                // Now, not at the end: recording goes on between the parts, and
                // applies the limits to everything.
                let gone = added.fit(s, self.retention, self.now)?.len() as u64;
                result.expired += gone;
                result.imported -= gone;
                Ok(())
            })
        })?;
        new_pins.sort_by_key(|(place, _)| *place);
        let ids: Vec<i64> = new_pins.into_iter().map(|(_, id)| id).collect();
        with_store(store, |s| s.order_pins(&ids))?;
        Ok(result)
    }

    /// Count what `run` would do.
    fn dry_run(&self, store: &Mutex<Slot>, file: std::fs::File, max: u64) -> Result<ImportResult, RpcError> {
        let mut result = ImportResult::default();
        let (mut seen, mut added, mut bytes) = (HashSet::new(), Added::default(), 0);
        read(file, max, &mut |items| {
            for (item, reps) in items {
                let Some(entry) = self.prepare(&item, reps) else {
                    result.skipped += 1;
                    continue;
                };
                if seen.contains(&entry.hash) || with_store(store, |s| s.find_by_hash(&entry.hash))?.is_some() {
                    result.merged += 1;
                    continue;
                }
                seen.insert(entry.hash);
                let size: usize = entry.reps.iter().map(|(_, d)| d.len()).sum();
                result.imported += 1;
                bytes += size as u64;
                let r = self.restore(&item);
                added.push(New { id: result.imported as i64, protected: r.protects(), last_used: r.last_used, size: size as i64 });
            }
            Ok(())
        })?;
        let (count, used) = with_store(store, |s| s.usage())?;
        result.expired = added.overflow(self.retention, self.now, count + result.imported, used + bytes).len() as u64;
        result.imported -= result.expired;
        Ok(result)
    }

    /// `None` if it is not to be stored: too large, empty, or it matches a rule.
    fn prepare(&self, item: &Item, reps: Reps) -> Option<yankit_store::NewEntry> {
        let capture = synthetic_capture(reps);
        if self.rules.match_capture(&capture) {
            return None;
        }
        let mut entry = ingest::prepare(&capture, self.hist).ok()?;
        entry.origin = item.origin;
        let web = |u: &&String| u.len() <= 8192 && !u.contains(char::is_control);
        entry.source_url = entry.source_url.or_else(|| item.source_url.as_ref().filter(web).cloned());
        entry.tags = item.auto_tags.iter().filter_map(|t| yankit_proto::normalize_tag(t)).collect();
        Some(entry)
    }

    fn restore(&self, item: &Item) -> Restore {
        // A time in the future would keep an entry at the top.
        let last_used = item.last_used_at.clamp(0, self.now);
        let mut note = item.note.clone().unwrap_or_default().trim().to_owned();
        while note.len() > yankit_proto::MAX_NOTE {
            note.pop();
        }
        Restore {
            created: item.created_at.clamp(0, last_used),
            last_used,
            use_count: item.use_count.max(0),
            pinned: item.pin.is_some(),
            tags: item.tags.iter().filter_map(|t| yankit_proto::normalize_tag(t)).collect(),
            note: Some(note).filter(|n| !n.is_empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut t = Tar(tar::Builder::new(BufWriter::new(Vec::new())), 0);
        for (name, data) in files {
            t.add(name, data).unwrap();
        }
        t.0.into_inner().unwrap().into_inner().unwrap()
    }

    fn try_read(file: &[u8]) -> Result<usize, String> {
        let mut n = 0;
        read(file, 1000, &mut |items| {
            n += items.len();
            Ok(())
        })
        .map(|()| n)
        .map_err(|e| e.message)
    }

    const MANIFEST: (&str, &[u8]) = ("manifest.json", br#"{"format":"yankit-history","version":1}"#);
    const ONE: (&str, &[u8]) =
        ("entries/1.jsonl", br#"{"created_at":1,"last_used_at":2,"formats":[{"mime":"text/plain","text":"a"}]}"#);

    #[test]
    fn refuses_what_it_cannot_trust() {
        let end: (&str, &[u8]) = ("end.json", br#"{"entries":1}"#);
        assert_eq!(try_read(&tar(&[MANIFEST, ONE, end])), Ok(1));
        // Repacked, with something added.
        assert_eq!(try_read(&tar(&[MANIFEST, ("notes.txt", b"hi"), ONE, end])), Ok(1));

        for foreign in [&b""[..], b"hello", &[0x1f, 0x8b, 8, 0], &tar(&[ONE, MANIFEST, end]), &tar(&[("manifest.json", b"{}")])] {
            assert!(try_read(foreign).unwrap_err().contains("not a file made by"));
        }
        let newer = ("manifest.json", &br#"{"format":"yankit-history","version":2}"#[..]);
        assert!(try_read(&tar(&[newer, ONE, end])).unwrap_err().contains("newer version"));
        assert!(try_read(&tar(&[MANIFEST, ONE])).unwrap_err().contains("end is missing"));
        assert!(try_read(&tar(&[MANIFEST, end])).unwrap_err().contains("0 of 1"));
        let whole = tar(&[MANIFEST, ONE, end]);
        for cut in [700, 1100, 1540, 2100] {
            assert!(try_read(&whole[..cut]).unwrap_err().contains("damaged"), "{cut}");
        }

        let hash = blake3::hash(b"data").to_hex().to_string();
        let uses = format!(r#"{{"created_at":1,"last_used_at":2,"formats":[{{"mime":"image/png","data":"{hash}"}}]}}"#);
        let uses = ("entries/1.jsonl", uses.as_bytes());
        let name = format!("data/{hash}");
        assert_eq!(try_read(&tar(&[MANIFEST, (&name, b"data"), uses, end])), Ok(1));
        assert!(try_read(&tar(&[MANIFEST, (&name, b"evil"), uses, end])).unwrap_err().contains("has changed"));
        assert!(try_read(&tar(&[MANIFEST, uses, end])).unwrap_err().contains("is missing"));
        // Larger than the limits: the entry stays, without this format.
        assert_eq!(try_read(&tar(&[MANIFEST, (&name, &[0; 2000]), uses, end])), Ok(1));
    }

    #[test]
    fn the_oldest_and_least_wanted_go_first() {
        let mut a = Added::default();
        for (id, protected, last_used) in [(1, true, 10), (2, false, 50), (3, false, 40), (4, false, 60)] {
            a.push(New { id, protected, last_used, size: 5 });
        }
        let none = Retention::default();
        assert!(a.overflow(&none, 100, 1000, 1000).is_empty());
        assert_eq!(a.overflow(&Retention { max_age_ms: Some(55), ..none.clone() }, 100, 9, 9), [3]);
        assert_eq!(a.overflow(&Retention { max_entries: Some(9), ..none.clone() }, 100, 10, 0), [2]);
        assert_eq!(a.overflow(&Retention { max_total_bytes: Some(4), ..none }, 100, 2, 10), [4, 1]);
    }
}

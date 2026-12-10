//! Import Klipper's history (DESIGN.md §11, §15):
//!
//! - Plasma 6.3+: `history3.sqlite`, with each representation in
//!   `data/<entry uuid>/<data uuid>`;
//! - Plasma 5 and 6.0–6.2: `history2.lst`, a QDataStream file.
//!
//! Only reads; Klipper's files are never changed.

use std::path::{Path, PathBuf};

use qlip_wayland::choose_mimes;

/// One history item, newest first in the returned list.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub reps: Vec<(String, Vec<u8>)>,
    pub created_ms: i64,
    pub last_used_ms: i64,
    pub pinned: bool,
}

pub fn default_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("klipper"))
}

/// Read the history at `path`: a Klipper data directory (the SQLite history
/// is preferred to the older file), or one of the two history files.
pub fn klipper(path: &Path) -> Result<Vec<Item>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let (db, lst) = if path.is_dir() {
        (path.join("history3.sqlite"), path.join("history2.lst"))
    } else {
        (path.to_owned(), path.to_owned())
    };
    if db.is_file() && db.extension().is_some_and(|e| e == "sqlite") {
        return sqlite(&db).map_err(|e| fail(&e));
    }
    if lst.is_file() {
        let data = std::fs::read(&lst).map_err(|e| fail(&e))?;
        let mtime = std::fs::metadata(&lst)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        return history2(&data, mtime).map_err(|e| fail(&e));
    }
    Err(fail(&"no Klipper history (history3.sqlite or history2.lst) found"))
}

/// Keep what a live capture would keep from the offered MIME types.
fn keep_wanted(reps: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    let offered: Vec<String> = reps.iter().map(|(m, _)| m.clone()).collect();
    let wanted = choose_mimes(&offered);
    reps.into_iter().filter(|(m, _)| wanted.contains(m)).collect()
}

// ------------------------------------------------------------ history3.sqlite

/// Read from a private copy of the database and its WAL: SQLite would
/// otherwise create `-wal`/`-shm` files next to Klipper's database even when
/// opened read-only, and could hit SQLITE_BUSY while Klipper writes.
fn sqlite(db: &Path) -> Result<Vec<Item>, String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let copy = tmp.path().join("history3.sqlite");
    std::fs::copy(db, &copy).map_err(|e| e.to_string())?;
    for side in ["-wal", "-shm"] {
        let mut from = db.as_os_str().to_owned();
        from.push(side);
        let mut to = copy.as_os_str().to_owned();
        to.push(side);
        match std::fs::copy(&from, &to) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", Path::new(&from).display())),
        }
    }
    read_sqlite(&copy, &db.with_file_name("data")).map_err(|e| e.to_string())
}

fn read_sqlite(db: &Path, data_dir: &Path) -> rusqlite::Result<Vec<Item>> {
    let conn = rusqlite::Connection::open(db)?;
    let mut entries = conn.prepare(
        "SELECT uuid, added_time, last_used_time, text, coalesce(starred, 0) FROM main ORDER BY added_time DESC",
    )?;
    let mut aux = conn.prepare("SELECT mimetype, data_uuid FROM aux WHERE uuid = ?1")?;
    let rows = entries.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, Option<f64>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, bool>(4)?,
        ))
    })?;
    let mut items = Vec::new();
    for row in rows {
        let (uuid, added, used, text, starred) = row?;
        let mut reps = Vec::new();
        for r in aux.query_map([&uuid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (mime, data_uuid) = r?;
            // A missing or unreadable file only loses that representation.
            if let Ok(data) = std::fs::read(data_dir.join(&uuid).join(&data_uuid)) {
                reps.push((mime, data));
            }
        }
        if let Some(text) = text
            && !reps.iter().any(|(m, _)| m.starts_with("text/plain"))
        {
            reps.push(("text/plain;charset=utf-8".into(), text.into_bytes()));
        }
        let created_ms = (added * 1000.0) as i64;
        items.push(Item {
            reps: keep_wanted(reps),
            created_ms,
            last_used_ms: used.map_or(created_ms, |u| (u * 1000.0) as i64).max(created_ms),
            pinned: starred,
        });
    }
    Ok(items)
}

// ------------------------------------------------------------ history2.lst

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("the file ends early")]
    Eof,
    #[error("checksum mismatch: the file is damaged")]
    Checksum,
    #[error("unknown item type {0:?}")]
    UnknownType(String),
    #[error("invalid {0}")]
    Invalid(&'static str),
}

/// Big-endian QDataStream reader over a byte slice.
struct Stream<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Stream<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ParseError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len()).ok_or(ParseError::Eof)?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, ParseError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn at_end(&self) -> bool {
        self.pos >= self.data.len()
    }
    /// `QByteArray` (and `const char*`): length, then bytes; 0xFFFFFFFF is null.
    fn bytes(&mut self) -> Result<&'a [u8], ParseError> {
        match self.u32()? {
            u32::MAX => Ok(&[]),
            n => self.take(n as usize),
        }
    }
    /// `QString`: byte length, then UTF-16BE; 0xFFFFFFFF is null.
    fn string(&mut self) -> Result<String, ParseError> {
        let raw = self.bytes()?;
        if raw.len() % 2 != 0 {
            return Err(ParseError::Invalid("string"));
        }
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        Ok(String::from_utf16_lossy(&units))
    }
    /// A PNG written in place (`QImage` serialization): walk its chunks to IEND.
    fn png(&mut self) -> Result<&'a [u8], ParseError> {
        let start = self.pos;
        if self.take(8)? != b"\x89PNG\r\n\x1a\n" {
            return Err(ParseError::Invalid("image"));
        }
        loop {
            let len = self.u32()? as usize;
            let kind = self.take(4)?;
            self.take(len.checked_add(4).ok_or(ParseError::Eof)?)?; // data + CRC
            if kind == b"IEND" {
                return Ok(&self.data[start..self.pos]);
            }
        }
    }
}

/// Parse `history2.lst`. Its items carry no timestamps, so they get
/// `newest_ms`, `newest_ms - 1`, … to keep their order. Like Klipper, a
/// damaged item ends the list but keeps the items before it.
pub fn history2(file: &[u8], newest_ms: i64) -> Result<Vec<Item>, ParseError> {
    let mut items = Vec::new();
    match history2_into(file, newest_ms, &mut items) {
        Err(e) if !items.is_empty() => {
            tracing::warn!("history2.lst: {e} after {} items; importing those", items.len());
            Ok(items)
        }
        Err(e) => Err(e),
        Ok(()) => Ok(items),
    }
}

fn history2_into(file: &[u8], newest_ms: i64, items: &mut Vec<Item>) -> Result<(), ParseError> {
    let mut outer = Stream { data: file, pos: 0 };
    let crc = outer.u32()?;
    let body = outer.bytes()?;
    if crc32(body) != crc {
        return Err(ParseError::Checksum);
    }
    let mut s = Stream { data: body, pos: 0 };
    let _version = s.bytes()?; // e.g. "6.2.5\0"
    while !s.at_end() {
        let kind = s.string()?;
        let reps = match kind.as_str() {
            "string" => vec![("text/plain;charset=utf-8".to_owned(), s.string()?.into_bytes())],
            "url" => {
                let n = s.u32()?;
                let mut list = String::new();
                for _ in 0..n {
                    let url = s.bytes()?;
                    list.push_str(&String::from_utf8_lossy(url));
                    list.push_str("\r\n");
                }
                let meta = s.u32()?;
                for _ in 0..meta {
                    s.string()?;
                    s.string()?;
                }
                let _cut = s.u32()?;
                vec![("text/uri-list".to_owned(), list.into_bytes())]
            }
            "image" => match s.u32()? {
                0 => Vec::new(), // null image
                _ => vec![("image/png".to_owned(), s.png()?.to_vec())],
            },
            other => return Err(ParseError::UnknownType(other.to_owned())),
        };
        let t = newest_ms - items.len() as i64;
        items.push(Item { reps, created_ms: t, last_used_ms: t, pinned: false });
    }
    Ok(())
}

/// CRC-32 (IEEE), as `KZip`/zlib compute it for Klipper's checksum.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qstring(s: &str) -> Vec<u8> {
        let units: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        [(units.len() as u32).to_be_bytes().to_vec(), units].concat()
    }
    fn qbytes(b: &[u8]) -> Vec<u8> {
        [(b.len() as u32).to_be_bytes().to_vec(), b.to_vec()].concat()
    }
    fn png() -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [(&b"IHDR"[..], &[0u8; 13][..]), (b"IEND", &[])] {
            p.extend((data.len() as u32).to_be_bytes());
            p.extend(kind);
            p.extend(data);
            p.extend([0; 4]);
        }
        p
    }

    #[test]
    fn parses_history2() {
        let mut body = qbytes(b"6.2.5\0");
        body.extend(qstring("string"));
        body.extend(qstring("héllo ✓"));
        body.extend(qstring("url"));
        body.extend(2u32.to_be_bytes());
        body.extend(qbytes(b"file:///tmp/a"));
        body.extend(qbytes(b"file:///tmp/b"));
        body.extend(1u32.to_be_bytes());
        body.extend(qstring("k"));
        body.extend(qstring("v"));
        body.extend(0u32.to_be_bytes());
        body.extend(qstring("image"));
        body.extend(1u32.to_be_bytes());
        body.extend(png());
        let file = [crc32(&body).to_be_bytes().to_vec(), qbytes(&body)].concat();

        let items = history2(&file, 1000).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].reps, [("text/plain;charset=utf-8".to_owned(), "héllo ✓".as_bytes().to_vec())]);
        assert_eq!(items[1].reps[0].1, b"file:///tmp/a\r\nfile:///tmp/b\r\n");
        assert_eq!(items[2].reps, [("image/png".to_owned(), png())]);
        assert_eq!(items.iter().map(|i| i.created_ms).collect::<Vec<_>>(), [1000, 999, 998]);

        let mut damaged = file.clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(matches!(history2(&damaged, 0), Err(ParseError::Checksum)));
        assert!(matches!(history2(&file[..20], 0), Err(ParseError::Checksum | ParseError::Eof)));

        // A damaged item keeps the ones before it (the checksum is valid here).
        let mut body2 = body.clone();
        body2.extend(qstring("mystery"));
        let file2 = [crc32(&body2).to_be_bytes().to_vec(), qbytes(&body2)].concat();
        assert_eq!(history2(&file2, 1000).unwrap().len(), 3);
    }

    #[test]
    fn crc_matches_zlib() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn reads_history3() {
        let dir = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("history3.sqlite")).unwrap();
        conn.execute_batch(
            "CREATE TABLE main (uuid char(40) PRIMARY KEY, added_time REAL NOT NULL, last_used_time REAL,
                                mimetypes TEXT NOT NULL, text NTEXT, starred BOOLEAN);
             CREATE TABLE aux (uuid char(40) NOT NULL, mimetype TEXT NOT NULL, data_uuid char(40) NOT NULL,
                               PRIMARY KEY (uuid, mimetype));
             INSERT INTO main VALUES ('a', 100.5, 200.0, 'text/plain', 'only in column', 1);
             INSERT INTO main VALUES ('b', 300.0, NULL, 'text/html,image/png,application/x-kde-onlyReplaceEmpty', NULL, 0);
             INSERT INTO aux VALUES ('b', 'image/png', 'd1');
             INSERT INTO aux VALUES ('b', 'application/x-kde-onlyReplaceEmpty', 'd2');
             INSERT INTO aux VALUES ('b', 'text/html', 'missing');",
        )
        .unwrap();
        drop(conn);
        std::fs::create_dir_all(dir.path().join("data/b")).unwrap();
        std::fs::write(dir.path().join("data/b/d1"), png()).unwrap();
        std::fs::write(dir.path().join("data/b/d2"), b"1").unwrap();

        let before: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        let items = klipper(dir.path()).unwrap();
        let after: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(before, after, "nothing is written next to Klipper's files");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].reps, [("image/png".to_owned(), png())]);
        assert_eq!((items[0].created_ms, items[0].last_used_ms, items[0].pinned), (300_000, 300_000, false));
        assert_eq!(items[1].reps, [("text/plain;charset=utf-8".to_owned(), b"only in column".to_vec())]);
        assert_eq!((items[1].created_ms, items[1].last_used_ms, items[1].pinned), (100_500, 200_000, true));
    }
}

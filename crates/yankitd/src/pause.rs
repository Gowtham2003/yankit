//! The paused state, kept in `paused.json` in the data directory so that a
//! restart does not silently resume recording. No file means recording.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    /// When recording resumes by itself (Unix ms); `None` = not by itself.
    pub until: Option<i64>,
}

impl Pause {
    pub fn is_over(&self, now: i64) -> bool {
        self.until.is_some_and(|t| now >= t)
    }
}

/// The saved state. A file that cannot be read counts as paused: better to
/// miss a copy than to record one the user meant to keep out.
pub fn load(path: &Path) -> Option<Pause> {
    let parsed = match std::fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => Err(e.to_string()),
    };
    Some(parsed.unwrap_or_else(|e| {
        tracing::error!("{}: {e}; recording stays paused until `yankit resume`", path.display());
        Pause::default()
    }))
}

pub fn save(path: &Path, state: Option<Pause>) -> std::io::Result<()> {
    match state {
        Some(p) => {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec(&p)?)?;
            std::fs::rename(&tmp, path)
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

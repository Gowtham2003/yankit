//! Find a color scheme for the popup. The QML `Theme` singleton parses it and
//! accepts several shapes (see Theme.qml), so this only locates and reads it.

use std::path::PathBuf;

/// The first readable scheme file, as raw JSON text ("" = built-in colors).
pub fn load() -> String {
    candidates()
        .into_iter()
        .find_map(|p| std::fs::read_to_string(&p).ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_default()
}

fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("QLIP_THEME") {
        out.push(PathBuf::from(p));
    }
    if let Some(c) = dirs_config() {
        out.push(c.join("qlip").join("theme.json"));
    }
    // Caelestia shell writes its current Material 3 scheme here.
    if let Some(state) = dirs_state() {
        out.push(state.join("caelestia").join("scheme.json"));
    }
    out
}

fn dirs_config() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

fn dirs_state() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
}

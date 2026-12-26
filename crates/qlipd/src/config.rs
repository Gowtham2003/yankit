//! `$XDG_CONFIG_HOME/qlip/config.toml` (DESIGN.md §10). Only the keys the
//! daemon uses so far; unknown keys are ignored so later milestones can add
//! sections without breaking older daemons.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub history: History,
    pub privacy: Privacy,
    pub ui: Ui,
    pub paste: Paste,
    pub ocr: Ocr,
    pub qr: Qr,
    pub scripts: Scripts,
    /// `[[actions]]`: commands offered for entries whose text matches.
    pub actions: Vec<ActionConfig>,
}

/// Pasting the chosen entry into the window that had the keyboard.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Paste {
    pub enabled: bool,
    pub keys: PasteKeys,
    /// How long the window gets to take the keyboard back from the popup.
    pub delay_ms: u64,
    /// Also paste text of several lines. A terminal may run them.
    pub multiline: bool,
}

impl Default for Paste {
    fn default() -> Self {
        Self { enabled: false, keys: PasteKeys::default(), delay_ms: 50, multiline: true }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PasteKeys {
    /// Works on every keyboard layout, and in terminals.
    #[default]
    #[serde(rename = "shift+insert")]
    ShiftInsert,
    /// By position: the key that is V on a US keyboard.
    #[serde(rename = "ctrl+v")]
    CtrlV,
    #[serde(rename = "ctrl+shift+v")]
    CtrlShiftV,
}

impl PasteKeys {
    /// Linux key codes.
    pub fn codes(self) -> &'static [u32] {
        match self {
            Self::ShiftInsert => &[42, 110],
            Self::CtrlV => &[29, 47],
            Self::CtrlShiftV => &[29, 42, 47],
        }
    }
}

/// Reading the text in images, so that search finds them.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Ocr {
    pub enabled: bool,
    /// Tesseract's names, such as `eng` or `chi_sim`.
    pub languages: Vec<String>,
    /// Another program than Tesseract. The image is on its stdin, the text on
    /// its stdout; `{languages}` stands for them, joined with `+`.
    pub command: Vec<String>,
}

impl Default for Ocr {
    fn default() -> Self {
        Self { enabled: false, languages: vec!["eng".into()], command: Vec::new() }
    }
}

/// Reading QR codes in images.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Qr {
    pub enabled: bool,
}

impl Default for Qr {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Lua scripts (`scripts/*.lua` next to config.toml).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Scripts {
    pub enabled: bool,
    /// `[scripts."name.lua"]`, by file name.
    #[serde(flatten)]
    pub scripts: std::collections::BTreeMap<String, ScriptConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScriptConfig {
    /// What the script may do beyond handling text.
    pub capabilities: Vec<Capability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Run programs.
    Exec,
    /// Use the network.
    Net,
    /// Keep files in a folder of its own.
    Fs,
}

impl Default for Scripts {
    fn default() -> Self {
        Self { enabled: true, scripts: Default::default() }
    }
}

/// How qlip-ui looks. The daemon only stores and validates these.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Ui {
    pub style: Style,
    pub palette: Palette,
    pub icons: Icons,
    /// Show pinned entries above the others.
    pub pins_on_top: bool,
    /// How many pins the popup shows before "Show all".
    pub pins_shown: u32,
    pub tray: Tray,
    /// How the preview shows entries that have HTML, until switched there.
    pub preview_format: PreviewFormat,
}

impl Default for Ui {
    fn default() -> Self {
        Self { style: Style::default(), palette: Palette::default(), icons: Icons::default(), pins_on_top: true, pins_shown: 5, tray: Tray::default(), preview_format: PreviewFormat::default() }
    }
}

/// Shapes and density.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// `plasma` in a KDE session, else `material`.
    #[default]
    Auto,
    Material,
    Plasma,
    /// Translucent, with the background blurred where the compositor can.
    Glass,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewFormat {
    #[default]
    Formatted,
    Plain,
}

/// When the tray icon is there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tray {
    Always,
    /// Only while recording is paused.
    #[default]
    Paused,
    Never,
}

/// Icon set; independent of the style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Icons {
    /// `system` with the Plasma style, else `phosphor`.
    #[default]
    Auto,
    /// The desktop's icon theme.
    System,
    /// The bundled Phosphor icons.
    Phosphor,
}

/// Colors; independent of the style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Palette {
    /// qlip's theme.json if there is one, else what suits the style.
    #[default]
    Auto,
    /// Plasma's color scheme and accent color.
    System,
    /// A theme file (theme.json, or Caelestia's scheme).
    Scheme,
    /// qlip's own dark palette.
    Builtin,
}

/// Keep the clipboard and the primary selection (mouse highlight) in step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sync {
    #[default]
    Off,
    /// Copying also sets the selection, so middle-click pastes the last copy.
    ToSelection,
    /// Both ways: highlighting text also replaces the clipboard (Klipper's
    /// "synchronize"). Highlights are still only recorded if `ignore_primary`
    /// is false.
    Both,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionOutput {
    /// Run the command and forget it (it may keep running, like an editor).
    #[default]
    Ignore,
    /// The command's stdout becomes a new entry and is copied.
    Copy,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionConfig {
    pub name: String,
    /// Offered only when the entry's text matches (Rust regex syntax).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// Offered only for these kinds (`text`, `url`, `code`, `color`, `image`, `files`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<qlip_proto::Kind>,
    /// Run with `sh -c`. The text is on stdin and in `$QLIP_TEXT`; `%s` is
    /// replaced by the shell-quoted text.
    pub command: String,
    #[serde(default)]
    pub output: ActionOutput,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct History {
    /// 0 = unlimited.
    pub max_entries: u64,
    #[serde(deserialize_with = "size")]
    pub max_total_size: u64,
    /// 0 = keep forever.
    /// Written back as seconds (a plain number means seconds).
    #[serde(deserialize_with = "duration_ms", serialize_with = "ms_as_secs")]
    pub max_age: i64,
    pub ignore_primary: bool,
    pub ignore_images: bool,
    pub prevent_empty: bool,
    pub skip_whitespace: bool,
    /// A primary selection must stay unchanged this long before it is stored.
    pub primary_settle_ms: u64,
    /// A mouse selection made within this many seconds that contains, or is
    /// contained in, the previous one replaces it (0 = never merge).
    pub primary_merge_secs: u64,
    pub sync: Sync,
    #[serde(deserialize_with = "size")]
    pub max_text_size: u64,
    #[serde(deserialize_with = "size")]
    pub max_image_size: u64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            max_entries: 25_000,
            max_total_size: 2 << 30,
            max_age: 0,
            // Highlighting text is not copying: record mouse selections only on request.
            ignore_primary: true,
            ignore_images: false,
            prevent_empty: true,
            skip_whitespace: true,
            primary_settle_ms: 400,
            primary_merge_secs: 10,
            sync: Sync::Off,
            max_text_size: 5 << 20,
            max_image_size: 50 << 20,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Privacy {
    pub respect_secret_hint: bool,
    /// Copies whose text matches one of these are not saved (Rust regex
    /// syntax; see `rules::Rules`).
    pub ignore_text: Vec<String>,
    /// Empty the clipboard this long after each copy; 0 = never. The history
    /// keeps the entry.
    #[serde(deserialize_with = "duration_ms", serialize_with = "ms_as_secs")]
    pub clear_after: i64,
    /// Ask for the password of locked entries again this long after they were
    /// last used; 0 = only once the screen was locked.
    #[serde(deserialize_with = "duration_ms", serialize_with = "ms_as_secs")]
    pub relock_after: i64,
}

impl Default for Privacy {
    fn default() -> Self {
        Self { respect_secret_hint: true, ignore_text: Vec::new(), clear_after: 0, relock_after: 5 * 60_000 }
    }
}

impl Config {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("qlip").join("config.toml"))
    }

    /// Load `path`; a missing file means defaults.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// What the Wayland thread should read, for these settings.
    pub fn read_options(&self) -> qlip_wayland::ReadOptions {
        let h = &self.history;
        qlip_wayland::ReadOptions {
            max_bytes: h.max_text_size.max(h.max_image_size) as usize,
            // `sync = "both"` follows the selection even when it is not recorded.
            primary: !h.ignore_primary || h.sync == Sync::Both,
            ..Default::default()
        }
    }

    pub fn retention(&self) -> qlip_store::Retention {
        let h = &self.history;
        qlip_store::Retention {
            max_entries: (h.max_entries > 0).then_some(h.max_entries),
            max_total_bytes: (h.max_total_size > 0).then_some(h.max_total_size),
            max_age_ms: (h.max_age > 0).then_some(h.max_age),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NumOrStr {
    Num(u64),
    Str(String),
}

/// `1048576`, `"512KiB"`, `"5MiB"`, `"2GiB"`, `"1G"`, `"300kb"`.
fn size<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    match NumOrStr::deserialize(d)? {
        NumOrStr::Num(n) => Ok(n),
        NumOrStr::Str(s) => parse_size(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid size {s:?}"))),
    }
}

pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let num: f64 = num.parse().ok()?;
    let mult: u64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return None,
    };
    Some((num * mult as f64) as u64)
}

/// `0`, `"0"`, `"90m"`, `"12h"`, `"30d"`, `"2w"` → milliseconds.
fn duration_ms<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    match NumOrStr::deserialize(d)? {
        NumOrStr::Num(n) => Ok(n as i64 * 1000),
        NumOrStr::Str(s) => {
            qlip_proto::parse_duration_ms(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid duration {s:?}")))
        }
    }
}

fn ms_as_secs<S: Serializer>(ms: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_i64(ms / 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_empty() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.history.max_entries, 25_000);
        assert!(c.history.prevent_empty);
        assert!(c.history.ignore_primary, "mouse selections are not recorded by default");
        assert_eq!(c.retention().max_age_ms, None);
    }

    #[test]
    fn units() {
        let c = Config::parse(
            r#"
            [history]
            max_total_size = "1.5GiB"
            max_age = "30d"
            max_text_size = 1024
            ignore_primary = false
            [ui]
            width = 900
            "#,
        )
        .unwrap();
        assert_eq!(c.history.max_total_size, 1_610_612_736);
        assert_eq!(c.history.max_age, 30 * 86_400_000);
        assert_eq!(c.history.max_text_size, 1024);
        assert!(!c.history.ignore_primary);
    }

    #[test]
    fn script_capabilities() {
        let c = Config::parse("[scripts]\nenabled = false\n[scripts.\"a.lua\"]\ncapabilities = [\"exec\", \"net\"]").unwrap();
        assert!(!c.scripts.enabled);
        assert_eq!(c.scripts.scripts["a.lua"].capabilities, [Capability::Exec, Capability::Net]);
        let c = Config::parse("[scripts.\"a.lua\"]\ncapabilities = []").unwrap();
        assert!(c.scripts.enabled, "on unless switched off");
        assert!(Config::parse("[scripts.\"a.lua\"]\ncapabilities = [\"root\"]").is_err());
        assert!(Config::parse("[scripts.\"a.lua\"]\ncapability = [\"net\"]").is_err(), "typos are not ignored");
    }

    #[test]
    fn bad_values_error() {
        assert!(Config::parse("[history]\nmax_total_size = \"lots\"").is_err());
        assert!(Config::parse("[history]\nmax_age = \"3y\"").is_err());
    }
}

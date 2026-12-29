//! IPC protocol between `yankitd` and its clients.
//!
//! JSON-RPC 2.0, one JSON object per line, over the Unix socket returned by
//! [`socket_path`]. Clients send [`Request`]s; the daemon answers each with a
//! [`Response`] and, after `subscribe`, pushes [`Notification`]s.

use std::path::PathBuf;

pub mod keys;
mod client;
pub use client::{Client, ClientError, save_as};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `$XDG_RUNTIME_DIR/yankit.sock` (falls back to `/tmp/yankit-$UID.sock`).
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("YANKIT_SOCKET") {
        return PathBuf::from(p);
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("yankit.sock"),
        None => PathBuf::from(format!("/tmp/yankit-{}.sock", uid())),
    }
}

fn uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0)
}

// ---------------------------------------------------------------- envelope

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: &str, params: impl Serialize) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(id.into()),
            method: method.into(),
            params: serde_json::to_value(params).unwrap_or(Value::Null),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Response {
    pub fn ok(id: Value, result: Value) -> Self {
        Self { jsonrpc: "2.0".into(), id, result: Some(result), error: None }
    }

    pub fn err(id: Value, error: RpcError) -> Self {
        Self { jsonrpc: "2.0".into(), id, result: None, error: Some(error) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub const PARSE: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL: i64 = -32603;
    /// yankit-specific: the entry id does not exist.
    pub const NOT_FOUND: i64 = 1;
    /// yankit-specific: the clipboard (Wayland) side is unavailable.
    pub const NO_CLIPBOARD: i64 = 2;
    /// An action could not run, failed, or timed out.
    pub const ACTION_FAILED: i64 = 3;
    /// The Klipper history could not be read.
    pub const IMPORT_FAILED: i64 = 4;
    /// Another program uses this shortcut; `replace` takes it.
    pub const SHORTCUT_TAKEN: i64 = 5;
    /// The desktop has no shortcut service yankit can use.
    pub const NO_SHORTCUTS: i64 = 6;
    /// The regular expression is not valid (yet).
    pub const BAD_PATTERN: i64 = 7;
    /// The history is encrypted, and its key is not available yet.
    pub const LOCKED: i64 = 8;
    /// Encryption could not be switched, or the key is wrong or missing.
    pub const ENCRYPTION_FAILED: i64 = 9;
    /// The history could not be exported or imported.
    pub const TRANSFER_FAILED: i64 = 10;
    /// `export` would replace a file.
    pub const FILE_EXISTS: i64 = 11;
    /// The entry is locked, and the password was not given yet (`locks.open`).
    pub const LOCKS_CLOSED: i64 = 12;
    /// The password or recovery key is wrong.
    pub const WRONG_PASSWORD: i64 = 13;
    /// No password for locked entries was chosen yet (`locks.setup`).
    pub const NO_PASSWORD: i64 = 14;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

impl std::error::Error for RpcError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notification {
    pub jsonrpc: String,
    pub method: String,
    pub params: Value,
}

impl Notification {
    pub fn new(event: &DaemonEvent) -> Self {
        let value = serde_json::to_value(event).unwrap_or(Value::Null);
        let (method, params) = match value {
            Value::Object(mut m) => {
                let method = m.remove("event").and_then(|v| v.as_str().map(str::to_owned));
                (method.unwrap_or_default(), Value::Object(m))
            }
            other => (String::new(), other),
        };
        Self { jsonrpc: "2.0".into(), method, params }
    }
}

/// A line from the daemon: either a response or a pushed notification.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Response(Response),
    Notification(Notification),
}

// ---------------------------------------------------------------- data types

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Url,
    Code,
    Color,
    Image,
    Files,
    Other,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Url => "url",
            Kind::Code => "code",
            Kind::Color => "color",
            Kind::Image => "image",
            Kind::Files => "files",
            Kind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "text" => Kind::Text,
            "url" => Kind::Url,
            "code" => Kind::Code,
            "color" => Kind::Color,
            "image" => Kind::Image,
            "files" => Kind::Files,
            "other" => Kind::Other,
            _ => return None,
        })
    }
}

/// Where an entry came from: an explicit copy, or a mouse selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    Clipboard,
    Primary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    #[default]
    Clipboard,
    Primary,
    Both,
}

/// One row of the history list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntrySummary {
    pub id: i64,
    pub kind: Kind,
    /// Single line, at most ~200 characters.
    pub preview: String,
    /// `primary` until the same content is also copied to the clipboard.
    #[serde(default)]
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Unix time in milliseconds.
    pub created_at: i64,
    pub last_used_at: i64,
    pub use_count: i64,
    pub pinned: bool,
    pub size_bytes: i64,
    /// Sorted; see [`normalize_tag`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The user's own text about the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The global shortcut that pastes it, such as `Meta+1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Where a regex search or a near match was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<Snippet>,
    /// It only nearly matches, see [`ListParams::similar`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub similar: bool,
    /// Its content is encrypted; `preview` is the name the user gave it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// It is in a hidden group, see [`GroupInfo`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// A line of an entry's text, to show instead of its preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub text: String,
    /// The matches: first character and length, in characters.
    pub ranges: Vec<(u32, u32)>,
}

/// Longest note, in bytes.
pub const MAX_NOTE: usize = 4096;

/// A full entry, as returned by `get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub summary: EntrySummary,
    /// Full text content, when the entry has a text representation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Stored MIME types.
    pub mimes: Vec<String>,
    /// The text that was read in an image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_text: Option<String>,
    /// What the QR codes in an image say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codes: Vec<String>,
}

// ---------------------------------------------------------------- params / results

fn default_limit() -> u32 {
    100
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ListParams {
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "default_limit")]
    pub limit: u32,
    /// Case-insensitive substring search; whitespace-separated terms are ANDed.
    /// `#word` also finds entries with a tag that starts with `word`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// `query` is one regular expression (Rust syntax, ignoring case), matched
    /// against the text and the note.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub regex: bool,
    /// If a search finds little, also return entries with words that are almost
    /// those in `query`: after the exact ones, on the first page, marked `similar`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub similar: bool,
    /// Restrict to these kinds (empty = all).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<Kind>,
    /// `Some(true)` = only pinned, `Some(false)` = only unpinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    /// Only entries from this origin (e.g. `clipboard` hides mouse selections).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// Only entries with this tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Only this hidden group, which needs the password (`locks.open`).
    /// Without it, hidden entries are never listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<i64>,
    /// Pinned entries first, in the order of the pins; then most recent first.
    #[serde(default)]
    pub pins_first: bool,
    /// Copied or last used then: `today`, `3d`, `2026-12-24`, `mon..wed`…
    /// `@today` in `query` does the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Only this entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    /// `when` as Unix times in milliseconds: from, and before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListResult {
    pub total: u64,
    pub items: Vec<EntrySummary>,
    /// A regex search ran out of time: older entries were not searched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdParams {
    pub id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdsParams {
    pub ids: Vec<i64>,
}

/// `tag` / `untag`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagParams {
    pub ids: Vec<i64>,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TagInfo {
    pub name: String,
    /// How many entries have it.
    pub count: u64,
}

/// A hidden group: a named set of entries that only appear once the password
/// for locked entries was given. All `groups.*` methods need it, and entries of
/// a group can only be read, copied, pasted, deleted and moved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: i64,
    pub name: String,
    /// How many entries it has.
    pub count: u64,
}

/// `groups` result, by name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupsResult {
    pub groups: Vec<GroupInfo>,
}

/// `groups.add`, and `groups.rename` with `id`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupNameParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub name: String,
}

/// `groups.remove`: its entries go back to the history, unless `delete`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupRemoveParams {
    pub id: i64,
    #[serde(default)]
    pub delete: bool,
}

/// `groups.move`: put entries into a group, or (without one) back into the
/// history. Returns a [`CountResult`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupMoveParams {
    pub ids: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<i64>,
}

/// `tags` result, most used first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TagsResult {
    pub tags: Vec<TagInfo>,
}

/// The stored form of a tag: lower case, without `#`, spaces as `-`.
/// `None` if nothing is left or it is too long.
pub fn normalize_tag(tag: &str) -> Option<String> {
    let t = tag.trim().trim_start_matches('#').to_lowercase();
    let t = t.split_whitespace().collect::<Vec<_>>().join("-");
    (!t.is_empty() && t.chars().count() <= 40 && !t.contains(char::is_control)).then_some(t)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivateParams {
    pub id: i64,
    #[serde(default)]
    pub target: Target,
    /// Only the text, without formatting.
    #[serde(default)]
    pub plain: bool,
    /// As a file that other programs can paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFormat>,
}

/// A kind of file that an entry can become.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Txt,
    Html,
    Md,
    Png,
}

impl FileFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "txt" => Some(Self::Txt),
            "html" | "htm" => Some(Self::Html),
            "md" | "markdown" => Some(Self::Md),
            "png" => Some(Self::Png),
            _ => None,
        }
    }
}

/// `file`: make a file of an entry. It is private and does not stay for long.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileParams {
    pub id: i64,
    /// Absent: an image as it is, other entries as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<FileFormat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileResult {
    pub path: String,
    /// The same as a `file://` address.
    pub uri: String,
}

/// `skip_next`: do not save what is copied next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkipNextParams {
    /// Also empty the clipboard this long after that copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_after_secs: Option<u64>,
    /// Save it after all.
    #[serde(default)]
    pub cancel: bool,
}

/// `paste`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasteParams {
    pub id: i64,
    #[serde(default)]
    pub plain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFormat>,
}

/// `pin.move`: put the pin `id` in the place of the pin `to`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MovePinParams {
    pub id: i64,
    pub to: i64,
}

/// All pins, in their order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinOrder {
    pub ids: Vec<i64>,
}

/// `join`: make one new entry of the texts of several.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinParams {
    pub ids: Vec<i64>,
    /// Between the texts; a line break if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator: Option<String>,
    /// Sort by last use instead of keeping the given order.
    #[serde(default)]
    pub oldest_first: bool,
    /// Also put it on the clipboard.
    #[serde(default)]
    pub copy: bool,
}

/// `lock`: encrypt an entry. A locked one only gets the new name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LockParams {
    pub id: i64,
    /// Shown instead of the content.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocksStatus {
    /// A password was chosen.
    pub password: bool,
    /// It was given, so locked entries can be used.
    pub open: bool,
    /// How many entries are locked.
    pub entries: u64,
}

// Those with a password are not `Debug`, so that nothing logs it.

/// `locks.setup`: choose the password.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LocksSetupParams {
    pub password: String,
    /// Return a recovery key. It is not shown again.
    #[serde(default)]
    pub recovery: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LocksSetupResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_key: Option<String>,
}

/// `locks.open`: one of the two.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LocksOpenParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_key: Option<String>,
}

/// `locks.password`: change it, with the old one or the recovery key.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LocksPasswordParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_key: Option<String>,
    pub new: String,
}

/// `locks.read`: what is in a locked entry.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LockedContent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub mimes: Vec<String>,
}

/// `compare`: the differences between the texts of two entries.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompareParams {
    pub a: i64,
    pub b: i64,
    /// Put the one used less recently on the left, whatever the order.
    #[serde(default)]
    pub oldest_first: bool,
    /// Lines that differ only in spaces are the same.
    #[serde(default)]
    pub ignore_spaces: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompareResult {
    pub left: EntrySummary,
    pub right: EntrySummary,
    /// Exactly the same text, also in spaces and line ends.
    pub identical: bool,
    pub rows: Vec<CompareRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    Same,
    Changed,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareRow {
    pub kind: RowKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<CompareLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<CompareLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareLine {
    /// Counted from 1.
    pub line: u32,
    pub parts: Vec<TextPart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPart {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

/// A question a template asks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateAsk {
    pub name: String,
    pub default: String,
}

/// A piece of a template's text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplatePart {
    pub text: String,
    /// It comes from a field.
    #[serde(default)]
    pub filled: bool,
    /// The answer to this question goes here; `text` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
}

/// Result of `template.fields`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFields {
    pub parts: Vec<TemplatePart>,
    pub asks: Vec<TemplateAsk>,
    /// Why it cannot be filled now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// `template.fill`: make a new entry of a template.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillParams {
    pub id: i64,
    /// The answers by name; the template's defaults if absent.
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, String>,
    /// Where to copy the result; only stored if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// `sequence.start`: paste entries one after another.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceParams {
    pub ids: Vec<i64>,
    /// Sort by last use instead of keeping the given order.
    #[serde(default)]
    pub oldest_first: bool,
}

/// Result of the `sequence.*` methods. Both are 0 if none is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SequenceStatus {
    /// Not pasted yet, with the one on the clipboard.
    pub left: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinResult {
    pub entry: EntrySummary,
    pub joined: u64,
    /// Entries without text, such as images.
    pub skipped: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadParams {
    pub id: i64,
    pub mime: String,
}

/// Raw data of one representation: a file path for large blobs, else base64.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadResult {
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClearParams {
    #[serde(default = "yes")]
    pub keep_pinned: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountResult {
    pub count: u64,
    /// `undo` can bring the deleted entries back for a while.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
}

/// Result of `undo`: the entries that are back, some maybe with a new id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoResult {
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stats {
    pub entries: u64,
    pub pinned: u64,
    pub total_bytes: u64,
    pub db_bytes: u64,
    pub blob_bytes: u64,
    /// `ext-data-control-v1`, `wlr-data-control-v1 (v2)`, or `none`.
    pub protocol: String,
    pub paused: bool,
    /// When recording resumes by itself (Unix ms), for a timed pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<i64>,
    /// The next copy is not saved (`skip_next`).
    #[serde(default)]
    pub skip_next: bool,
    pub version: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrState {
    #[default]
    Ready,
    /// The program that reads images is not installed.
    NoProgram,
    /// It is, but not all languages in the settings.
    MissingLanguages,
}

/// Reading the text in images.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OcrStatus {
    pub enabled: bool,
    pub state: OcrState,
    /// Installed languages; empty if the program is not Tesseract.
    pub installed: Vec<String>,
    /// Images that were read, that could not be read, and that are left.
    pub read: u64,
    pub failed: u64,
    pub waiting: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PauseParams {
    /// Resume by itself after this many seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PausedResult {
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteParams {
    pub id: i64,
    /// Empty removes the note.
    pub text: String,
}

/// One format of a new entry. Give exactly one of `text`, `base64`, `path`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddRep {
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
    /// Absolute path of a file that yankitd reads (requests are limited in size).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddParams {
    pub reps: Vec<AddRep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pin: bool,
    /// Also put it on the clipboard.
    #[serde(default)]
    pub copy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddResult {
    pub entry: EntrySummary,
    /// False if the same content was in the history: that entry moved to the
    /// top, and formats it did not have were not added.
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditParams {
    pub id: i64,
    pub text: String,
}

/// An action that applies to an entry (built-in, or from `[[actions]]` in config.toml).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionsResult {
    pub actions: Vec<ActionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunActionParams {
    pub id: i64,
    pub action: String,
}

/// A Lua script in the scripts directory (`scripts`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptInfo {
    /// File name.
    pub name: String,
    /// Why the script, or its capture hooks, are off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub capture_hooks: u32,
    /// Names of its actions.
    pub actions: Vec<String>,
    #[serde(default)]
    pub timers: u32,
    /// What config.toml allows it: `exec`, `net`.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScriptsResult {
    /// Where scripts are loaded from; `None` if scripts are off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    pub scripts: Vec<ScriptInfo>,
}

/// `config.get` / `config.set` / `config.reload` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigResult {
    /// The config file the daemon reads and writes, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The effective settings: `{history: {...}, privacy: {...}, actions: [...]}`.
    /// Sizes are bytes, `max_age` is seconds (0 = keep forever).
    pub config: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigSetParams {
    /// `{section: {key: value}}`; `null` removes the key (back to its default).
    #[serde(default)]
    pub values: serde_json::Value,
    /// Replace every `[[actions]]` entry with these, if given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunActionResult {
    /// The entry the action produced and copied, if it produces one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<EntrySummary>,
    /// It copied the entry as such a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFormat>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportParams {
    /// Klipper's data directory [default: ~/.local/share/klipper].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportParams {
    /// Absolute path of the new file, or of a pipe.
    pub path: String,
    /// Only entries with this tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Only pinned entries.
    #[serde(default)]
    pub pinned: bool,
    /// Replace a file that exists.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    pub entries: u64,
    /// The history is encrypted here, and the file is not.
    pub encrypted: bool,
    /// Locked entries, which are left out.
    #[serde(default)]
    pub locked: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportFileParams {
    /// Absolute path of a file made by `export`.
    pub path: String,
    /// Only count what would happen.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportResult {
    pub imported: u64,
    /// Already in yankit's history (timestamps and stars were merged).
    pub merged: u64,
    /// Empty, unreadable or filtered out (secrets, size limits, whitespace).
    pub skipped: u64,
    /// Left out because of the history limits (`max_age`, `max_entries`,
    /// `max_total_size`); not counted in `imported`. Entries that were there
    /// before are never removed for imported ones.
    #[serde(default)]
    pub expired: u64,
}

/// `"90m"`, `"12h"`, `"30d"`, `"2w"`, `"45s"` or plain seconds → milliseconds.
pub fn parse_duration_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: i64 = num.parse().ok()?;
    let secs = match unit {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 7 * 86_400,
        _ => return None,
    };
    n.checked_mul(secs * 1000)
}

/// Events pushed to subscribers. Serialized with the method name in `event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonEvent {
    EntryAdded { entry: EntrySummary },
    EntryUpdated { entry: EntrySummary },
    EntriesRemoved { ids: Vec<i64> },
    /// A pin was moved: all pins, in their new order.
    PinsReordered { ids: Vec<i64> },
    PausedChanged {
        paused: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
    /// `skip_next` was switched on, or it is over.
    SkipNextChanged { active: bool },
    /// The password for locked entries was given, or they are closed again.
    LocksChanged { open: bool },
    /// Hidden groups or their entries changed. Only sent while the password is known.
    GroupsChanged,
    /// Many entries changed at once (import): reload any list you show.
    HistoryChanged,
    /// The daemon's settings changed (`config.set`, `config.reload`, SIGHUP).
    ConfigChanged,
    /// Lua scripts were loaded, or one was turned off: see `scripts`.
    ScriptsChanged,
    /// The history was unlocked, or encryption was switched: reload any list
    /// you show, and see `encryption.status`.
    EncryptionChanged,
    /// Show the popup if hidden, hide it if shown (sent to UI subscribers).
    UiToggle,
    UiShow,
    /// Show the popup with only this entry: a template, to answer its
    /// questions, or a locked one, to enter the password.
    UiFill { id: i64 },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubscribeParams {
    /// Register as a popup UI, the target of `ui.toggle` / `ui.show`.
    #[serde(default)]
    pub ui: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiResult {
    /// How many running UIs received the request (0 = none is running).
    pub delivered: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncryptionState {
    Off,
    On,
    /// Encrypted, and the key is not available: only `encryption.*`, settings
    /// and pausing work. New copies wait in memory.
    Locked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EncryptionStatus {
    pub state: EncryptionState,
    /// Why it is locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Copies waiting in memory while it is locked.
    #[serde(default)]
    pub held: u64,
    /// Older histories and backups that are not encrypted. yankit leaves them
    /// for their owner to delete.
    #[serde(default)]
    pub readable: Vec<String>,
}

/// Result of `encryption.prepare`; parameters of `encryption.enable`, which
/// wants it back as the sign that its owner saved it.
#[derive(Clone, Serialize, Deserialize)]
pub struct RecoveryKey {
    pub recovery_key: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UnlockParams {
    /// Without it, the key comes from the password store, which may ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_key: Option<String>,
}

/// The key that opens the popup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShortcutResult {
    /// False if yankit cannot set shortcuts on this desktop.
    pub supported: bool,
    /// As text, see [`keys`]. More than one only if set outside yankit.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortcutSetParams {
    /// Such as `Meta+V`; empty removes the shortcut.
    pub key: String,
    /// Take the key from whatever uses it.
    #[serde(default)]
    pub replace: bool,
    /// The key pastes this entry; absent: it opens the popup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShortcutGetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

/// `shortcut.press`: the key of an entry was pressed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PressParams {
    pub slot: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PressResult {
    pub id: i64,
    /// It is a template that asks something: open the popup with this entry,
    /// as none is running that could be told to.
    pub form: bool,
}

/// Result of `paste`. The entry is on the clipboard either way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PasteResult {
    pub pasted: bool,
    /// Why it was only copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PasteStatus {
    /// Turned on in the settings.
    pub enabled: bool,
    /// Why the desktop does not allow it, if so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
}

/// Method names.
pub mod method {
    pub const OCR_STATUS: &str = "ocr.status";
    /// Write the history to a file.
    pub const EXPORT: &str = "export";
    /// Add the entries of such a file.
    pub const IMPORT: &str = "import";
    pub const PASTE: &str = "paste";
    pub const PASTE_STATUS: &str = "paste.status";
    pub const ENCRYPTION_STATUS: &str = "encryption.status";
    pub const ENCRYPTION_PREPARE: &str = "encryption.prepare";
    pub const ENCRYPTION_ENABLE: &str = "encryption.enable";
    pub const ENCRYPTION_DISABLE: &str = "encryption.disable";
    pub const ENCRYPTION_UNLOCK: &str = "encryption.unlock";
    pub const SHORTCUT_GET: &str = "shortcut.get";
    pub const SHORTCUT_SET: &str = "shortcut.set";
    pub const SHORTCUT_LIST: &str = "shortcut.list";
    pub const SHORTCUT_PRESS: &str = "shortcut.press";
    pub const LIST: &str = "list";
    pub const GET: &str = "get";
    pub const READ: &str = "read";
    pub const ACTIVATE: &str = "activate";
    pub const PIN: &str = "pin";
    pub const UNPIN: &str = "unpin";
    pub const PIN_MOVE: &str = "pin.move";
    pub const JOIN: &str = "join";
    /// Bring back what the last `delete` or `clear` deleted.
    pub const UNDO: &str = "undo";
    pub const FILE: &str = "file";
    pub const COMPARE: &str = "compare";
    pub const LOCK: &str = "lock";
    pub const UNLOCK: &str = "unlock";
    pub const LOCKS_STATUS: &str = "locks.status";
    pub const LOCKS_SETUP: &str = "locks.setup";
    pub const LOCKS_OPEN: &str = "locks.open";
    pub const LOCKS_CLOSE: &str = "locks.close";
    pub const LOCKS_PASSWORD: &str = "locks.password";
    pub const LOCKS_READ: &str = "locks.read";
    pub const SKIP_NEXT: &str = "skip_next";
    pub const TEMPLATE_FIELDS: &str = "template.fields";
    pub const TEMPLATE_FILL: &str = "template.fill";
    pub const SEQUENCE_START: &str = "sequence.start";
    pub const SEQUENCE_STATUS: &str = "sequence.status";
    /// Skip to the next entry.
    pub const SEQUENCE_NEXT: &str = "sequence.next";
    pub const SEQUENCE_STOP: &str = "sequence.stop";
    pub const TAG: &str = "tag";
    pub const UNTAG: &str = "untag";
    pub const TAGS: &str = "tags";
    pub const GROUPS: &str = "groups";
    pub const GROUPS_ADD: &str = "groups.add";
    pub const GROUPS_RENAME: &str = "groups.rename";
    pub const GROUPS_REMOVE: &str = "groups.remove";
    pub const GROUPS_MOVE: &str = "groups.move";
    pub const DELETE: &str = "delete";
    pub const CLEAR: &str = "clear";
    pub const STATS: &str = "stats";
    pub const PAUSE: &str = "pause";
    pub const RESUME: &str = "resume";
    pub const SUBSCRIBE: &str = "subscribe";
    pub const EDIT: &str = "edit";
    pub const ADD: &str = "add";
    pub const NOTE: &str = "note";
    pub const ACTIONS: &str = "actions";
    pub const RUN_ACTION: &str = "run_action";
    pub const IMPORT_KLIPPER: &str = "import.klipper";
    pub const CONFIG_GET: &str = "config.get";
    pub const CONFIG_SET: &str = "config.set";
    pub const CONFIG_RELOAD: &str = "config.reload";
    pub const SCRIPTS: &str = "scripts";
    pub const UI_TOGGLE: &str = "ui.toggle";
    pub const UI_SHOW: &str = "ui.show";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_params_defaults() {
        let p: ListParams = serde_json::from_str("{}").unwrap();
        assert_eq!(p.limit, 100);
        assert_eq!(p.offset, 0);
        assert!(p.kinds.is_empty());
    }

    #[test]
    fn notification_shape() {
        let n = Notification::new(&DaemonEvent::EntriesRemoved { ids: vec![1, 2] });
        assert_eq!(n.method, "entries_removed");
        assert_eq!(n.params, serde_json::json!({"ids": [1, 2]}));
    }

    #[test]
    fn server_message_distinguishes() {
        let r: ServerMessage =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":1,"result":{"count":3}}"#).unwrap();
        assert!(matches!(r, ServerMessage::Response(_)));
        let n: ServerMessage =
            serde_json::from_str(r#"{"jsonrpc":"2.0","method":"paused_changed","params":{"paused":true}}"#)
                .unwrap();
        assert!(matches!(n, ServerMessage::Notification(_)));
    }
}

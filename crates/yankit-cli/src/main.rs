//! yankit: command-line client for yankitd.

use std::io::{IsTerminal, Read, Write};
use std::process::{Command, ExitCode, Stdio};

use base64::Engine;
use clap::{Parser, Subcommand};
use yankit_proto::{
    GroupInfo, GroupMoveParams, GroupNameParams, GroupRemoveParams, GroupsResult,
    LockParams, LockedContent, LocksOpenParams, LocksPasswordParams, LocksSetupParams, LocksSetupResult, LocksStatus, CompareLine, CompareParams, CompareResult, CompareRow, FileFormat, RowKind, SkipNextParams,
    JoinParams, JoinResult, MovePinParams, PasteParams, PinOrder, SequenceParams, SequenceStatus, EncryptionState, EncryptionStatus, RecoveryKey, UnlockParams,
    AddParams, AddRep, AddResult, NoteParams, ExportParams, ExportResult, ImportFileParams, FillParams, OcrState, OcrStatus, TemplateFields, UndoResult, PasteResult, RpcError, ShortcutResult, ShortcutSetParams, ShortcutGetParams, PressParams, PressResult,
    ActionsResult, ActivateParams, Client, ClientError, ConfigResult, CountResult, EditParams, Entry, EntrySummary, IdParams,
    IdsParams, ImportParams, ImportResult, Kind, ListParams, ListResult, Origin, PauseParams, PausedResult, ReadParams, ReadResult,
    RunActionParams, RunActionResult, ScriptsResult, Stats, TagParams, TagsResult, Target, UiResult, method,
};
use serde_json::json;

// The standard ones panic if the reader is gone, as in `yankit list | head -1`.
macro_rules! print {
    ($($arg:tt)*) => { write!(std::io::stdout(), $($arg)*)? };
}
macro_rules! println {
    ($($arg:tt)*) => { writeln!(std::io::stdout(), $($arg)*)? };
}

#[derive(Parser)]
#[command(name = "yankit", version, about = "Clipboard history for Wayland (client for yankitd)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List history, most recent first (ID, kind, age, preview; tab-separated).
    List {
        /// Substring search; whitespace-separated terms must all match.
        #[arg(short, long)]
        query: Option<String>,
        /// The query is a regular expression. Case is ignored; (?-i) turns that off.
        #[arg(short, long, requires = "query")]
        regex: bool,
        /// If little is found, also list entries that match but for a typo.
        #[arg(long, requires = "query", conflicts_with = "regex")]
        similar: bool,
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
        /// Only these kinds: text, url, code, color, image, files, other.
        #[arg(short, long, value_parser = parse_kind)]
        kind: Vec<Kind>,
        /// Only pinned entries.
        #[arg(short, long)]
        pinned: bool,
        /// Pinned entries first, in the order the popup shows them.
        #[arg(long)]
        pins_first: bool,
        /// Only entries with this tag.
        #[arg(short, long)]
        tag: Option<String>,
        /// Only this hidden group (needs the password).
        #[arg(short, long, value_name = "NAME")]
        group: Option<String>,
        #[command(flatten)]
        origin: OriginArgs,
        /// Copied or used then: today, yesterday, week, month, mon, 3h, 3d, 2026-12,
        /// 2026-12-24, or a range such as mon..wed. `@today` in the query does the same.
        #[arg(short, long)]
        when: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print an entry: its text, or with --mime the raw bytes of that type.
    Get {
        id: i64,
        #[arg(short, long)]
        mime: Option<String>,
        /// Print the entry's metadata as JSON.
        #[arg(long, conflicts_with = "mime")]
        json: bool,
        /// Print the text that was read in an image.
        #[arg(long, conflicts_with_all = ["mime", "json"])]
        image_text: bool,
        /// Print what the QR codes in an image say, one per line.
        #[arg(long, conflicts_with_all = ["mime", "json", "image_text"])]
        qr: bool,
    },
    /// Put an entry back on the clipboard; several are joined into a new one.
    Copy {
        /// Joined in this order.
        #[arg(required = true)]
        ids: Vec<i64>,
        /// Only the text, without formatting.
        #[arg(long)]
        plain: bool,
        /// As a file that other programs can paste: txt, html, md or png.
        #[arg(long = "as", value_name = "FORMAT", value_parser = parse_format, conflicts_with = "plain")]
        file: Option<FileFormat>,
        /// Put this between joined entries instead of a line break.
        #[arg(long)]
        separator: Option<String>,
        #[command(flatten)]
        target: TargetArgs,
    },
    /// Copy an entry and paste it into the focused window (`paste.enabled` must be on).
    Paste {
        id: i64,
        /// Only the text, without formatting.
        #[arg(long)]
        plain: bool,
        /// As a file: txt, html, md or png.
        #[arg(long = "as", value_name = "FORMAT", value_parser = parse_format, conflicts_with = "plain")]
        file: Option<FileFormat>,
    },
    /// Do not save what is copied next (within a minute).
    Once {
        /// Also empty the clipboard this long after that copy, such as 30s or 5m.
        #[arg(long, value_name = "TIME", value_parser = parse_pause)]
        clear: Option<u64>,
        /// Save the next copy after all.
        #[arg(long, conflicts_with = "clear")]
        cancel: bool,
    },
    /// Save an entry as a file: an image as it is, other entries as text.
    Save {
        id: i64,
        /// The extension says what it becomes: .txt, .html, .md or .png.
        path: std::path::PathBuf,
        /// Replace the file if there is one.
        #[arg(long)]
        force: bool,
    },
    /// Fill in a template (an entry with the tag `template`) and copy the result.
    ///
    /// Fields: {{date}}, {{time}}, {{date:%d.%m.%Y}}, {{clipboard}}, {{ask:Name}} and
    /// {{ask:Name=default}}. In a terminal, answers that are missing are asked for.
    Fill {
        id: i64,
        /// The answer to {{ask:NAME}}.
        #[arg(short, long = "set", value_name = "NAME=VALUE")]
        set: Vec<String>,
        /// Also paste it into the focused window (`paste.enabled` must be on).
        #[arg(long, conflicts_with_all = ["primary", "both"])]
        paste: bool,
        #[command(flatten)]
        target: TargetArgs,
    },
    /// Choose an entry interactively and copy it ($YANKIT_PICKER, default fzf).
    Pick {
        #[arg(short, long)]
        query: Option<String>,
        /// How many recent entries to offer.
        #[arg(short = 'n', long, default_value_t = 5000)]
        limit: u32,
        #[command(flatten)]
        origin: OriginArgs,
        #[command(flatten)]
        target: TargetArgs,
    },
    /// Pin entries: they stay at hand and survive `clear` and history limits.
    Pin {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Paste entries one after another: each paste puts the next one on the clipboard.
    ///
    /// Without arguments, tells how many are left. Copying anything else ends it.
    Sequence {
        /// In the order to paste them.
        ids: Vec<i64>,
        /// The last N entries, in the order they were copied.
        #[arg(long, value_name = "N", conflicts_with = "ids", value_parser = clap::value_parser!(u32).range(1..=1000))]
        last: Option<u32>,
        /// Skip to the next entry.
        #[arg(long, conflicts_with_all = ["ids", "last"])]
        next: bool,
        #[arg(long, conflicts_with_all = ["ids", "last", "next"])]
        stop: bool,
    },
    /// Move a pinned entry among the pins.
    MovePin {
        id: i64,
        #[arg(value_enum)]
        to: PinPlace,
    },
    /// Unpin entries.
    Unpin {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Write a note about an entry: in $VISUAL/$EDITOR, or give TEXT.
    ///
    /// Search finds words in notes, and entries with a note survive `clear` and history limits.
    Note {
        id: i64,
        /// The note; `-` reads it from stdin. An empty note is removed.
        text: Option<String>,
        /// Remove the note.
        #[arg(long, conflicts_with = "text")]
        clear: bool,
    },
    /// Tag entries: tagged entries survive `clear` and history limits.
    Tag {
        tag: String,
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Remove a tag from entries.
    Untag {
        tag: String,
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// List all tags and how many entries have them.
    Tags,
    /// Delete entries.
    Delete {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Bring back what was deleted last (`delete`, `clear`, or in a window), within a minute.
    Undo,
    /// Delete history (entries you pinned, tagged or noted are kept unless --all).
    Clear {
        #[arg(long)]
        all: bool,
    },
    /// Add an entry: TEXT, a file, what is piped in, or else what you write in $VISUAL/$EDITOR.
    ///
    /// Prints the entry's ID. TEXT ends up in your shell history and is visible to other
    /// programs while this runs, so use a pipe or the editor for secrets.
    Add {
        /// The text; `-` reads it from stdin.
        text: Option<String>,
        /// Add a text or image file.
        #[arg(short, long, conflicts_with = "text")]
        file: Option<std::path::PathBuf>,
        /// The MIME type, such as text/html (default: plain text or the image's type).
        #[arg(long = "type", value_name = "MIME")]
        mime: Option<String>,
        /// Tag it (can be repeated).
        #[arg(short, long)]
        tag: Vec<String>,
        /// Pin it.
        #[arg(short, long)]
        pin: bool,
        /// Also put it on the clipboard.
        #[arg(short, long)]
        copy: bool,
    },
    /// Change an entry's text in $VISUAL/$EDITOR, or set it with --text.
    Edit {
        id: i64,
        /// The new text; `-` reads it from stdin.
        #[arg(short, long)]
        text: Option<String>,
    },
    /// List the actions that apply to an entry (ID and name).
    Actions {
        id: i64,
    },
    /// Encrypt an entry with your password for locked entries. Scripts, search
    /// and exports then only see its name.
    Lock {
        id: i64,
        /// Shown instead of the content.
        #[arg(short, long, default_value = "")]
        name: String,
    },
    /// Make a locked entry a normal one again.
    Unlock {
        id: i64,
    },
    /// Move entries into a hidden group. It and they then appear nowhere without
    /// your password for locked entries.
    Hide {
        #[arg(required = true)]
        ids: Vec<i64>,
        /// Made if there is none with this name.
        #[arg(short, long, value_name = "NAME")]
        group: String,
    },
    /// Move entries of a hidden group back into the history.
    Unhide {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// The hidden groups (needs the password). `yankit list --group NAME` shows one.
    Groups {
        #[command(subcommand)]
        cmd: Option<GroupsCmd>,
    },
    /// The password for locked entries and hidden groups.
    Locks {
        #[command(subcommand)]
        cmd: Option<LocksCmd>,
    },
    /// Compare the texts of two entries, as `diff -u` does (status 1 if they differ).
    Diff {
        old: i64,
        new: i64,
        /// Lines that differ only in spaces are the same.
        #[arg(short = 'w', long)]
        ignore_spaces: bool,
    },
    /// Run an action (by ID or name) on an entry.
    Run {
        id: i64,
        action: String,
    },
    /// List the Lua scripts, their actions and errors (`yankit config reload` reloads them).
    Scripts,
    /// Import Klipper's history (default: ~/.local/share/klipper). Klipper's files are not changed.
    ImportKlipper {
        /// A Klipper data directory, history3.sqlite or history2.lst.
        path: Option<std::path::PathBuf>,
    },
    /// Write the history to a file, with pins, tags and notes. `-` writes to a pipe.
    ///
    /// The file is NOT encrypted, even if the history is. To encrypt it:
    /// `yankit export - | age -p > history.age`
    Export {
        file: std::path::PathBuf,
        /// Only entries with this tag.
        #[arg(short, long)]
        tag: Option<String>,
        /// Only pinned entries.
        #[arg(short, long)]
        pinned: bool,
        /// Replace FILE if it exists.
        #[arg(short, long)]
        force: bool,
    },
    /// Add the entries of a file made by `yankit export`. `-` reads from a pipe.
    ///
    /// Nothing you have is removed or replaced: entries that exist are merged,
    /// and what does not fit in the history's limits is left out.
    Import {
        file: std::path::PathBuf,
        /// Only say what would happen.
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// Show the popup, or hide it if it is open (starts yankit-ui if needed).
    Toggle,
    /// Show the popup (starts yankit-ui if needed).
    Show,
    /// Open the history manager window (bulk delete/pin, stats, Klipper import).
    Manager,
    /// Open the settings window (`yankit config` changes settings from the shell).
    Settings,
    /// Show or set the key that opens the popup (KDE), such as Meta+V. With --entry: a
    /// key that pastes this entry, or only copies it if pasting is off.
    Shortcut {
        key: Option<String>,
        /// Take the key from the program that uses it now. It gets it back
        /// when yankit stops using it.
        #[arg(long, requires = "key")]
        replace: bool,
        /// Remove the shortcut.
        #[arg(long, conflicts_with = "key")]
        clear: bool,
        #[arg(short, long, value_name = "ID")]
        entry: Option<i64>,
        /// Show all entries that have a key.
        #[arg(short, long, conflicts_with_all = ["key", "clear", "entry"])]
        list: bool,
        #[arg(long, hide = true, conflicts_with_all = ["key", "clear", "entry", "list"])]
        press: Option<String>,
    },
    /// Show or change yankitd's settings (config.toml; comments are kept).
    Config {
        #[command(subcommand)]
        cmd: Option<ConfigCmd>,
    },
    /// Encrypt the whole history, or show whether it is encrypted.
    Encryption {
        #[command(subcommand)]
        cmd: Option<EncryptionCmd>,
    },
    /// Stop recording the clipboard, also after a restart, until `yankit resume`.
    Pause {
        /// Resume by itself after this time, such as 10m or 2h.
        #[arg(long = "for", value_name = "TIME", value_parser = parse_pause)]
        for_secs: Option<u64>,
    },
    /// Resume recording.
    Resume,
    /// Daemon and history statistics.
    Stats {
        #[arg(long)]
        json: bool,
    },
    /// Print history changes as they happen (JSON lines).
    Watch,
}

#[derive(clap::Args)]
struct OriginArgs {
    /// Only entries that were copied (hide mouse selections).
    #[arg(short, long, conflicts_with = "selections")]
    clipboard_only: bool,
    /// Only mouse selections.
    #[arg(short, long)]
    selections: bool,
}

impl OriginArgs {
    fn origin(&self) -> Option<Origin> {
        match (self.clipboard_only, self.selections) {
            (true, _) => Some(Origin::Clipboard),
            (_, true) => Some(Origin::Primary),
            _ => None,
        }
    }
}

#[derive(clap::Args)]
struct TargetArgs {
    /// Set the primary selection instead of the clipboard.
    #[arg(long, conflicts_with = "both")]
    primary: bool,
    /// Set both the clipboard and the primary selection.
    #[arg(long)]
    both: bool,
}

impl TargetArgs {
    fn target(&self) -> Target {
        match (self.primary, self.both) {
            (_, true) => Target::Both,
            (true, _) => Target::Primary,
            _ => Target::Clipboard,
        }
    }
}

fn parse_kind(s: &str) -> std::result::Result<Kind, String> {
    Kind::parse(s).ok_or_else(|| format!("unknown kind {s:?}"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.cmd) {
        Ok(code) => code,
        // Nobody reads on: end quietly, with the status of a program that SIGPIPE ends.
        Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) => ExitCode::from(141),
        Err(e) => {
            eprintln!("yankit: {e}");
            ExitCode::FAILURE
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, clap::ValueEnum)]
enum PinPlace {
    Up,
    Down,
    Top,
    Bottom,
}

#[derive(Subcommand)]
enum EncryptionCmd {
    /// Show whether the history is encrypted (default).
    Status,
    /// Encrypt the history. Shows a recovery key to save first.
    Enable,
    /// Store the history unencrypted again.
    Disable,
    /// Open a locked history with the key from the password store.
    Unlock {
        /// Ask for the recovery key instead.
        #[arg(long)]
        recovery: bool,
    },
}

#[derive(Subcommand)]
enum GroupsCmd {
    /// List them and how many entries they have (the default).
    List,
    Add { name: String },
    Rename { name: String, new: String },
    /// Remove a group. Its entries go back to the history.
    Remove {
        name: String,
        /// Delete its entries instead (`yankit undo` brings them back within a minute).
        #[arg(long)]
        delete: bool,
    },
}

#[derive(Subcommand)]
enum LocksCmd {
    /// Show how many entries are locked, and whether they can be used (default).
    Status,
    /// Choose the password, or change it.
    Password {
        /// Use the recovery key instead of the present password.
        #[arg(long)]
        recovery: bool,
    },
    /// Give the password, so that locked entries can be used for a while.
    Open {
        /// Use the recovery key instead.
        #[arg(long)]
        recovery: bool,
    },
    /// Ask for the password again from now on.
    Close,
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Print the effective settings as JSON (the default).
    Show,
    /// Print the config file's path.
    Path,
    /// Set SECTION.KEY to VALUE, e.g. `history.max_age 30d` or `history.sync to_selection`.
    Set { key: String, value: String },
    /// Remove SECTION.KEY from the file, so it takes its default.
    Reset { key: String },
    /// Re-read config.toml after editing it by hand.
    Reload,
}

fn config_patch(key: &str, value: serde_json::Value) -> Result<serde_json::Value> {
    let (section, name) = key.split_once('.').ok_or("use SECTION.KEY, e.g. history.max_entries")?;
    Ok(json!({ "values": { section: { name: value } } }))
}

/// A private file that is deleted again.
struct Spool(std::path::PathBuf, std::fs::File);

impl Spool {
    fn new() -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
        let path = dir.join(format!("yankit-import-{}", std::process::id()));
        let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        Ok(Self(path, file))
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn utf8(path: &std::path::Path) -> Result<String> {
    Ok(path.to_str().ok_or("the file name is not UTF-8")?.to_owned())
}

fn export(c: &mut Client, file: &std::path::Path, mut p: ExportParams) -> Result<()> {
    use std::io::IsTerminal;
    use std::os::fd::AsRawFd;
    let r: ExportResult = if file.as_os_str() == "-" {
        if std::io::stdout().is_terminal() {
            return Err("an export is not text; use a pipe or give a file name".into());
        }
        // yankitd writes into a pipe of ours: it opens it through /proc.
        let (mut from, to) = std::io::pipe()?;
        p.path = format!("/proc/{}/fd/{}", std::process::id(), to.as_raw_fd());
        let copy = std::thread::spawn(move || std::io::copy(&mut from, &mut std::io::stdout().lock()));
        let r = c.call(method::EXPORT, p);
        drop(to);
        copy.join().map_err(|_| "writing failed")??;
        r?
    } else {
        p.path = utf8(&std::path::absolute(file)?)?;
        c.call(method::EXPORT, p).map_err(|e| match e {
            ClientError::Rpc(e) if e.code == RpcError::FILE_EXISTS => format!("{}; add --force to replace it", e.message).into(),
            e => Box::<dyn std::error::Error>::from(e),
        })?
    };
    eprintln!("exported {} entries", r.entries);
    if r.locked > 0 {
        eprintln!("{} locked entries were left out", r.locked);
    }
    if r.encrypted {
        eprintln!("Your history is encrypted, but this export is not: anyone who has it can read it.");
    } else if file.as_os_str() != "-" {
        eprintln!("The file is not encrypted: anyone who has it can read it.");
    }
    Ok(())
}

fn print_import(r: &ImportResult, dry_run: bool) {
    let would = if dry_run { "would have " } else { "" };
    eprintln!("{would}imported {}, merged {} already in yankit, skipped {}", r.imported, r.merged, r.skipped);
    if r.expired > 0 {
        eprintln!("{} more do not fit in the history limits (max_age, max_entries, max_total_size)", r.expired);
    }
}

/// Edit `text` in $VISUAL/$EDITOR (default vi) through a private temp file.
fn edit_in_editor(text: &str) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
    let path = dir.join(format!("yankit-edit-{}.txt", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?.write_all(text.as_bytes())?;
    let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).unwrap_or_else(|_| "vi".into());
    // Through sh, so EDITOR="code --wait" works.
    let status = Command::new("sh").arg("-c").arg(format!("{editor} \"$1\"")).arg("sh").arg(&path).status();
    let result = std::fs::read_to_string(&path);
    let _ = std::fs::remove_file(&path);
    if !status?.success() {
        return Err("the editor failed; nothing changed".into());
    }
    Ok(result?)
}

/// The type of an image by its first bytes.
fn image_type(data: &[u8]) -> Option<&'static str> {
    match data {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'B', b'M', ..] if std::str::from_utf8(data).is_err() => Some("image/bmp"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// What `yankit add` should store. `None`: nothing was given.
fn new_rep(text: Option<String>, file: Option<std::path::PathBuf>, mime: Option<String>) -> Result<Option<AddRep>> {
    const PLAIN: &str = "text/plain";
    if let Some(file) = file {
        let path = std::path::absolute(&file)?;
        if !std::fs::metadata(&path).map_err(|e| format!("{}: {e}", file.display()))?.is_file() {
            return Err(format!("{}: not a regular file", file.display()).into());
        }
        let mime = match mime {
            Some(m) => m,
            None => {
                let mut start = Vec::new();
                std::fs::File::open(&path)?.take(64).read_to_end(&mut start)?;
                image_type(&start).unwrap_or(PLAIN).to_owned() // yankitd refuses what is not text
            }
        };
        let path = path.to_str().ok_or("the file name is not UTF-8")?.to_owned();
        return Ok(Some(AddRep { mime, path: Some(path), ..Default::default() }));
    }
    let data = match text {
        Some(t) if t != "-" => return Ok(Some(AddRep { mime: mime.unwrap_or(PLAIN.into()), text: Some(t), ..Default::default() })),
        None if std::io::stdin().is_terminal() => edit_in_editor("")?.into_bytes(),
        _ => {
            let mut data = Vec::new();
            std::io::stdin().lock().read_to_end(&mut data)?;
            data
        }
    };
    if data.is_empty() {
        return Ok(None);
    }
    let mime = mime.unwrap_or_else(|| image_type(&data).unwrap_or(PLAIN).into());
    let rep = match String::from_utf8(data) {
        Ok(mut t) => {
            // Commands and editors end their output with a newline.
            if mime.starts_with("text/") && t.ends_with('\n') {
                t.pop();
                if t.ends_with('\r') {
                    t.pop();
                }
            }
            AddRep { mime, text: Some(t), ..Default::default() }
        }
        Err(_) if mime == PLAIN => return Err("this is neither text nor a known image; give its --type".into()),
        Err(e) => {
            let base64 = Some(base64::engine::general_purpose::STANDARD.encode(e.as_bytes()));
            AddRep { mime, base64, ..Default::default() }
        }
    };
    Ok(Some(rep))
}

fn run(cmd: Cmd) -> Result<ExitCode> {
    // These windows show their own "yankitd is not running" state, so they need no connection here.
    let window = match cmd {
        Cmd::Manager => Some("--manager"),
        Cmd::Settings => Some("--settings"),
        _ => None,
    };
    if let Some(mode) = window {
        launch_ui(mode)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut c = Client::connect()?;
    match cmd {
        Cmd::List { query, regex, similar, limit, offset, kind, pinned, pins_first, tag, group, origin, when, json } => {
            let group = group.map(|name| group_id(&mut c, &name)).transpose()?;
            let params = ListParams {
                offset,
                limit,
                query,
                regex,
                similar,
                kinds: kind,
                pinned: pinned.then_some(true),
                pins_first,
                origin: origin.origin(),
                tag: tag.map(|t| yankit_proto::normalize_tag(&t).ok_or("not a valid tag")).transpose()?,
                when,
                group,
                ..Default::default()
            };
            let res: ListResult = c.call(method::LIST, &params)?;
            if res.incomplete {
                eprintln!("the search took too long; older entries were not searched");
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                let now = now_ms();
                let mut out = std::io::stdout().lock();
                for e in &res.items {
                    writeln!(out, "{}\t{}\t{}\t{}{}", e.id, if e.locked { "locked" } else { e.kind.as_str() }, age(now, e.last_used_at), star(e), e.snippet.as_ref().map_or(&e.preview, |s| &s.text))?;
                }
                if std::io::stdout().is_terminal() && res.total > res.items.len() as u64 + offset as u64 {
                    eprintln!("({} of {} shown; use -n/--offset for more)", res.items.len(), res.total);
                }
            }
        }
        Cmd::Get { id, qr: true, .. } => {
            let e: Entry = c.call(method::GET, IdParams { id })?;
            if e.codes.is_empty() {
                return Err("no QR code was found in this entry".into());
            }
            for code in e.codes {
                println!("{code}");
            }
        }
        Cmd::Get { id, image_text: true, .. } => {
            let e: Entry = c.call(method::GET, IdParams { id })?;
            println!("{}", e.image_text.ok_or("no text was read in this entry")?);
        }
        Cmd::Get { id, mime, json, .. } => {
            if let Some(mime) = mime {
                let r: ReadResult = c.call(method::READ, ReadParams { id, mime })?;
                let data = match (r.path, r.base64) {
                    (Some(path), _) => std::fs::read(path)?,
                    (None, Some(b)) => base64::engine::general_purpose::STANDARD.decode(b)?,
                    (None, None) => Vec::new(),
                };
                std::io::stdout().lock().write_all(&data)?;
            } else {
                let mut e: Entry = c.call(method::GET, IdParams { id })?;
                if e.summary.locked && !json {
                    let r: LockedContent = opened(&mut c, method::LOCKS_READ, IdParams { id })?;
                    e.text = Some(r.text.ok_or_else(|| format!("this entry has no text ({})", r.mimes.join(", ")))?);
                }
                if json {
                    println!("{}", serde_json::to_string_pretty(&e)?);
                } else if let Some(text) = &e.text {
                    print!("{text}");
                    if std::io::stdout().is_terminal() && !text.ends_with('\n') {
                        println!();
                    }
                } else {
                    // No text (image, files): describe it instead.
                    println!("{}", e.summary.preview);
                    if let Some(url) = &e.summary.source_url {
                        println!("from {url}");
                    }
                    println!("types: {}", e.mimes.join(", "));
                }
            }
        }
        Cmd::Copy { ids, plain, file, separator, target } => {
            let id = if let [id] = ids[..] {
                id
            } else {
                let r: JoinResult = c.call(method::JOIN, JoinParams { ids, separator, oldest_first: false, copy: false })?;
                if r.skipped > 0 {
                    eprintln!("skipped {} without text", r.skipped);
                }
                r.entry.id
            };
            let _: EntrySummary = opened(&mut c, method::ACTIVATE, ActivateParams { id, target: target.target(), plain, file })?;
        }
        Cmd::Once { clear, cancel } => {
            let _: serde_json::Value = c.call(method::SKIP_NEXT, SkipNextParams { clear_after_secs: clear, cancel })?;
            eprintln!("{}", if cancel { "the next copy is saved" } else { "the next copy within a minute is not saved" });
        }
        Cmd::Save { id, path, force } => {
            yankit_proto::save_as(&mut c, id, &path, force)?;
        }
        Cmd::Paste { id, plain, file } => {
            let r: PasteResult = opened(&mut c, method::PASTE, PasteParams { id, plain, file })?;
            if let Some(why) = r.reason {
                return Err(format!("copied, but not pasted: {why}").into());
            }
        }
        Cmd::Fill { id, set, paste, target } => {
            let mut values = std::collections::BTreeMap::new();
            for s in set {
                let (name, value) = s.split_once('=').ok_or_else(|| format!("{s:?} is not NAME=VALUE"))?;
                values.insert(name.trim().to_owned(), value.to_owned());
            }
            if std::io::stdin().is_terminal() {
                let f: TemplateFields = c.call(method::TEMPLATE_FIELDS, IdParams { id })?;
                if let Some(problem) = f.problem {
                    return Err(problem.into());
                }
                for a in f.asks.into_iter().filter(|a| !values.contains_key(&a.name)).collect::<Vec<_>>() {
                    eprint!("{}{}: ", a.name, if a.default.is_empty() { String::new() } else { format!(" [{}]", a.default) });
                    let mut line = String::new();
                    if std::io::stdin().read_line(&mut line)? == 0 {
                        return Err("nothing was filled in".into());
                    }
                    let answer = line.trim_end_matches(['\r', '\n']);
                    values.insert(a.name, if answer.is_empty() { a.default } else { answer.to_owned() });
                }
            }
            let target = (!paste).then(|| target.target());
            let e: EntrySummary = c.call(method::TEMPLATE_FILL, FillParams { id, values, target })?;
            if paste {
                let r: PasteResult = c.call(method::PASTE, PasteParams { id: e.id, plain: false, file: None })?;
                if let Some(why) = r.reason {
                    return Err(format!("copied, but not pasted: {why}").into());
                }
            }
            eprintln!("copied {}: {}", e.id, e.preview);
        }
        Cmd::Pick { query, limit, origin, target } => {
            return pick(&mut c, query, limit, origin.origin(), target.target());
        }
        Cmd::Sequence { mut ids, last, next, stop } => {
            if let Some(limit) = last {
                let r: ListResult = c.call(method::LIST, ListParams { limit, ..Default::default() })?;
                ids = r.items.iter().rev().map(|e| e.id).collect();
                if ids.is_empty() {
                    return Err("the history is empty".into());
                }
            }
            let s: SequenceStatus = if !ids.is_empty() {
                c.call(method::SEQUENCE_START, SequenceParams { ids, oldest_first: false })?
            } else {
                let m = if next { method::SEQUENCE_NEXT } else if stop { method::SEQUENCE_STOP } else { method::SEQUENCE_STATUS };
                c.call(m, serde_json::json!({}))?
            };
            match s.left {
                0 => println!("no sequence"),
                n => println!("{n} of {} left to paste", s.total),
            }
        }
        Cmd::MovePin { id, to } => {
            // The daemon answers with the order; the pin's own place changes nothing.
            let PinOrder { ids } = c.call(method::PIN_MOVE, MovePinParams { id, to: id })?;
            let at = ids.iter().position(|i| *i == id).ok_or("the entry is not pinned")?;
            let place = match to {
                PinPlace::Up => at.saturating_sub(1),
                PinPlace::Down => (at + 1).min(ids.len() - 1),
                PinPlace::Top => 0,
                PinPlace::Bottom => ids.len() - 1,
            };
            let _: PinOrder = c.call(method::PIN_MOVE, MovePinParams { id, to: ids[place] })?;
        }
        Cmd::Pin { ref ids } | Cmd::Unpin { ref ids } => {
            let m = if matches!(cmd, Cmd::Pin { .. }) { method::PIN } else { method::UNPIN };
            let r: CountResult = c.call(m, IdsParams { ids: ids.clone() })?;
            if (r.count as usize) < ids.len() {
                eprintln!("{} of {} entries exist", r.count, ids.len());
            }
        }
        Cmd::Tag { ref tag, ref ids } | Cmd::Untag { ref tag, ref ids } => {
            let m = if matches!(cmd, Cmd::Tag { .. }) { method::TAG } else { method::UNTAG };
            let r: CountResult = c.call(m, TagParams { ids: ids.clone(), tag: tag.clone() })?;
            if (r.count as usize) < ids.len() {
                eprintln!("{} of {} entries exist", r.count, ids.len());
            }
        }
        Cmd::Note { id, text, clear } => {
            let text = match text {
                _ if clear => String::new(),
                Some(t) if t == "-" => std::io::read_to_string(std::io::stdin())?,
                Some(t) => t,
                None => {
                    let e: Entry = c.call(method::GET, IdParams { id })?;
                    edit_in_editor(&e.summary.note.unwrap_or_default())?
                }
            };
            let _: EntrySummary = c.call(method::NOTE, NoteParams { id, text })?;
        }
        Cmd::Tags => {
            let r: TagsResult = c.call(method::TAGS, json!({}))?;
            for t in r.tags {
                println!("{}\t{}", t.name, t.count);
            }
        }
        Cmd::Delete { ids } => {
            let r: CountResult = c.call(method::DELETE, IdsParams { ids })?;
            eprintln!("deleted {}{}", r.count, if r.undo { " (`yankit undo` brings them back within a minute)" } else { "" });
        }
        Cmd::Clear { all } => {
            let r: CountResult = c.call(method::CLEAR, json!({ "keep_pinned": !all }))?;
            eprintln!("deleted {}{}", r.count, if r.undo { " (`yankit undo` brings them back within a minute)" } else { "" });
        }
        Cmd::Undo => {
            let r: UndoResult = c.call(method::UNDO, json!({}))?;
            eprintln!("brought back {}", r.ids.len());
        }
        Cmd::Add { text, file, mime, tag, pin, copy } => {
            let Some(rep) = new_rep(text, file, mime)? else {
                eprintln!("nothing to add");
                return Ok(ExitCode::FAILURE);
            };
            let r: AddResult = c.call(method::ADD, AddParams { reps: vec![rep], tags: tag, pin, copy })?;
            if !r.created {
                eprintln!("already in the history; moved to the top");
            }
            println!("{}", r.entry.id);
        }
        Cmd::Edit { id, text } => {
            let text = match text {
                Some(t) if t == "-" => std::io::read_to_string(std::io::stdin())?,
                Some(t) => t,
                None => {
                    let e: Entry = c.call(method::GET, IdParams { id })?;
                    let old = e.text.ok_or("this entry has no text to edit")?;
                    let mut new = edit_in_editor(&old)?;
                    // vi and nano end saved files with a newline; don't add one the text lacked.
                    if !old.ends_with('\n') && new.ends_with('\n') {
                        new.pop();
                        if new.ends_with('\r') && !old.ends_with('\r') {
                            new.pop();
                        }
                    }
                    if new == old {
                        eprintln!("unchanged");
                        return Ok(ExitCode::SUCCESS);
                    }
                    new
                }
            };
            let e: EntrySummary = c.call(method::EDIT, EditParams { id, text })?;
            println!("{}", e.id);
        }
        Cmd::Lock { id, name } => {
            need_password(&mut c)?;
            let e: EntrySummary = opened(&mut c, method::LOCK, LockParams { id, name })?;
            eprintln!("locked as {:?}; older backups may still have its content", e.preview);
        }
        Cmd::Unlock { id } => {
            let _: EntrySummary = opened(&mut c, method::UNLOCK, IdParams { id })?;
        }
        Cmd::Hide { ids, group } => {
            need_password(&mut c)?;
            let all: GroupsResult = opened(&mut c, method::GROUPS, json!({}))?;
            let g = match all.groups.into_iter().find(|g| same_name(&g.name, &group)) {
                Some(g) => g,
                None => c.call(method::GROUPS_ADD, GroupNameParams { id: None, name: group })?,
            };
            let n = ids.len();
            let r: CountResult = c.call(method::GROUPS_MOVE, GroupMoveParams { ids, group: Some(g.id) })?;
            eprintln!("{} of {n} hidden in {:?}; older backups may still have them", r.count, g.name);
        }
        Cmd::Unhide { ids } => {
            let r: CountResult = opened(&mut c, method::GROUPS_MOVE, GroupMoveParams { ids, group: None })?;
            eprintln!("moved {} back to the history", r.count);
        }
        Cmd::Groups { cmd } => match cmd.unwrap_or(GroupsCmd::List) {
            GroupsCmd::List => {
                let r: GroupsResult = opened(&mut c, method::GROUPS, json!({}))?;
                for g in r.groups {
                    println!("{}\t{}", g.name, g.count);
                }
            }
            GroupsCmd::Add { name } => {
                need_password(&mut c)?;
                let _: GroupInfo = opened(&mut c, method::GROUPS_ADD, GroupNameParams { id: None, name })?;
            }
            GroupsCmd::Rename { name, new } => {
                let id = group_id(&mut c, &name)?;
                let _: GroupsResult = c.call(method::GROUPS_RENAME, GroupNameParams { id: Some(id), name: new })?;
            }
            GroupsCmd::Remove { name, delete } => {
                let id = group_id(&mut c, &name)?;
                let r: CountResult = c.call(method::GROUPS_REMOVE, GroupRemoveParams { id, delete })?;
                match (delete, r.undo) {
                    (false, _) => eprintln!("moved {} back to the history", r.count),
                    (_, true) => eprintln!("deleted {} (`yankit undo` brings them back within a minute)", r.count),
                    _ => eprintln!("deleted {}", r.count),
                }
            }
        },
        Cmd::Locks { cmd } => {
            match cmd.unwrap_or(LocksCmd::Status) {
                LocksCmd::Status => {}
                LocksCmd::Password { recovery } => locks_password(&mut c, recovery)?,
                LocksCmd::Open { recovery } => {
                    let _: LocksStatus = c.call(method::LOCKS_OPEN, credentials(recovery)?)?;
                }
                LocksCmd::Close => {
                    let _: LocksStatus = c.call(method::LOCKS_CLOSE, json!({}))?;
                }
            }
            let s: LocksStatus = c.call(method::LOCKS_STATUS, json!({}))?;
            let state = match (s.password, s.open) {
                (false, _) => "no password chosen yet",
                (_, true) => "open",
                (_, false) => "closed: the password is needed to use them",
            };
            println!("{} locked {}, {state}", s.entries, if s.entries == 1 { "entry" } else { "entries" });
        }
        Cmd::Diff { old, new, ignore_spaces } => {
            let r: CompareResult = c.call(method::COMPARE, CompareParams { a: old, b: new, oldest_first: false, ignore_spaces })?;
            let text = unified(&r, std::io::stdout().is_terminal());
            print!("{text}");
            if !text.is_empty() {
                return Ok(ExitCode::from(1));
            }
            if !r.identical {
                eprintln!("yankit: only spaces or line ends differ");
            }
        }
        Cmd::Actions { id } => {
            let r: ActionsResult = c.call(method::ACTIONS, IdParams { id })?;
            for a in r.actions {
                println!("{}\t{}", a.id, a.name);
            }
        }
        Cmd::Run { id, action } => {
            let r: ActionsResult = c.call(method::ACTIONS, IdParams { id })?;
            let found = r
                .actions
                .iter()
                .find(|a| a.id == action)
                .or_else(|| r.actions.iter().find(|a| a.name.eq_ignore_ascii_case(&action)))
                .ok_or_else(|| format!("no action {action:?} for entry {id} (see `yankit actions {id}`)"))?;
            let r: RunActionResult = c.call(method::RUN_ACTION, RunActionParams { id, action: found.id.clone() })?;
            if let Some(e) = r.entry {
                eprintln!("copied {}: {}", e.id, e.preview);
            }
        }
        Cmd::Scripts => {
            let r: ScriptsResult = c.call(method::SCRIPTS, json!({}))?;
            let Some(dir) = r.dir else {
                eprintln!("scripts are off ([scripts] enabled = false)");
                return Ok(ExitCode::SUCCESS);
            };
            if r.scripts.is_empty() {
                eprintln!("no scripts in {dir}");
            }
            for s in r.scripts {
                let mut what = Vec::new();
                if s.capture_hooks > 0 {
                    what.push("capture hook".to_owned());
                }
                if !s.actions.is_empty() {
                    what.push(format!("actions: {}", s.actions.join(", ")));
                }
                if s.timers > 0 {
                    what.push(format!("timers: {}", s.timers));
                }
                if !s.capabilities.is_empty() {
                    what.push(format!("may use: {}", s.capabilities.join(", ")));
                }
                if let Some(e) = s.error {
                    what.push(format!("ERROR: {e}"));
                }
                println!("{}\t{}", s.name, what.join("; "));
            }
        }
        Cmd::ImportKlipper { path } => {
            let path = path.map(|p| std::path::absolute(p).map(|p| p.to_string_lossy().into_owned())).transpose()?;
            let r: ImportResult = c.call(method::IMPORT_KLIPPER, ImportParams { path })?;
            print_import(&r, false);
        }
        Cmd::Export { file, tag, pinned, force } => export(&mut c, &file, ExportParams { path: String::new(), tag, pinned, overwrite: force })?,
        Cmd::Import { file, dry_run } => {
            // Read twice (first to check it), so a pipe goes through a private
            // file in memory.
            let mut spool = None;
            let path = if file.as_os_str() == "-" {
                let s = spool.insert(Spool::new()?);
                std::io::copy(&mut std::io::stdin().lock(), &mut s.1)?;
                s.0.clone()
            } else {
                std::path::absolute(&file)?
            };
            let r = c.call(method::IMPORT, ImportFileParams { path: utf8(&path)?, dry_run });
            drop(spool);
            print_import(&r?, dry_run);
        }
        Cmd::Shortcut { press: Some(slot), .. } => {
            let r: PressResult = c.call(method::SHORTCUT_PRESS, PressParams { slot })?;
            if r.form {
                launch_ui(&format!("--fill={}", r.id))?;
            }
        }
        Cmd::Shortcut { list: true, .. } => {
            for e in c.call::<Vec<EntrySummary>>(method::SHORTCUT_LIST, json!({}))? {
                println!("{}\t{}\t{}", e.key.as_deref().unwrap_or_default(), e.id, e.preview);
            }
        }
        Cmd::Shortcut { key, replace, clear, entry, .. } => {
            let r: ShortcutResult = match key {
                None if !clear => c.call(method::SHORTCUT_GET, ShortcutGetParams { id: entry })?,
                key => {
                    let p = ShortcutSetParams { key: key.unwrap_or_default(), replace, id: entry };
                    match c.call(method::SHORTCUT_SET, p) {
                        Err(ClientError::Rpc(e)) if e.code == RpcError::SHORTCUT_TAKEN => {
                            return Err(format!("{}; add --replace to take it", e.message).into());
                        }
                        r => r?,
                    }
                }
            };
            if !r.supported {
                return Err("KDE's shortcut service is not running; bind a key to `yankit toggle` in your desktop's settings".into());
            }
            println!("{}", if r.keys.is_empty() { "none".into() } else { r.keys.join(", ") });
        }
        Cmd::Manager | Cmd::Settings => unreachable!("handled before connecting"),
        Cmd::Config { cmd } => {
            let r: ConfigResult = match cmd.unwrap_or(ConfigCmd::Show) {
                ConfigCmd::Show => c.call(method::CONFIG_GET, json!({}))?,
                ConfigCmd::Path => {
                    let r: ConfigResult = c.call(method::CONFIG_GET, json!({}))?;
                    println!("{}", r.path.as_deref().unwrap_or("(none)"));
                    return Ok(ExitCode::SUCCESS);
                }
                ConfigCmd::Set { key, value } => {
                    // Numbers, booleans and lists as such; anything else ("30d", "both") as a string.
                    let v = serde_json::from_str::<serde_json::Value>(&value)
                        .ok()
                        .filter(|v| v.is_number() || v.is_boolean() || v.is_array())
                        .unwrap_or(serde_json::Value::String(value));
                    c.call(method::CONFIG_SET, config_patch(&key, v)?)?
                }
                ConfigCmd::Reset { key } => c.call(method::CONFIG_SET, config_patch(&key, serde_json::Value::Null)?)?,
                ConfigCmd::Reload => c.call(method::CONFIG_RELOAD, json!({}))?,
            };
            println!("{}", serde_json::to_string_pretty(&r.config)?);
        }
        Cmd::Toggle | Cmd::Show => {
            let m = if matches!(cmd, Cmd::Toggle) { method::UI_TOGGLE } else { method::UI_SHOW };
            let r: UiResult = c.call(m, json!({}))?;
            if r.delivered == 0 {
                launch_ui("--show")?;
            }
        }
        Cmd::Encryption { cmd } => encryption(&mut c, cmd.unwrap_or(EncryptionCmd::Status))?,
        Cmd::Pause { for_secs } => {
            let _: PausedResult = c.call(method::PAUSE, PauseParams { for_secs })?;
        }
        Cmd::Resume => {
            let _: PausedResult = c.call(method::RESUME, json!({}))?;
        }
        Cmd::Stats { json } => {
            let s: Stats = c.call(method::STATS, json!({}))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            } else {
                println!("entries     {} ({} pinned)", s.entries, s.pinned);
                println!("content     {}", human(s.total_bytes));
                println!("database    {}", human(s.db_bytes));
                println!("blobs       {}", human(s.blob_bytes));
                println!("protocol    {}", s.protocol);
                println!("recording   {}", match (s.paused, s.paused_until) {
                    (false, _) => "on".into(),
                    (true, None) => "paused".to_owned(),
                    (true, Some(t)) => format!("paused for another {}", age(t, now_ms())),
                });
                let o: OcrStatus = c.call(method::OCR_STATUS, json!({}))?;
                if o.enabled {
                    let why = match o.state {
                        OcrState::Ready => "",
                        OcrState::NoProgram => " (the program is not installed)",
                        OcrState::MissingLanguages => " (a language is not installed)",
                    };
                    println!("image text  {} read, {} waiting{why}, {} failed", o.read, o.waiting, o.failed);
                }
                println!("yankitd     {}", s.version);
            }
        }
        Cmd::Watch => {
            let _: serde_json::Value = c.call(method::SUBSCRIBE, json!({}))?;
            let mut out = std::io::stdout().lock();
            loop {
                let n = c.next_notification()?;
                writeln!(out, "{}", json!({ "event": n.method, "params": n.params }))?;
                out.flush()?;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Start yankit-ui (the binary next to this one, else from PATH) with `mode`.
fn launch_ui(mode: &str) -> Result<()> {
    let sibling = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("yankit-ui")));
    let program = match sibling {
        Some(p) if p.exists() => p,
        _ => "yankit-ui".into(),
    };
    Command::new(&program)
        .arg(mode)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
    Ok(())
}

/// Feed entries to a picker (one `ID<TAB>preview` line each) and copy the chosen one.
fn pick(c: &mut Client, query: Option<String>, limit: u32, origin: Option<Origin>, target: Target) -> Result<ExitCode> {
    let mut lines = String::new();
    let mut offset = 0;
    while offset < limit {
        let page: ListResult = c.call(
            method::LIST,
            ListParams { offset, limit: (limit - offset).min(1000), query: query.clone(), origin, ..Default::default() },
        )?;
        for e in &page.items {
            lines.push_str(&format!("{}\t{}{}\n", e.id, star(e), e.preview.replace('\t', " ")));
        }
        offset += page.items.len() as u32;
        if page.items.is_empty() || offset as u64 >= page.total {
            break;
        }
    }
    if lines.is_empty() {
        eprintln!("yankit: history is empty");
        return Ok(ExitCode::FAILURE);
    }

    let picker = std::env::var("YANKIT_PICKER").unwrap_or_else(|_| {
        "fzf --delimiter='\t' --with-nth=2.. --no-sort --tiebreak=index --prompt='yankit> ' \
         --preview='\"$YANKIT_BIN\" get {1}' --preview-window=down,40%,wrap"
            .into()
    });
    // The picker (and fzf's preview command) find this binary through $YANKIT_BIN,
    // so they work even when yankit is not on PATH.
    let exe = std::env::current_exe().unwrap_or_else(|_| "yankit".into());
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(&picker)
        .env("YANKIT_BIN", exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run picker {picker:?}: {e}"))?;
    child.stdin.take().expect("piped").write_all(lines.as_bytes())?;
    let out = child.wait_with_output()?;
    let chosen = String::from_utf8_lossy(&out.stdout);
    let Some(id) = chosen.split('\t').next().and_then(|s| s.trim().parse::<i64>().ok()) else {
        return Ok(ExitCode::from(130)); // cancelled
    };
    match c.call::<EntrySummary>(method::ACTIVATE, ActivateParams { id, target, plain: false, file: None }) {
        Ok(_) => Ok(ExitCode::SUCCESS),
        Err(ClientError::Rpc(e)) => Err(e.message.into()),
        Err(e) => Err(e.into()),
    }
}

fn star(e: &EntrySummary) -> &'static str {
    if e.pinned { "★ " } else { "" }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A unified diff with three lines around each change; empty if there is none.
fn unified(r: &CompareResult, colors: bool) -> String {
    const AROUND: usize = 3;
    let changes: Vec<usize> = (0..r.rows.len()).filter(|&i| r.rows[i].kind != RowKind::Same).collect();
    let Some(&first) = changes.first() else { return String::new() };
    let mut hunks = vec![(first, first)];
    for &i in &changes[1..] {
        match hunks.last_mut() {
            Some(h) if i - h.1 <= 2 * AROUND => h.1 = i,
            _ => hunks.push((i, i)),
        }
    }
    let text = |l: &CompareLine| l.parts.iter().map(|p| p.text.as_str()).collect::<String>();
    let mut out = String::new();
    let mut line = |color: &str, s: String| {
        let (on, off) = if colors { (format!("\x1b[{color}m"), "\x1b[0m") } else { Default::default() };
        out.push_str(&format!("{on}{s}{off}\n"));
    };
    line("1", format!("--- {}", r.left.id));
    line("1", format!("+++ {}", r.right.id));
    for (from, to) in hunks {
        let (from, to) = (from.saturating_sub(AROUND), (to + AROUND + 1).min(r.rows.len()));
        // Of an empty range diff names the line before.
        let range = |side: fn(&CompareRow) -> Option<&CompareLine>| {
            let count = r.rows[from..to].iter().filter_map(side).count();
            let before = r.rows[..from].iter().filter_map(side).count();
            let start = if count == 0 { before } else { before + 1 };
            if count == 1 { start.to_string() } else { format!("{start},{count}") }
        };
        line("36", format!("@@ -{} +{} @@", range(|r| r.left.as_ref()), range(|r| r.right.as_ref())));
        for block in r.rows[from..to].chunk_by(|a, b| (a.kind == RowKind::Same) == (b.kind == RowKind::Same)) {
            if block[0].kind == RowKind::Same {
                block.iter().filter_map(|r| r.left.as_ref()).for_each(|l| line("0", format!(" {}", text(l))));
            } else {
                block.iter().filter_map(|r| r.left.as_ref()).for_each(|l| line("31", format!("-{}", text(l))));
                block.iter().filter_map(|r| r.right.as_ref()).for_each(|l| line("32", format!("+{}", text(l))));
            }
        }
    }
    out
}

fn parse_format(s: &str) -> std::result::Result<FileFormat, String> {
    FileFormat::parse(s).ok_or_else(|| "use txt, html, md or png".into())
}

fn parse_pause(s: &str) -> std::result::Result<u64, String> {
    match yankit_proto::parse_duration_ms(s) {
        Some(ms) if ms > 0 => Ok(ms as u64 / 1000),
        _ => Err("expected a time such as 45s, 10m or 2h".into()),
    }
}

fn age(now: i64, then: i64) -> String {
    let s = (now - then).max(0) / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=1_209_599 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

fn human(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]) }
}

fn ask(question: &str) -> Result<String> {
    eprint!("{question} ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

/// A password from the terminal, unseen, or a line from a pipe.
fn ask_password(question: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password(format!("{question} "))?);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\n', '\r']).to_owned())
}

/// The password or the recovery key, to open the locked entries.
fn credentials(recovery: bool) -> Result<LocksOpenParams> {
    Ok(if recovery {
        LocksOpenParams { password: None, recovery_key: Some(ask("Recovery key:")?) }
    } else {
        LocksOpenParams { password: Some(ask_password("Password for locked entries:")?), recovery_key: None }
    })
}

/// Let the user choose the password, if there is none yet.
fn need_password(c: &mut Client) -> Result<()> {
    let s: LocksStatus = c.call(method::LOCKS_STATUS, json!({}))?;
    if !s.password {
        eprintln!("Choose a password first. It is for all locked entries and hidden groups.");
        locks_password(c, false)?;
    }
    Ok(())
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn group_id(c: &mut Client, name: &str) -> Result<i64> {
    let all: GroupsResult = opened(c, method::GROUPS, json!({}))?;
    Ok(all.groups.iter().find(|g| same_name(&g.name, name)).ok_or_else(|| format!("there is no group {name:?} (see `yankit groups`)"))?.id)
}

/// Call, and ask for the password if it is needed.
fn opened<T: serde::de::DeserializeOwned>(c: &mut Client, method: &str, params: impl serde::Serialize) -> Result<T> {
    let params = serde_json::to_value(params)?;
    match c.call(method, &params) {
        Err(ClientError::Rpc(e)) if e.code == RpcError::LOCKS_CLOSED && std::io::stdin().is_terminal() => {
            let _: LocksStatus = c.call(method::LOCKS_OPEN, credentials(false)?)?;
            Ok(c.call(method, &params)?)
        }
        Err(ClientError::Rpc(e)) if e.code == RpcError::LOCKS_CLOSED => Err("this needs your password; run `yankit locks open` first".into()),
        r => Ok(r?),
    }
}

fn locks_password(c: &mut Client, recovery: bool) -> Result<()> {
    let s: LocksStatus = c.call(method::LOCKS_STATUS, json!({}))?;
    let old = if s.password { Some(credentials(recovery)?) } else { None };
    let new = ask_password("New password:")?;
    if std::io::stdin().is_terminal() && ask_password("The same again:")? != new {
        return Err("these are not the same; nothing was changed".into());
    }
    if let Some(LocksOpenParams { password, recovery_key }) = old {
        let _: LocksStatus = c.call(method::LOCKS_PASSWORD, LocksPasswordParams { password, recovery_key, new })?;
        eprintln!("the password was changed");
        return Ok(());
    }
    let r: LocksSetupResult = c.call(method::LOCKS_SETUP, LocksSetupParams { password: new, recovery: true })?;
    if let Some(key) = r.recovery_key {
        eprintln!("\nYour recovery key, in case you forget the password:\n\n    {key}\n");
        eprintln!("It is not shown again. Without the password and this key, locked entries and hidden groups are lost.\n");
    }
    Ok(())
}

fn encryption(c: &mut Client, cmd: EncryptionCmd) -> Result<()> {
    let s: EncryptionStatus = match cmd {
        EncryptionCmd::Status => c.call(method::ENCRYPTION_STATUS, json!({}))?,
        EncryptionCmd::Enable => {
            let key: RecoveryKey = c.call(method::ENCRYPTION_PREPARE, json!({}))?;
            println!("Your recovery key:\n\n    {}\n", key.recovery_key);
            println!("Save it outside this computer. If the password store loses the key, this is the");
            println!("only way to open the history. Nobody can recover it without.\n");
            let last = key.recovery_key.rsplit('-').next().unwrap_or_default();
            if !ask("Type its last 4 characters once you have saved it:")?.eq_ignore_ascii_case(last) {
                return Err("these are not its last 4 characters; nothing was changed".into());
            }
            c.call(method::ENCRYPTION_ENABLE, key)?
        }
        EncryptionCmd::Disable => {
            if !ask("Store the history unencrypted, readable for anyone with access to the disk? [y/N]")?.eq_ignore_ascii_case("y") {
                return Err("nothing was changed".into());
            }
            c.call(method::ENCRYPTION_DISABLE, json!({}))?
        }
        EncryptionCmd::Unlock { recovery } => {
            let recovery_key = if recovery { Some(ask("Recovery key:")?) } else { None };
            c.call(method::ENCRYPTION_UNLOCK, UnlockParams { recovery_key })?
        }
    };
    match s.state {
        EncryptionState::Off => println!("not encrypted"),
        EncryptionState::On => println!("encrypted"),
        EncryptionState::Locked => {
            println!("locked: {}", s.reason.as_deref().unwrap_or("waiting for the password store"));
            println!("{} new copies are kept in memory until it is unlocked", s.held);
        }
    }
    if !s.readable.is_empty() {
        println!("\nStill readable without the key. Delete these yourself once you no longer need them:");
        for path in &s.readable {
            println!("    {path}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Options that clash stop only builds with debug assertions.
    #[test]
    fn options_do_not_clash() {
        <super::Cli as clap::CommandFactory>::command().debug_assert();
    }
}
